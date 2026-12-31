//! Error and diagnostic types for the headless QML runtime.

use std::fmt;

use qml_syntax;

use crate::js::JsError;
use crate::object::ObjectId;

/// Error produced while parsing or building a QML component.
#[derive(Debug, Clone, PartialEq)]
pub enum LoadError {
    /// The QML parser rejected the source.
    Syntax {
        line: usize,
        column: usize,
        message: String,
    },
    /// A file could not be read.
    Io { path: String, message: String },
    /// A declared object type is not registered (strict mode only).
    UnknownType { type_name: String, line: usize },
    /// An assignment or declaration targets an unknown property (strict mode).
    UnknownProperty {
        type_name: String,
        property: String,
        line: usize,
    },
    /// A property was declared twice on the same object.
    DuplicateProperty {
        type_name: String,
        property: String,
        line: usize,
    },
    /// The same `id` was declared twice in one component scope.
    DuplicateId { id: String, line: usize },
    /// The `id:` assignment is not a plain identifier.
    InvalidId { value: String, line: usize },
    /// A QML construct is outside the currently supported subset.
    Unsupported { what: String, line: usize },
}

impl LoadError {
    /// Build a syntax error from a parser error.
    pub fn from_syntax(error: qml_syntax::Error) -> Self {
        match error {
            qml_syntax::Error::Parse(parse) => Self::Syntax {
                line: parse.line,
                column: parse.column,
                message: parse.message,
            },
            qml_syntax::Error::Io { path, message } => Self::Io {
                path: path.display().to_string(),
                message,
            },
        }
    }

    /// 1-based source line, when available.
    pub fn line(&self) -> Option<usize> {
        match self {
            Self::Syntax { line, .. }
            | Self::UnknownType { line, .. }
            | Self::UnknownProperty { line, .. }
            | Self::DuplicateProperty { line, .. }
            | Self::DuplicateId { line, .. }
            | Self::InvalidId { line, .. }
            | Self::Unsupported { line, .. } => Some(*line),
            Self::Io { .. } => None,
        }
    }

    /// Short human-readable description without the line prefix.
    pub fn message(&self) -> String {
        match self {
            Self::Syntax { message, .. } => message.clone(),
            Self::Io { path, message } => format!("failed to read '{path}': {message}"),
            Self::UnknownType { type_name, .. } => format!("unknown QML type '{type_name}'"),
            Self::UnknownProperty {
                type_name,
                property,
                ..
            } => format!("unknown property '{property}' on type '{type_name}'"),
            Self::DuplicateProperty {
                type_name,
                property,
                ..
            } => format!("property '{property}' is declared twice on type '{type_name}'"),
            Self::DuplicateId { id, .. } => format!("duplicate id '{id}' in the same component"),
            Self::InvalidId { value, .. } => {
                format!("invalid id assignment '{value}' (expected a plain identifier)")
            }
            Self::Unsupported { what, .. } => format!("unsupported QML construct: {what}"),
        }
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line() {
            Some(line) => write!(f, "QML load error at line {line}: {}", self.message()),
            None => write!(f, "QML load error: {}", self.message()),
        }
    }
}

impl std::error::Error for LoadError {}

impl From<qml_syntax::Error> for LoadError {
    fn from(error: qml_syntax::Error) -> Self {
        Self::from_syntax(error)
    }
}

/// Error returned by runtime property access, function calls and scripting.
#[derive(Debug, Clone, PartialEq)]
pub enum RuntimeError {
    Load(LoadError),
    UnknownObject(ObjectId),
    UnknownProperty { object: ObjectId, property: String },
    ReadOnlyProperty { object: ObjectId, property: String },
    Js(JsError),
    DuplicateProperty { object: ObjectId, property: String },
    NotObject { value: String },
    Message(String),
}

impl RuntimeError {
    pub fn message(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Load(error) => write!(f, "{error}"),
            Self::UnknownObject(id) => write!(f, "unknown object {id}"),
            Self::UnknownProperty { object, property } => {
                write!(f, "unknown property '{property}' on object {object}")
            }
            Self::ReadOnlyProperty { object, property } => {
                write!(f, "property '{property}' on object {object} is read-only")
            }
            Self::Js(error) => write!(f, "JavaScript error: {error}"),
            Self::DuplicateProperty { object, property } => {
                write!(f, "property '{property}' already exists on object {object}")
            }
            Self::NotObject { value } => write!(f, "expected a QML object, got {value}"),
            Self::Message(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for RuntimeError {}

impl From<LoadError> for RuntimeError {
    fn from(error: LoadError) -> Self {
        Self::Load(error)
    }
}

impl From<JsError> for RuntimeError {
    fn from(error: JsError) -> Self {
        Self::Js(error)
    }
}

/// Severity of a non-fatal runtime diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Info => f.write_str("info"),
            Self::Warning => f.write_str("warning"),
            Self::Error => f.write_str("error"),
        }
    }
}

/// A non-fatal diagnostic observed while loading or running QML.
#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub message: String,
    pub object: Option<ObjectId>,
    pub line: Option<usize>,
}

impl Diagnostic {
    pub fn new(severity: Severity, message: impl Into<String>) -> Self {
        Self {
            severity,
            message: message.into(),
            object: None,
            line: None,
        }
    }

    pub fn with_object(mut self, object: ObjectId) -> Self {
        self.object = Some(object);
        self
    }

    pub fn with_line(mut self, line: usize) -> Self {
        self.line = Some(line);
        self
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}]", self.severity)?;
        if let Some(line) = self.line {
            write!(f, " line {line}:")?;
        }
        write!(f, " {}", self.message)
    }
}
