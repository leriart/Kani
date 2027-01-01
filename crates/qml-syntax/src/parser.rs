//! QML declarative syntax parser.
//!
//! Adapted from qmlrs `src/parser.rs` (<https://github.com/arendjr/qmlrs>).
//!
//! MIT License
//!
//! Copyright (c) 2026 Arend van Beelen.
//!
//! Permission is hereby granted, free of charge, to any person obtaining a copy
//! of this software and associated documentation files (the "Software"), to deal
//! in the Software without restriction, including without limitation the rights
//! to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
//! copies of the Software, and to permit persons to whom the Software is
//! furnished to do so, subject to the following conditions:
//!
//! The above copyright notice and this permission notice shall be included in
//! all copies or substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
//! IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
//! FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//! AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
//! LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
//! OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
//! THE SOFTWARE.
//!
//! Kani/Kabuto changes (AGPL-3.0): line/column tracking, `list<T>` property
//! types, inline `component` declarations, captured `pragma` statements and
//! `//@ pragma` comment directives, multiline `enum` declarations with member
//! values, typed function parameters/return types, improved import parsing and
//! source position restoration across speculative parses.

use crate::ast::*;
use crate::error::{Error, Result};

/// Maximum nesting depth accepted for objects, inline components, arrays and
/// generic `list<...>` type names. Bounding recursion keeps corrupted or
/// hostile input from overflowing the stack.
const MAX_PARSE_DEPTH: usize = 32;

/// Parse a QML document from source text.
pub fn parse_str(source: &str) -> Result<Document> {
    // Strip an optional UTF-8 BOM so diagnostics start at the real first token.
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    Parser::new(source).parse_document()
}

/// Parse a standalone QML object declaration (for tests and embedded objects).
pub fn parse_object(source: &str) -> Result<ObjectDecl> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut parser = Parser::new(source);
    parser.skip_trivia()?;
    let object = parser.parse_object()?;
    parser.skip_trivia()?;
    if !parser.eof() {
        return Err(parser.error("unexpected trailing input"));
    }
    Ok(object)
}

#[derive(Clone, Copy)]
struct Mark {
    pos: usize,
    line: usize,
    column: usize,
}

