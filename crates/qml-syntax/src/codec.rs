// SPDX-License-Identifier: AGPL-3.0-only
//! Compact, dependency-free binary serialization for the QML AST.
//!
//! The persistent QML cache in `qml-runtime` uses this codec to store parsed
//! [`Document`]s on disk without adding a serialization dependency to
//! `qml-syntax`. The format is versioned and decoding is bounds-checked so
//! truncated or corrupted cache entries fail cleanly instead of panicking.

use std::fmt;

use crate::ast::{
    Assignment, ComponentDeclaration, Document, EnumDeclaration, EnumMember, FunctionDeclaration,
    Import, ObjectDecl, Pragma, PropertyDeclaration, PropertyKind, SignalDeclaration, ValueExpr,
};

/// Magic prefix of encoded AST blobs.
pub const AST_MAGIC: &[u8; 4] = b"QAST";
/// Current binary AST format version.
pub const AST_FORMAT_VERSION: u16 = 1;

/// Maximum nesting depth accepted while decoding untrusted cache data.
const MAX_DEPTH: usize = 512;

/// Error produced while decoding an encoded AST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// The input ends before the structure is complete.
    UnexpectedEof,
    /// The input does not start with [`AST_MAGIC`].
    BadMagic,
    /// The encoded format version is not supported.
    UnsupportedVersion(u16),
    /// A tag or boolean byte has an unknown value.
    InvalidTag { field: &'static str, value: u8 },
    /// A string payload is not valid UTF-8.
    InvalidUtf8,
    /// A length prefix exceeds the remaining input or a safety limit.
    InvalidLength { field: &'static str, length: usize },
    /// Nesting exceeds [`MAX_DEPTH`].
    TooDeep,
    /// Bytes remain after the document was decoded.
    TrailingBytes(usize),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEof => f.write_str("unexpected end of AST data"),
            Self::BadMagic => f.write_str("bad AST magic"),
            Self::UnsupportedVersion(version) => {
                write!(f, "unsupported AST format version {version}")
            }
            Self::InvalidTag { field, value } => {
                write!(f, "invalid tag {value} for {field}")
            }
            Self::InvalidUtf8 => f.write_str("invalid UTF-8 string in AST data"),
            Self::InvalidLength { field, length } => {
                write!(f, "invalid length {length} for {field}")
            }
            Self::TooDeep => f.write_str("AST nesting depth limit exceeded"),
            Self::TrailingBytes(count) => write!(f, "{count} trailing bytes after AST data"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// Encode a QML document into a compact binary blob.
pub fn encode_document(document: &Document) -> Vec<u8> {
    let mut writer = Writer::default();
    writer.bytes(AST_MAGIC);
    writer.u16(AST_FORMAT_VERSION);
    writer.document(document);
    writer.out
}

/// Decode a QML document produced by [`encode_document`].
pub fn decode_document(bytes: &[u8]) -> Result<Document, DecodeError> {
    let mut reader = Reader { bytes, pos: 0 };
    if reader.bytes(4)? != AST_MAGIC {
        return Err(DecodeError::BadMagic);
    }
    let version = reader.u16()?;
    if version != AST_FORMAT_VERSION {
        return Err(DecodeError::UnsupportedVersion(version));
    }
    let document = reader.document()?;
    if reader.pos != reader.bytes.len() {
        return Err(DecodeError::TrailingBytes(reader.bytes.len() - reader.pos));
    }
    Ok(document)
}

#[derive(Default)]
struct Writer {
    out: Vec<u8>,
}

impl Writer {
    fn u8(&mut self, value: u8) {
        self.out.push(value);
    }

    fn bool(&mut self, value: bool) {
        self.u8(u8::from(value));
    }

    fn u16(&mut self, value: u16) {
        self.out.extend_from_slice(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.out.extend_from_slice(&value.to_le_bytes());
    }

    fn usize(&mut self, value: usize) {
        self.u64(value as u64);
    }

    fn bytes(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
    }

    fn str(&mut self, value: &str) {
        self.usize(value.len());
        self.bytes(value.as_bytes());
    }

    fn opt_str(&mut self, value: Option<&str>) {
        match value {
            Some(value) => {
                self.bool(true);
                self.str(value);
            }
            None => self.bool(false),
        }
    }

    fn vec<T>(&mut self, items: &[T], mut write: impl FnMut(&mut Self, &T)) {
        self.usize(items.len());
        for item in items {
            write(self, item);
        }
    }

    fn document(&mut self, document: &Document) {
        self.vec(&document.imports, Self::import);
        self.vec(&document.pragmas, Self::pragma);
        self.object(&document.root);
    }

    fn import(&mut self, import: &Import) {
        self.str(&import.uri);
        self.opt_str(import.version.as_deref());
        self.opt_str(import.qualifier.as_deref());
        self.bool(import.is_file);
        self.usize(import.line);
    }

    fn pragma(&mut self, pragma: &Pragma) {
        self.str(&pragma.name);
        self.opt_str(pragma.value.as_deref());
        self.usize(pragma.line);
        self.bool(pragma.comment_directive);
    }

    fn object(&mut self, object: &ObjectDecl) {
        self.str(&object.type_name);
        self.vec(&object.assignments, Self::assignment);
        self.vec(&object.properties, Self::property);
        self.vec(&object.signals, Self::signal);
        self.vec(&object.functions, Self::function);
        self.vec(&object.enums, Self::enum_decl);
        self.vec(&object.components, Self::component);
        self.vec(&object.children, Self::object);
        self.usize(object.line);
    }

    fn assignment(&mut self, assignment: &Assignment) {
        self.str(&assignment.name);
        self.value(&assignment.value);
        self.usize(assignment.line);
    }

    fn value(&mut self, value: &ValueExpr) {
        match value {
            ValueExpr::Binding(source) => {
                self.u8(0);
                self.str(source);
            }
            ValueExpr::Object(object) => {
                self.u8(1);
                self.object(object);
            }
            ValueExpr::Array(items) => {
                self.u8(2);
                self.vec(items, Self::value);
            }
        }
    }

    fn property_kind(&mut self, kind: PropertyKind) {
        let tag = match kind {
            PropertyKind::Var => 0,
            PropertyKind::Int => 1,
            PropertyKind::Real => 2,
            PropertyKind::Bool => 3,
            PropertyKind::String => 4,
            PropertyKind::Color => 5,
            PropertyKind::Url => 6,
            PropertyKind::List => 7,
            PropertyKind::Alias => 8,
            PropertyKind::Point => 9,
            PropertyKind::Rect => 10,
            PropertyKind::Size => 11,
            PropertyKind::Date => 12,
            PropertyKind::Font => 13,
            PropertyKind::Variant => 14,
        };
        self.u8(tag);
    }

    fn property(&mut self, property: &PropertyDeclaration) {
        self.str(&property.name);
        self.str(&property.type_name);
        self.property_kind(property.kind);
        match &property.default {
            Some(value) => {
                self.bool(true);
                self.value(value);
            }
            None => self.bool(false),
        }
        self.bool(property.readonly);
        self.bool(property.required);
        self.bool(property.is_default);
        self.usize(property.line);
    }

    fn signal(&mut self, signal: &SignalDeclaration) {
        self.str(&signal.name);
        self.vec(&signal.parameters, |writer, param| writer.str(param));
        self.usize(signal.line);
    }

    fn function(&mut self, function: &FunctionDeclaration) {
        self.str(&function.name);
        self.vec(&function.parameters, |writer, param| writer.str(param));
        self.opt_str(function.return_type.as_deref());
        self.str(&function.body);
        self.usize(function.line);
    }

    fn enum_decl(&mut self, decl: &EnumDeclaration) {
        self.str(&decl.name);
        self.vec(&decl.members, Self::enum_member);
        self.usize(decl.line);
    }

    fn enum_member(&mut self, member: &EnumMember) {
        self.str(&member.name);
        self.opt_str(member.value.as_deref());
        self.usize(member.line);
    }

    fn component(&mut self, component: &ComponentDeclaration) {
        self.str(&component.name);
        self.object(&component.body);
        self.usize(component.line);
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    fn take(&mut self, count: usize, field: &'static str) -> Result<&'a [u8], DecodeError> {
        if count > self.remaining() {
            return Err(DecodeError::InvalidLength {
                field,
                length: count,
            });
        }
        let slice = &self.bytes[self.pos..self.pos + count];
        self.pos += count;
        Ok(slice)
    }

    fn bytes(&mut self, count: usize) -> Result<&'a [u8], DecodeError> {
        if count > self.remaining() {
            return Err(DecodeError::UnexpectedEof);
        }
        let slice = &self.bytes[self.pos..self.pos + count];
        self.pos += count;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.bytes(1)?[0])
    }

    fn bool(&mut self) -> Result<bool, DecodeError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            value => Err(DecodeError::InvalidTag {
                field: "bool",
                value,
            }),
        }
    }

    fn u16(&mut self) -> Result<u16, DecodeError> {
        let bytes = self.bytes(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u64(&mut self) -> Result<u64, DecodeError> {
        let bytes = self.bytes(8)?;
        let mut raw = [0u8; 8];
        raw.copy_from_slice(bytes);
        Ok(u64::from_le_bytes(raw))
    }

    fn usize(&mut self) -> Result<usize, DecodeError> {
        let value = self.u64()?;
        usize::try_from(value).map_err(|_| DecodeError::InvalidLength {
            field: "usize",
            length: usize::MAX,
        })
    }

    fn str(&mut self) -> Result<String, DecodeError> {
        let len = self.usize()?;
        if len > self.remaining() {
            return Err(DecodeError::InvalidLength {
                field: "string",
                length: len,
            });
        }
        let raw = self.take(len, "string")?;
        String::from_utf8(raw.to_vec()).map_err(|_| DecodeError::InvalidUtf8)
    }

    fn opt_str(&mut self) -> Result<Option<String>, DecodeError> {
        if self.bool()? {
            Ok(Some(self.str()?))
        } else {
            Ok(None)
        }
    }

    fn count(&mut self, field: &'static str) -> Result<usize, DecodeError> {
        let count = self.usize()?;
        // Every element takes at least one byte in the encoded stream; reject
        // impossible counts before allocating.
        if count > self.remaining() {
            return Err(DecodeError::InvalidLength {
                field,
                length: count,
            });
        }
        Ok(count)
    }

    fn vec<T>(
        &mut self,
        field: &'static str,
        mut read: impl FnMut(&mut Self) -> Result<T, DecodeError>,
    ) -> Result<Vec<T>, DecodeError> {
        let count = self.count(field)?;
        let mut items = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            items.push(read(self)?);
        }
        Ok(items)
    }

    fn string_vec(&mut self, field: &'static str) -> Result<Vec<String>, DecodeError> {
        self.vec(field, Self::str)
    }

    fn depth(&self, depth: usize) -> Result<usize, DecodeError> {
        let next = depth + 1;
        if next > MAX_DEPTH {
            Err(DecodeError::TooDeep)
        } else {
            Ok(next)
        }
    }

    fn document(&mut self) -> Result<Document, DecodeError> {
        let imports = self.vec("imports", Self::import)?;
        let pragmas = self.vec("pragmas", Self::pragma)?;
        let root = self.object(0)?;
        Ok(Document {
            imports,
            pragmas,
            root,
        })
    }

    fn import(&mut self) -> Result<Import, DecodeError> {
        Ok(Import {
            uri: self.str()?,
            version: self.opt_str()?,
            qualifier: self.opt_str()?,
            is_file: self.bool()?,
            line: self.usize()?,
        })
    }

    fn pragma(&mut self) -> Result<Pragma, DecodeError> {
        Ok(Pragma {
            name: self.str()?,
            value: self.opt_str()?,
            line: self.usize()?,
            comment_directive: self.bool()?,
        })
    }

    fn object(&mut self, depth: usize) -> Result<ObjectDecl, DecodeError> {
        let depth = self.depth(depth)?;
        Ok(ObjectDecl {
            type_name: self.str()?,
            assignments: self.vec("assignments", |reader| reader.assignment(depth))?,
            properties: self.vec("properties", |reader| reader.property(depth))?,
            signals: self.vec("signals", Self::signal)?,
            functions: self.vec("functions", Self::function)?,
            enums: self.vec("enums", Self::enum_decl)?,
            components: self.vec("components", |reader| reader.component(depth))?,
            children: self.vec("children", |reader| reader.object(depth))?,
            line: self.usize()?,
        })
    }

    fn assignment(&mut self, depth: usize) -> Result<Assignment, DecodeError> {
        Ok(Assignment {
            name: self.str()?,
            value: self.value(depth)?,
            line: self.usize()?,
        })
    }

    fn value(&mut self, depth: usize) -> Result<ValueExpr, DecodeError> {
        let depth = self.depth(depth)?;
        match self.u8()? {
            0 => Ok(ValueExpr::Binding(self.str()?)),
            1 => Ok(ValueExpr::Object(Box::new(self.object(depth)?))),
            2 => Ok(ValueExpr::Array(self.vec("array", |reader| {
                reader.value(depth)
            })?)),
            value => Err(DecodeError::InvalidTag {
                field: "value expression",
                value,
            }),
        }
    }

    fn property_kind(&mut self) -> Result<PropertyKind, DecodeError> {
        match self.u8()? {
            0 => Ok(PropertyKind::Var),
            1 => Ok(PropertyKind::Int),
            2 => Ok(PropertyKind::Real),
            3 => Ok(PropertyKind::Bool),
            4 => Ok(PropertyKind::String),
            5 => Ok(PropertyKind::Color),
            6 => Ok(PropertyKind::Url),
            7 => Ok(PropertyKind::List),
            8 => Ok(PropertyKind::Alias),
            9 => Ok(PropertyKind::Point),
            10 => Ok(PropertyKind::Rect),
            11 => Ok(PropertyKind::Size),
            12 => Ok(PropertyKind::Date),
            13 => Ok(PropertyKind::Font),
            14 => Ok(PropertyKind::Variant),
            value => Err(DecodeError::InvalidTag {
                field: "property kind",
                value,
            }),
        }
    }

    fn property(&mut self, depth: usize) -> Result<PropertyDeclaration, DecodeError> {
        let name = self.str()?;
        let type_name = self.str()?;
        let kind = self.property_kind()?;
        let default = if self.bool()? {
            Some(self.value(depth)?)
        } else {
            None
        };
        Ok(PropertyDeclaration {
            name,
            type_name,
            kind,
            default,
            readonly: self.bool()?,
            required: self.bool()?,
            is_default: self.bool()?,
            line: self.usize()?,
        })
    }

    fn signal(&mut self) -> Result<SignalDeclaration, DecodeError> {
        Ok(SignalDeclaration {
            name: self.str()?,
            parameters: self.string_vec("signal parameters")?,
            line: self.usize()?,
        })
    }

    fn function(&mut self) -> Result<FunctionDeclaration, DecodeError> {
        Ok(FunctionDeclaration {
            name: self.str()?,
            parameters: self.string_vec("function parameters")?,
            return_type: self.opt_str()?,
            body: self.str()?,
            line: self.usize()?,
        })
    }

    fn enum_decl(&mut self) -> Result<EnumDeclaration, DecodeError> {
        Ok(EnumDeclaration {
            name: self.str()?,
            members: self.vec("enum members", Self::enum_member)?,
            line: self.usize()?,
        })
    }

    fn enum_member(&mut self) -> Result<EnumMember, DecodeError> {
        Ok(EnumMember {
            name: self.str()?,
            value: self.opt_str()?,
            line: self.usize()?,
        })
    }

    fn component(&mut self, depth: usize) -> Result<ComponentDeclaration, DecodeError> {
        Ok(ComponentDeclaration {
            name: self.str()?,
            body: self.object(depth)?,
            line: self.usize()?,
        })
    }
}