struct Parser<'a> {
    source: &'a str,
    pos: usize,
    line: usize,
    column: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            pos: 0,
            line: 1,
            column: 1,
            depth: 0,
        }
    }

    fn enter_depth(&mut self) -> Result<()> {
        if self.depth >= MAX_PARSE_DEPTH {
            return Err(self.error("maximum nesting depth exceeded"));
        }
        self.depth += 1;
        Ok(())
    }

    fn leave_depth(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn mark(&self) -> Mark {
        Mark {
            pos: self.pos,
            line: self.line,
            column: self.column,
        }
    }

    fn restore(&mut self, mark: Mark) {
        self.pos = mark.pos;
        self.line = mark.line;
        self.column = mark.column;
    }

    fn eof(&self) -> bool {
        self.pos >= self.source.len()
    }

    fn rest(&self) -> &'a str {
        &self.source[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn peek_n(&self, n: usize) -> Option<char> {
        self.rest().chars().nth(n)
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(ch)
    }

    fn error(&self, message: impl Into<String>) -> Error {
        Error::parse(message, self.line, self.column)
    }

    fn skip_block_comment(&mut self) -> Result<()> {
        self.bump();
        self.bump();
        loop {
            if self.eof() {
                return Err(self.error("unterminated block comment"));
            }
            if self.rest().starts_with("*/") {
                self.bump();
                self.bump();
                return Ok(());
            }
            self.bump();
        }
    }

    fn skip_trivia(&mut self) -> Result<()> {
        loop {
            while matches!(self.peek(), Some(c) if c.is_whitespace()) {
                self.bump();
            }
            if self.rest().starts_with("//") {
                while let Some(c) = self.bump() {
                    if c == '\n' {
                        break;
                    }
                }
                continue;
            }
            if self.rest().starts_with("/*") {
                self.skip_block_comment()?;
                continue;
            }
            break;
        }
        Ok(())
    }

    /// Like [`Self::skip_trivia`], but captures top-level `//@ pragma ...`
    /// comment directives used by qtdeclarative tooling.
    fn skip_trivia_with_pragmas(&mut self, pragmas: &mut Vec<Pragma>) -> Result<()> {
        loop {
            while matches!(self.peek(), Some(c) if c.is_whitespace()) {
                self.bump();
            }
            if self.rest().starts_with("//") {
                let line = self.line;
                self.bump();
                self.bump();
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if c == '\n' {
                        break;
                    }
                    self.bump();
                }
                let text = &self.source[start..self.pos];
                if let Some(pragma) = parse_comment_pragma(text, line) {
                    pragmas.push(pragma);
                }
                continue;
            }
            if self.rest().starts_with("/*") {
                self.skip_block_comment()?;
                continue;
            }
            break;
        }
        Ok(())
    }

    /// Skip whitespace but stop at a newline. QML uses newlines as statement
    /// terminators.
    fn skip_horizontal(&mut self) -> Result<()> {
        loop {
            match self.peek() {
                Some(' ') | Some('\t') | Some('\r') => {
                    self.bump();
                }
                Some('/') if self.rest().starts_with("/*") => {
                    self.skip_block_comment()?;
                }
                Some('/') if self.rest().starts_with("//") => return Ok(()),
                _ => break,
            }
        }
        Ok(())
    }

    fn starts_ident(&self) -> bool {
        matches!(self.peek(), Some(c) if c == '_' || c == '$' || c.is_alphabetic())
    }

    fn parse_ident(&mut self) -> Result<String> {
        if !self.starts_ident() {
            return Err(self.error("expected an identifier"));
        }
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c == '_' || c == '$' || c.is_alphanumeric() {
                self.bump();
            } else {
                break;
            }
        }
        Ok(self.source[start..self.pos].to_string())
    }

    fn eat_keyword(&mut self, keyword: &str) -> bool {
        if !self.rest().starts_with(keyword) {
            return false;
        }
        let end = self.pos + keyword.len();
        if let Some(c) = self.source[end..].chars().next() {
            if c == '_' || c == '$' || c.is_alphanumeric() {
                return false;
            }
        }
        self.pos = end;
        self.column += keyword.chars().count();
        true
    }

    fn expect_char(&mut self, expected: char) -> Result<()> {
        match self.bump() {
            Some(c) if c == expected => Ok(()),
            Some(c) => Err(self.error(format!("expected '{expected}', found '{c}'"))),
            None => Err(self.error(format!("expected '{expected}', found end of file"))),
        }
    }

    fn parse_document(&mut self) -> Result<Document> {
        let mut imports = Vec::new();
        let mut pragmas = Vec::new();
        loop {
            self.skip_trivia_with_pragmas(&mut pragmas)?;
            if self.eof() {
                return Err(self.error("document contains no object declaration"));
            }
            let line = self.line;
            if self.eat_keyword("import") {
                imports.push(self.parse_import(line)?);
                continue;
            }
            if self.eat_keyword("pragma") {
                pragmas.push(self.parse_pragma(line)?);
                continue;
            }
            break;
        }
        let root = self.parse_object()?;
        self.skip_trivia_with_pragmas(&mut pragmas)?;
        if !self.eof() {
            return Err(self.error("unexpected input after the root object"));
        }
        Ok(Document {
            imports,
            pragmas,
            root,
        })
    }

    fn parse_import(&mut self, line: usize) -> Result<Import> {
        self.skip_horizontal()?;
        let is_file = self.peek() == Some('"') || self.peek() == Some('\'');
        let uri = if is_file {
            self.parse_string_literal()?
        } else {
            self.parse_qualified_ident()?
        };
        self.skip_horizontal()?;
        let version = if matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            let start = self.pos;
            while matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == '.') {
                self.bump();
            }
            Some(self.source[start..self.pos].to_string())
        } else {
            None
        };
        self.skip_horizontal()?;
        let qualifier = if self.eat_keyword("as") {
            self.skip_horizontal()?;
            Some(self.parse_ident()?)
        } else {
            None
        };
        self.skip_horizontal()?;
        if self.peek() == Some(';') {
            self.bump();
        } else {
            self.consume_line_terminator()?;
        }
        Ok(Import {
            uri,
            version,
            qualifier,
            is_file,
            line,
        })
    }

    fn parse_pragma(&mut self, line: usize) -> Result<Pragma> {
        self.skip_horizontal()?;
        let name = self.parse_ident()?;
        self.skip_horizontal()?;
        let mut value = None;
        if self.peek() == Some(':') {
            self.bump();
            self.skip_horizontal()?;
            let start = self.pos;
            while let Some(c) = self.peek() {
                if c == '\n' || c == ';' {
                    break;
                }
                if c == '/' && (self.rest().starts_with("//") || self.rest().starts_with("/*")) {
                    break;
                }
                self.bump();
            }
            let raw = self.source[start..self.pos].trim();
            if !raw.is_empty() {
                value = Some(raw.to_string());
            }
        }
        if self.peek() == Some(';') {
            self.bump();
        } else {
            self.consume_line_terminator()?;
        }
        Ok(Pragma {
            name,
            value,
            line,
            comment_directive: false,
        })
    }

    fn parse_string_literal(&mut self) -> Result<String> {
        let quote = self.bump().ok_or_else(|| self.error("expected string"))?;
        let mut result = String::new();
        loop {
            match self.bump() {
                None => return Err(self.error("unterminated string literal")),
                Some(c) if c == quote => break,
                Some('\\') => {
                    let escaped = self
                        .bump()
                        .ok_or_else(|| self.error("unterminated escape sequence"))?;
                    match escaped {
                        'n' => result.push('\n'),
                        'r' => result.push('\r'),
                        't' => result.push('\t'),
                        '"' | '\'' | '\\' | '/' => result.push(escaped),
                        other => {
                            result.push('\\');
                            result.push(other);
                        }
                    }
                }
                Some(c) => result.push(c),
            }
        }
        Ok(result)
    }

    fn parse_qualified_ident(&mut self) -> Result<String> {
        let mut result = self.parse_ident()?;
        loop {
            let mark = self.mark();
            self.skip_horizontal()?;
            if self.peek() == Some('.') {
                self.bump();
                self.skip_horizontal()?;
                result.push('.');
                result.push_str(&self.parse_ident()?);
            } else {
                self.restore(mark);
                break;
            }
        }
        Ok(result)
    }

    /// Parse a type name, including generic list syntax: `int`, `QtObject`,
    /// `list<QtObject>`, `list<list<int>>`.
    fn parse_type_name(&mut self) -> Result<String> {
        self.enter_depth()?;
        let result = self.parse_type_name_inner();
        self.leave_depth();
        result
    }

    fn parse_type_name_inner(&mut self) -> Result<String> {
        let mut name = self.parse_qualified_ident()?;
        loop {
            let mark = self.mark();
            self.skip_horizontal()?;
            if self.peek() == Some('<') {
                self.bump();
                self.skip_horizontal()?;
                let inner = self.parse_type_name()?;
                self.skip_horizontal()?;
                if self.peek() != Some('>') {
                    return Err(self.error(format!("expected '>' to close '{name}<...>'")));
                }
                self.bump();
                name = format!("{name}<{inner}>");
            } else {
                self.restore(mark);
                break;
            }
        }
        Ok(name)
    }

    fn parse_object(&mut self) -> Result<ObjectDecl> {
        self.skip_trivia()?;
        let line = self.line;
        let type_name = self.parse_qualified_ident()?;
        self.skip_horizontal()?;
        if self.peek() != Some('{') {
            return Err(self.error(format!("expected '{{' after object type '{type_name}'")));
        }
        self.parse_object_body(type_name, line)
    }

    fn parse_object_body(&mut self, type_name: String, line: usize) -> Result<ObjectDecl> {
        self.enter_depth()?;
        let result = self.parse_object_body_inner(type_name, line);
        self.leave_depth();
        result
    }

    fn parse_object_body_inner(&mut self, type_name: String, line: usize) -> Result<ObjectDecl> {
        self.expect_char('{')?;
        let mut object = ObjectDecl {
            type_name,
            assignments: Vec::new(),
            properties: Vec::new(),
            signals: Vec::new(),
            functions: Vec::new(),
            enums: Vec::new(),
            components: Vec::new(),
            children: Vec::new(),
            line,
        };
        loop {
            self.skip_trivia()?;
            if self.eof() {
                return Err(self.error("unterminated object declaration"));
            }
            if self.peek() == Some('}') {
                self.bump();
                break;
            }
            if self.peek() == Some(';') || self.peek() == Some(',') {
                self.bump();
                continue;
            }
            self.parse_member(&mut object)?;
        }
        Ok(object)
    }

    /// Consume a modifier keyword if it is really a modifier (not a property
    /// name followed by `:` or an object body).
    fn eat_modifier(&mut self, keyword: &str) -> Result<bool> {
        let mark = self.mark();
        if !self.eat_keyword(keyword) {
            return Ok(false);
        }
        self.skip_trivia()?;
        if matches!(self.peek(), Some(':') | Some('{')) {
            self.restore(mark);
            return Ok(false);
        }
        Ok(true)
    }

    fn parse_member(&mut self, object: &mut ObjectDecl) -> Result<()> {
        let line = self.line;
        let mut readonly = false;
        let mut required = false;
        let mut is_default = false;

        loop {
            if self.eat_modifier("readonly")? {
                readonly = true;
            } else if self.eat_modifier("required")? {
                required = true;
            } else if self.eat_modifier("default")? {
                is_default = true;
            } else {
                break;
            }
        }

        {
            let mark = self.mark();
            if self.eat_keyword("property") {
                self.skip_horizontal()?;
                if matches!(self.peek(), Some(':') | Some('{')) {
                    // `property` is also a valid property name (notably on QML
                    // animations). A colon/body means this is an assignment or
                    // child, not a property declaration.
                    self.restore(mark);
                } else {
                    return self.parse_property_decl(object, readonly, required, is_default, line);
                }
            }
        }
        {
            let mark = self.mark();
            if self.eat_keyword("signal") {
                self.skip_horizontal()?;
                if matches!(self.peek(), Some(':') | Some('{')) {
                    self.restore(mark);
                } else {
                    let name = self.parse_ident()?;
                    let parameters = self.parse_parameter_names()?;
                    self.consume_line_terminator()?;
                    object.signals.push(SignalDeclaration {
                        name,
                        parameters,
                        line,
                    });
                    return Ok(());
                }
            }
        }
        {
            let mark = self.mark();
            if self.eat_keyword("function") {
                self.skip_horizontal()?;
                if matches!(self.peek(), Some(':') | Some('{')) {
                    self.restore(mark);
                } else {
                    let name = self.parse_ident()?;
                    let parameters = self.parse_parameter_names()?;
                    self.skip_trivia()?;
                    let return_type = if self.peek() == Some(':') {
                        self.bump();
                        self.skip_horizontal()?;
                        let return_type = self.parse_type_name()?;
                        self.skip_trivia()?;
                        Some(return_type)
                    } else {
                        None
                    };
                    if self.peek() != Some('{') {
                        return Err(self.error("expected function body"));
                    }
                    let body = self.capture_balanced_braces()?;
                    object.functions.push(FunctionDeclaration {
                        name,
                        parameters,
                        return_type,
                        body,
                        line,
                    });
                    return Ok(());
                }
            }
        }
        {
            let mark = self.mark();
            if self.eat_keyword("enum") {
                self.skip_horizontal()?;
                if matches!(self.peek(), Some(':') | Some('{')) {
                    self.restore(mark);
                } else {
                    let name = self.parse_ident()?;
                    self.skip_horizontal()?;
                    if self.peek() != Some('{') {
                        return Err(self.error(format!("expected '{{' after enum name '{name}'")));
                    }
                    let members = self.parse_enum_body()?;
                    object.enums.push(EnumDeclaration { name, members, line });
                    return Ok(());
                }
            }
        }
        {
            let mark = self.mark();
            if self.eat_keyword("component") {
                self.skip_horizontal()?;
                if matches!(self.peek(), Some(':') | Some('{')) {
                    self.restore(mark);
                } else {
                    let name = self.parse_ident()?;
                    self.skip_horizontal()?;
                    if self.peek() != Some(':') {
                        return Err(self.error(format!(
                            "expected ':' after inline component name '{name}'"
                        )));
                    }
                    self.bump();
                    self.skip_trivia()?;
                    let body = self.parse_object()?;
                    object.components.push(ComponentDeclaration { name, body, line });
                    return Ok(());
                }
            }
        }

        if readonly || required || is_default {
            return Err(self.error("expected a property declaration after modifier"));
        }

        self.skip_trivia()?;
        let name = self.parse_qualified_ident()?;
        self.skip_horizontal()?;
        if self.eat_keyword("on") {
            // Property value sources: `Behavior on width { ... }`,
            // `NumberAnimation on x { ... }`, `RotationAnimator on rotation {}`.
            self.skip_horizontal()?;
            let property = self.parse_qualified_ident()?;
            self.skip_horizontal()?;
            if self.peek() != Some('{') {
                return Err(self.error(format!("expected '{{' after '{name} on {property}'")));
            }
            let mut value_source = self.parse_object_body(name, line)?;
            value_source.assignments.push(Assignment {
                name: "property".into(),
                value: ValueExpr::Binding(format!("\"{property}\"")),
                line,
            });
            object.children.push(value_source);
            return Ok(());
        }
        match self.peek() {
            Some(':') => {
                self.bump();
                let value = self.parse_value(&name)?;
                object.assignments.push(Assignment { name, value, line });
            }
            Some('{') => {
                let child = self.parse_object_body(name, line)?;
                object.children.push(child);
            }
            _ => {
                return Err(self.error(format!("expected ':' or '{{' after member '{name}'")));
            }
        }
        Ok(())
    }

    fn parse_property_decl(
        &mut self,
        object: &mut ObjectDecl,
        readonly: bool,
        required: bool,
        is_default: bool,
        line: usize,
    ) -> Result<()> {
        self.skip_horizontal()?;
        let type_name = self.parse_type_name()?;
        self.skip_horizontal()?;
        let name = self.parse_ident()?;
        self.skip_horizontal()?;
        let default = if self.peek() == Some(':') {
            self.bump();
            Some(self.parse_value(&name)?)
        } else {
            self.consume_line_terminator()?;
            None
        };
        let kind = if type_name == "list" || type_name.starts_with("list<") {
            PropertyKind::List
        } else {
            PropertyKind::parse(&type_name)
        };
        object.properties.push(PropertyDeclaration {
            name,
            type_name,
            kind,
            default,
            readonly,
            required,
            is_default,
            line,
        });
        Ok(())
    }

    fn parse_enum_body(&mut self) -> Result<Vec<EnumMember>> {
        self.expect_char('{')?;
        let mut members = Vec::new();
        loop {
            self.skip_trivia()?;
            if self.eof() {
                return Err(self.error("unterminated enum declaration"));
            }
            if self.peek() == Some('}') {
                self.bump();
                break;
            }
            if matches!(self.peek(), Some(',') | Some(';')) {
                self.bump();
                continue;
            }
            let line = self.line;
            let name = self.parse_ident()?;
            self.skip_horizontal()?;
            let value = if self.peek() == Some('=') {
                self.bump();
                self.skip_horizontal()?;
                let raw = self.capture_enum_value()?;
                let raw = raw.trim();
                if raw.is_empty() {
                    return Err(self.error("expected enum member value"));
                }
                Some(raw.to_string())
            } else {
                None
            };
            self.skip_horizontal()?;
            match self.peek() {
                Some(',') | Some(';') => {
                    self.bump();
                }
                Some('\n') | Some('}') | None => {}
                Some('/') if self.rest().starts_with("//") || self.rest().starts_with("/*") => {}
                Some(c) => {
                    return Err(self.error(format!(
                        "expected ',' or '}}' after enum member, found '{c}'"
                    )))
                }
            }
            members.push(EnumMember { name, value, line });
        }
        Ok(members)
    }

    fn capture_enum_value(&mut self) -> Result<String> {
        let start = self.pos;
        let mut stack: Vec<char> = Vec::new();
        let mut state = ScanState::Normal;
        let mut prev_significant: Option<char> = None;

        while let Some(c) = self.peek() {
            match state {
                ScanState::Normal => {
                    if stack.is_empty()
                        && (c == ','
                            || c == ';'
                            || c == '}'
                            || c == '\n'
                            || (c == '/'
                                && (self.rest().starts_with("//")
                                    || self.rest().starts_with("/*"))))
                    {
                        if c == '\n' && self.expression_continues_after_newline(prev_significant) {
                            self.bump();
                            continue;
                        }
                        break;
                    }
                    if c == '/' && self.peek_n(1) == Some('/') {
                        state = ScanState::LineComment;
                        self.bump();
                        self.bump();
                        continue;
                    }
                    if c == '/' && self.peek_n(1) == Some('*') {
                        state = ScanState::BlockComment;
                        self.bump();
                        self.bump();
                        continue;
                    }
                    if c == '"' || c == '\'' {
                        state = ScanState::String(c);
                        self.bump();
                        continue;
                    }
                    if c == '`' {
                        state = ScanState::Template;
                        self.bump();
                        continue;
                    }
                    if c == '/' && slash_starts_regex(prev_significant) {
                        state = ScanState::Regex;
                        self.bump();
                        continue;
                    }
                    match c {
                        '(' | '[' | '{' => stack.push(c),
                        ')' => {
                            if stack.pop() != Some('(') {
                                return Err(self.error("unbalanced ')' in enum value"));
                            }
                        }
                        ']' => {
                            if stack.pop() != Some('[') {
                                return Err(self.error("unbalanced ']' in enum value"));
                            }
                        }
                        '}' => match stack.pop() {
                            Some('{') => {}
                            _ => return Err(self.error("unbalanced '}' in enum value")),
                        },
                        _ => {}
                    }
                    if !c.is_whitespace() {
                        prev_significant = Some(c);
                    }
                    self.bump();
                }
                ScanState::String(quote) => {
                    if c == '\\' {
                        self.bump();
                        self.bump();
                    } else if c == quote {
                        state = ScanState::Normal;
                        prev_significant = Some(quote);
                        self.bump();
                    } else {
                        self.bump();
                    }
                }
                ScanState::Template => {
                    if c == '\\' {
                        self.bump();
                        self.bump();
                    } else if c == '`' {
                        state = ScanState::Normal;
                        prev_significant = Some('`');
                        self.bump();
                    } else {
                        self.bump();
                    }
                }
                ScanState::LineComment => {
                    self.bump();
                    if c == '\n' {
                        state = ScanState::Normal;
                    }
                }
                ScanState::BlockComment => {
                    if c == '*' && self.peek_n(1) == Some('/') {
                        self.bump();
                        self.bump();
                        state = ScanState::Normal;
                    } else {
                        self.bump();
                    }
                }
                ScanState::Regex => {
                    if c == '\\' {
                        self.bump();
                        self.bump();
                    } else if c == '/' {
                        state = ScanState::Normal;
                        prev_significant = Some('/');
                        self.bump();
                    } else if c == '\n' {
                        return Err(self.error("unterminated regular expression"));
                    } else {
                        self.bump();
                    }
                }
            }
        }

        if !stack.is_empty() {
            return Err(self.error("unbalanced delimiters in enum value"));
        }
        Ok(self.source[start..self.pos].trim().to_string())
    }

    fn parse_parameter_names(&mut self) -> Result<Vec<String>> {
        self.skip_horizontal()?;
        if self.peek() != Some('(') {
            return Ok(Vec::new());
        }
        self.bump();
        let start = self.pos;
        let mut depth = 1usize;
        let mut quote = None;
        while let Some(c) = self.peek() {
            if let Some(q) = quote {
                if c == '\\' {
                    self.bump();
                    self.bump();
                    continue;
                }
                if c == q {
                    quote = None;
                }
                self.bump();
                continue;
            }
            match c {
                '\'' | '"' | '`' => {
                    quote = Some(c);
                    self.bump();
                }
                '(' | '[' | '{' => {
                    depth += 1;
                    self.bump();
                }
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    self.bump();
                }
                ']' | '}' => {
                    depth = depth.saturating_sub(1);
                    self.bump();
                }
                _ => {
                    self.bump();
                }
            }
        }
        if depth != 0 {
            return Err(self.error("unterminated parameter list"));
        }
        let end = self.pos;
        self.expect_char(')')?;
        let raw = &self.source[start..end];
        let mut parameters = Vec::new();
        for segment in split_parameters(raw) {
            if let Some(name) = parameter_name(segment) {
                parameters.push(name);
            }
        }
        Ok(parameters)
    }

    fn consume_line_terminator(&mut self) -> Result<()> {
        self.skip_horizontal()?;
        if self.peek() == Some(';') {
            self.bump();
            return Ok(());
        }
        match self.peek() {
            Some('\n') | Some('}') | None => Ok(()),
            Some('/') if self.rest().starts_with("//") => Ok(()),
            Some(_) => Err(self.error("expected end of line")),
        }
    }

    fn parse_value(&mut self, name: &str) -> Result<ValueExpr> {
        // QML permits a binding to begin on the line after the colon:
        //     readonly property bool active:
        //         (a || b)
        //         && c
        self.skip_trivia()?;
        let handler = is_handler_name(name);
        match self.peek() {
            Some('[') => {
                // A leading `[` is usually a QML array literal, but it may also
                // be a JavaScript array expression with a member call such as
                // `[a, b].join("|")`. Keep the structured AST when the literal
                // stands alone; otherwise capture the whole expression as raw JS.
                let mark = self.mark();
                if let Ok(array) = self.parse_array() {
                    let after = self.mark();
                    self.skip_horizontal()?;
                    let chained = matches!(
                        self.peek(),
                        Some(
                            '.' | '[' | '(' | '?' | ':' | '+' | '-' | '*' | '/' | '%' | '&' | '|'
                                | '=' | '<' | '>' | '^'
                        )
                    );
                    if !chained {
                        self.restore(after);
                        return Ok(array);
                    }
                }
                self.restore(mark);
                let expression = self.parse_js_until_boundary(false, false)?;
                Ok(ValueExpr::Binding(expression))
            }
            Some('{') => {
                // Handlers always take a block. Other properties may also use a
                // block expression, but those are kept as raw JS.
                if handler {
                    let body = self.capture_balanced_braces()?;
                    Ok(ValueExpr::Binding(body))
                } else {
                    let body = self.parse_js_until_boundary(false, false)?;
                    Ok(ValueExpr::Binding(body))
                }
            }
            _ => {
                let mark = self.mark();
                if self.starts_ident() {
                    if let Ok(type_name) = self.parse_qualified_ident() {
                        if self.skip_horizontal().is_ok() && self.peek() == Some('{') {
                            let line = mark.line;
                            let child = self.parse_object_body(type_name, line)?;
                            return Ok(ValueExpr::Object(Box::new(child)));
                        }
                    }
                }
                self.restore(mark);
                let expression = self.parse_js_until_boundary(false, handler)?;
                Ok(ValueExpr::Binding(expression))
            }
        }
    }

    fn parse_array(&mut self) -> Result<ValueExpr> {
        self.enter_depth()?;
        let result = self.parse_array_inner();
        self.leave_depth();
        result
    }

    fn parse_array_inner(&mut self) -> Result<ValueExpr> {
        self.expect_char('[')?;
        let mut values = Vec::new();
        loop {
            self.skip_trivia()?;
            if self.eof() {
                return Err(self.error("unterminated array"));
            }
            if self.peek() == Some(']') {
                self.bump();
                break;
            }
            if self.peek() == Some(',') {
                self.bump();
                continue;
            }

            let mark = self.mark();
            let mut object_head = None;
            if self.starts_ident() {
                if let Ok(type_name) = self.parse_qualified_ident() {
                    if self.skip_horizontal().is_ok() && self.peek() == Some('{') {
                        object_head = Some(type_name);
                    }
                }
            }
            if let Some(type_name) = object_head {
                let line = mark.line;
                let child = self.parse_object_body(type_name, line)?;
                values.push(ValueExpr::Object(Box::new(child)));
            } else {
                self.restore(mark);
                let expression = self.parse_js_until_boundary(true, false)?;
                if expression.trim().is_empty() {
                    return Err(self.error("expected an array element"));
                }
                values.push(ValueExpr::Binding(expression));
            }

            self.skip_trivia()?;
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some(']') => {
                    self.bump();
                    break;
                }
                _ => return Err(self.error("expected ',' or ']' in array")),
            }
        }
        Ok(ValueExpr::Array(values))
    }

    fn capture_balanced_braces(&mut self) -> Result<String> {
        self.skip_horizontal()?;
        if self.peek() != Some('{') {
            return Err(self.error("expected a block"));
        }
        let start = self.pos;
        let mut depth = 0usize;
        let mut state = ScanState::Normal;
        let mut prev_significant = None;
        while let Some(c) = self.peek() {
            match state {
                ScanState::Normal => {
                    if c == '/' && self.peek_n(1) == Some('/') {
                        state = ScanState::LineComment;
                        self.bump();
                        self.bump();
                        continue;
                    }
                    if c == '/' && self.peek_n(1) == Some('*') {
                        state = ScanState::BlockComment;
                        self.bump();
                        self.bump();
                        continue;
                    }
                    if c == '"' || c == '\'' {
                        state = ScanState::String(c);
                        self.bump();
                        continue;
                    }
                    if c == '`' {
                        state = ScanState::Template;
                        self.bump();
                        continue;
                    }
                    if c == '/' && slash_starts_regex(prev_significant) {
                        state = ScanState::Regex;
                        self.bump();
                        continue;
                    }
                    if c == '{' {
                        depth += 1;
                    } else if c == '}' {
                        depth -= 1;
                        if depth == 0 {
                            self.bump();
                            return Ok(self.source[start..self.pos].to_string());
                        }
                    }
                    if !c.is_whitespace() {
                        prev_significant = Some(c);
                    }
                    self.bump();
                }
                ScanState::String(quote) => {
                    if c == '\\' {
                        self.bump();
                        self.bump();
                    } else if c == quote {
                        state = ScanState::Normal;
                        prev_significant = Some(quote);
                        self.bump();
                    } else {
                        self.bump();
                    }
                }
                ScanState::Template => {
                    if c == '\\' {
                        self.bump();
                        self.bump();
                    } else if c == '`' {
                        state = ScanState::Normal;
                        prev_significant = Some('`');
                        self.bump();
                    } else {
                        self.bump();
                    }
                }
                ScanState::LineComment => {
                    self.bump();
                    if c == '\n' {
                        state = ScanState::Normal;
                    }
                }
                ScanState::BlockComment => {
                    if c == '*' && self.peek_n(1) == Some('/') {
                        self.bump();
                        self.bump();
                        state = ScanState::Normal;
                    } else {
                        self.bump();
                    }
                }
                ScanState::Regex => {
                    if c == '\\' {
                        self.bump();
                        self.bump();
                    } else if c == '/' {
                        state = ScanState::Normal;
                        prev_significant = Some('/');
                        self.bump();
                    } else if c == '\n' {
                        return Err(self.error("unterminated regular expression"));
                    } else {
                        self.bump();
                    }
                }
            }
        }
        Err(self.error("unterminated block"))
    }

    fn expression_continues_after_newline(&self, previous: Option<char>) -> bool {
        // Postfix `++`/`--` at the end of a line ends the statement; the
        // trailing '+'/'-' must not be treated as a binary continuation.
        if matches!(previous, Some('+') | Some('-')) {
            let trimmed = self.source[..self.pos].trim_end();
            if trimmed.ends_with("++") || trimmed.ends_with("--") {
                return false;
            }
        }
        if previous.is_some_and(|c| {
            matches!(
                c,
                '?' | ':'
                    | '+'
                    | '-'
                    | '*'
                    | '/'
                    | '%'
                    | '&'
                    | '|'
                    | '='
                    | ','
                    | '.'
                    | '<'
                    | '>'
                    | '!'
                    | '^'
                    | '~'
            )
        }) {
            return true;
        }
        let rest = self.source[self.pos + 1..].trim_start();
        let mut chars = rest.chars();
        let first = chars.next();
        let second = chars.next();
        if first == Some('/') && matches!(second, Some('/') | Some('*')) {
            return false;
        }
        matches!(
            first,
            Some('?')
                | Some(':')
                | Some('+')
                | Some('-')
                | Some('*')
                | Some('/')
                | Some('%')
                | Some('&')
                | Some('|')
                | Some('=')
                | Some('!')
                | Some('~')
                | Some(',')
                | Some('.')
                | Some('<')
                | Some('>')
                | Some(')')
                | Some(']')
        )
    }

    fn parse_js_until_boundary(&mut self, stop_on_comma: bool, handler: bool) -> Result<String> {
        let start = self.pos;
        let mut stack: Vec<char> = Vec::new();
        let mut state = ScanState::Normal;
        let mut prev_significant: Option<char> = None;
        // `onTriggered: if (cond)\n    statement()` is a single JS statement
        // whose body starts on the next line. Consume that newline once after
        // the control header closes; the following newline ends the binding.
        let control_header = handler && starts_with_control_keyword(&self.source[start..]);
        let mut consumed_control_body_line = false;
        let mut control_header_closed = false;
        let mut control_body_started = false;

        while let Some(c) = self.peek() {
            match state {
                ScanState::Normal => {
                    if c == '/' && self.peek_n(1) == Some('/') {
                        state = ScanState::LineComment;
                        self.bump();
                        self.bump();
                        continue;
                    }
                    if c == '/' && self.peek_n(1) == Some('*') {
                        state = ScanState::BlockComment;
                        self.bump();
                        self.bump();
                        continue;
                    }
                    if c == '"' || c == '\'' {
                        state = ScanState::String(c);
                        self.bump();
                        continue;
                    }
                    if c == '`' {
                        state = ScanState::Template;
                        self.bump();
                        continue;
                    }
                    if c == '/' && slash_starts_regex(prev_significant) {
                        state = ScanState::Regex;
                        self.bump();
                        continue;
                    }
                    if stack.is_empty() {
                        if c == '\n' {
                            if control_header
                                && !consumed_control_body_line
                                && !control_body_started
                                && prev_significant == Some(')')
                            {
                                consumed_control_body_line = true;
                                self.bump();
                                continue;
                            }
                            if self.expression_continues_after_newline(prev_significant) {
                                self.bump();
                                continue;
                            }
                            break;
                        }
                        if c == ';' || c == '}' {
                            break;
                        }
                        if stop_on_comma && c == ',' {
                            break;
                        }
                        if c == ']' {
                            break;
                        }
                    }
                    let mut closed_header_here = false;
                    match c {
                        '(' | '[' | '{' => stack.push(c),
                        ')' => {
                            if stack.pop() != Some('(') {
                                return Err(self.error("unbalanced ')' in expression"));
                            }
                            if control_header && !control_header_closed && stack.is_empty() {
                                control_header_closed = true;
                                closed_header_here = true;
                            }
                        }
                        ']' => {
                            if stack.pop() != Some('[') {
                                return Err(self.error("unbalanced ']' in expression"));
                            }
                        }
                        '}' => match stack.pop() {
                            Some('{') => {}
                            _ => return Err(self.error("unbalanced '}' in expression")),
                        },
                        _ => {}
                    }
                    if !c.is_whitespace() {
                        if control_header && control_header_closed && !closed_header_here {
                            control_body_started = true;
                        }
                        prev_significant = Some(c);
                    }
                    self.bump();
                }
                ScanState::String(quote) => {
                    if c == '\\' {
                        self.bump();
                        self.bump();
                    } else if c == quote {
                        state = ScanState::Normal;
                        prev_significant = Some(quote);
                        self.bump();
                    } else {
                        self.bump();
                    }
                }
                ScanState::Template => {
                    if c == '\\' {
                        self.bump();
                        self.bump();
                    } else if c == '`' {
                        state = ScanState::Normal;
                        prev_significant = Some('`');
                        self.bump();
                    } else {
                        self.bump();
                    }
                }
                ScanState::LineComment => {
                    if c == '\n' && stack.is_empty() {
                        // Leave the newline for `consume_line_terminator`; the
                        // member parser treats it as the end of the binding even
                        // though the line ended with a comment.
                        break;
                    }
                    self.bump();
                    if c == '\n' {
                        state = ScanState::Normal;
                    }
                }
                ScanState::BlockComment => {
                    if c == '*' && self.peek_n(1) == Some('/') {
                        self.bump();
                        self.bump();
                        state = ScanState::Normal;
                    } else {
                        self.bump();
                    }
                }
                ScanState::Regex => {
                    if c == '\\' {
                        self.bump();
                        self.bump();
                    } else if c == '/' {
                        state = ScanState::Normal;
                        prev_significant = Some('/');
                        self.bump();
                    } else if c == '\n' {
                        return Err(self.error("unterminated regular expression"));
                    } else {
                        self.bump();
                    }
                }
            }
        }

        if !stack.is_empty() {
            return Err(self.error("unbalanced delimiters in expression"));
        }
        let result = self.source[start..self.pos].trim().to_string();
        if self.peek() == Some(';') {
            self.bump();
        }
        Ok(result)
    }
}

#[derive(Debug, Clone, Copy)]
enum ScanState {
    Normal,
    String(char),
    Template,
    LineComment,
    BlockComment,
    Regex,
}

fn parse_comment_pragma(text: &str, line: usize) -> Option<Pragma> {
    let after_marker = text.trim_start().strip_prefix('@')?.trim_start();
    if !after_marker.starts_with("pragma") {
        return None;
    }
    let rest = &after_marker["pragma".len()..];
    if !rest.is_empty() && !rest.starts_with(|c: char| c.is_whitespace() || c == ':') {
        return None;
    }
    let rest = rest.trim_start();
    let end = rest
        .char_indices()
        .find(|&(_, c)| !(c == '_' || c.is_alphanumeric()))
        .map(|(index, _)| index)
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    let name = rest[..end].to_string();
    let value = rest[end..].trim_start();
    let value = value.strip_prefix(':').unwrap_or(value).trim();
    Some(Pragma {
        name,
        value: (!value.is_empty()).then(|| value.to_string()),
        line,
        comment_directive: true,
    })
}

fn split_parameters(raw: &str) -> Vec<&str> {
    let mut result = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut quote = None;
    let bytes = raw.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        let c = bytes[index] as char;
        if let Some(q) = quote {
            if c == '\\' {
                index += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            index += 1;
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                result.push(&raw[start..index]);
                start = index + 1;
            }
            _ => {}
        }
        index += 1;
    }
    if start < raw.len() {
        result.push(&raw[start..]);
    }
    result
}

fn trim_parameter_default(segment: &str) -> &str {
    let mut chars = segment.char_indices().peekable();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut prev: Option<char> = None;
    while let Some((index, c)) = chars.next() {
        if let Some(q) = quote {
            if c == '\\' {
                chars.next();
            } else if c == q {
                quote = None;
            }
            prev = Some(c);
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '=' if depth == 0
                && !matches!(prev, Some('=' | '!' | '<' | '>'))
                && !matches!(chars.peek(), Some((_, '=' | '>'))) =>
            {
                return &segment[..index];
            }
            _ => {}
        }
        prev = Some(c);
    }
    segment
}

fn parameter_type_boundary(segment: &str) -> &str {
    let mut chars = segment.char_indices().peekable();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    while let Some((index, c)) = chars.next() {
        if let Some(q) = quote {
            if c == '\\' {
                chars.next();
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ':' if depth == 0 => return &segment[..index],
            _ => {}
        }
    }
    segment
}

fn parameter_name(segment: &str) -> Option<String> {
    let segment = trim_parameter_default(segment);
    let before_type = parameter_type_boundary(segment);
    last_identifier(before_type)
}

fn last_identifier(segment: &str) -> Option<String> {
    let mut result = None;
    let mut current = String::new();
    for c in segment.chars() {
        if c == '_' || c == '$' || c.is_alphanumeric() {
            current.push(c);
        } else if !current.is_empty() {
            if current
                .chars()
                .next()
                .is_some_and(|c| c == '_' || c == '$' || c.is_alphabetic())
            {
                result = Some(std::mem::take(&mut current));
            } else {
                current.clear();
            }
        }
    }
    if !current.is_empty()
        && current
            .chars()
            .next()
            .is_some_and(|c| c == '_' || c == '$' || c.is_alphabetic())
    {
        result = Some(current);
    }
    result
}

fn is_handler_name(name: &str) -> bool {
    // Plain signal handlers (`onClicked`), attached handlers (`Keys.onPressed`,
    // `Component.onCompleted`) and grouped handlers all end in `on<Uppercase>`.
    let last = name.rsplit('.').next().unwrap_or(name);
    last.starts_with("on")
        && last
            .chars()
            .nth(2)
            .is_some_and(|c| c.is_ascii_uppercase())
}

fn starts_with_control_keyword(source: &str) -> bool {
    let trimmed = source.trim_start();
    let word_len = trimmed
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
        .map(char::len_utf8)
        .sum::<usize>();
    let word = &trimmed[..word_len];
    matches!(word, "if" | "for" | "while" | "with")
}

fn slash_starts_regex(prev: Option<char>) -> bool {
    match prev {
        None => true,
        Some(c) => matches!(
            c,
            '(' | '['
                | '{'
                | '='
                | ','
                | ':'
                | ';'
                | '!'
                | '&'
                | '|'
                | '?'
                | '+'
                | '-'
                | '*'
                | '%'
                | '^'
                | '~'
                | '<'
                | '>'
                | '\n'
        ),
    }
}
