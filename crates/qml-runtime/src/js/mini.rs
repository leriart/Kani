//! Small built-in JavaScript subset interpreter.
//!
//! This is intentionally not a complete ECMAScript engine: it covers the
//! expression and statement forms used by QML bindings, signal handlers and
//! simple helper functions in the headless test harness. The public boundary
//! is [`crate::js::JsEngine`], so a QuickJS-backed engine can replace it later.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use regex::Regex as RustRegex;

use super::{FunctionInfo, JsEngine, JsError, JsFlow, JsHost};
use crate::object::ObjectId;
use crate::value::{FunctionRef, QmlValue};


#[derive(Default)]
struct FastHasher(u64);

impl Hasher for FastHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let mut hash = self.0;
        for &byte in bytes {
            hash = (hash ^ byte as u64).wrapping_mul(0x100000001b3);
        }
        self.0 = hash;
    }
}

type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;

// ---------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Number(f64),
    Str(String),
    Regex(String, String),
    Punct(String),
    Eof,
}

#[derive(Debug, Clone)]
struct Token {
    tok: Tok,
    line: usize,
}

fn regex_allowed_after(tokens: &[Token]) -> bool {
    match tokens.last().map(|token| &token.tok) {
        None => true,
        Some(Tok::Punct(punct)) => matches!(
            punct.as_str(),
            "(" | "[" | "{" | "," | ";" | ":" | "=" | "==" | "===" | "!=" | "!=="
                | "!" | "&&" | "||" | "??" | "?" | "+" | "-" | "*" | "/" | "%"
                | "<" | ">" | "<=" | ">=" | "&" | "|" | "^" | "~" | "=>" | "+="
                | "-=" | "*=" | "/=" | "%="
        ),
        Some(Tok::Ident(name)) => matches!(
            name.as_str(),
            "return" | "typeof" | "case" | "delete" | "in" | "of" | "new" | "void"
                | "instanceof" | "else" | "do"
        ),
        _ => false,
    }
}

fn lex(source: &str) -> Result<Vec<Token>, JsError> {
    let chars: Vec<char> = source.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    let mut line = 1usize;

    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            i += 2;
            let mut closed = false;
            while i + 1 < chars.len() {
                if chars[i] == '\n' {
                    line += 1;
                }
                if chars[i] == '*' && chars[i + 1] == '/' {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return Err(JsError::new("unterminated block comment").at_line(line));
            }
            continue;
        }
        if c == '"' || c == '\'' {
            let quote = c;
            let start_line = line;
            i += 1;
            let mut value = String::new();
            let mut closed = false;
            while i < chars.len() {
                let ch = chars[i];
                if ch == quote {
                    i += 1;
                    closed = true;
                    break;
                }
                if ch == '\n' {
                    return Err(JsError::new("unterminated string literal").at_line(start_line));
                }
                if ch == '\\' {
                    i += 1;
                    if i >= chars.len() {
                        break;
                    }
                    let esc = chars[i];
                    match esc {
                        'n' => value.push('\n'),
                        'r' => value.push('\r'),
                        't' => value.push('\t'),
                        'b' => value.push('\u{0008}'),
                        'f' => value.push('\u{000c}'),
                        '0' => value.push('\0'),
                        '\\' => value.push('\\'),
                        '\'' => value.push('\''),
                        '"' => value.push('"'),
                        'u' => {
                            if i + 4 < chars.len() {
                                let hex: String = chars[i + 1..=i + 4].iter().collect();
                                if let Ok(code) = u32::from_str_radix(&hex, 16) {
                                    if let Some(ch) = char::from_u32(code) {
                                        value.push(ch);
                                        i += 4;
                                    } else {
                                        value.push('u');
                                    }
                                } else {
                                    value.push('u');
                                }
                            } else {
                                value.push('u');
                            }
                        }
                        'x' => {
                            if i + 2 < chars.len() {
                                let hex: String = chars[i + 1..=i + 2].iter().collect();
                                if let Ok(code) = u32::from_str_radix(&hex, 16) {
                                    if let Some(ch) = char::from_u32(code) {
                                        value.push(ch);
                                        i += 2;
                                    } else {
                                        value.push('x');
                                    }
                                } else {
                                    value.push('x');
                                }
                            } else {
                                value.push('x');
                            }
                        }
                        other => value.push(other),
                    }
                    i += 1;
                    continue;
                }
                value.push(ch);
                i += 1;
            }
            if !closed {
                return Err(JsError::new("unterminated string literal").at_line(start_line));
            }
            tokens.push(Token {
                tok: Tok::Str(value),
                line: start_line,
            });
            continue;
        }
        if c == '`' {
            // Simple template literal without interpolation is accepted as a
            // plain string; interpolation is deferred to the full JS engine.
            let start_line = line;
            i += 1;
            let mut value = String::new();
            let mut closed = false;
            while i < chars.len() {
                let ch = chars[i];
                if ch == '`' {
                    i += 1;
                    closed = true;
                    break;
                }
                if ch == '$' && i + 1 < chars.len() && chars[i + 1] == '{' {
                    return Err(JsError::new(
                        "template literal interpolation is not supported by MiniJs",
                    )
                    .at_line(start_line));
                }
                if ch == '\n' {
                    line += 1;
                }
                if ch == '\\' && i + 1 < chars.len() {
                    let esc = chars[i + 1];
                    match esc {
                        'n' => value.push('\n'),
                        'r' => value.push('\r'),
                        't' => value.push('\t'),
                        '`' => value.push('`'),
                        '\\' => value.push('\\'),
                        other => value.push(other),
                    }
                    i += 2;
                    continue;
                }
                value.push(ch);
                i += 1;
            }
            if !closed {
                return Err(JsError::new("unterminated template literal").at_line(start_line));
            }
            tokens.push(Token {
                tok: Tok::Str(value),
                line: start_line,
            });
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] != '/' && chars[i + 1] != '*' && regex_allowed_after(&tokens) {
            let start_line = line;
            i += 1;
            let mut pattern = String::new();
            let mut in_class = false;
            let mut closed = false;
            while i < chars.len() {
                let ch = chars[i];
                if ch == '\\' {
                    pattern.push(ch);
                    i += 1;
                    if i < chars.len() {
                        pattern.push(chars[i]);
                        i += 1;
                    }
                    continue;
                }
                if ch == '\n' {
                    return Err(JsError::new("unterminated regular expression").at_line(start_line));
                }
                if ch == '[' {
                    in_class = true;
                } else if ch == ']' {
                    in_class = false;
                } else if ch == '/' && !in_class {
                    i += 1;
                    closed = true;
                    break;
                }
                pattern.push(ch);
                i += 1;
            }
            if !closed {
                return Err(JsError::new("unterminated regular expression").at_line(start_line));
            }
            let mut flags = String::new();
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                flags.push(chars[i]);
                i += 1;
            }
            tokens.push(Token {
                tok: Tok::Regex(pattern, flags),
                line: start_line,
            });
            continue;
        }
        if c.is_ascii_digit()
            || (c == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit())
        {
            let start = i;
            if c == '0' && i + 1 < chars.len() && (chars[i + 1] == 'x' || chars[i + 1] == 'X') {
                i += 2;
                let hex_start = i;
                while i < chars.len() && chars[i].is_ascii_hexdigit() {
                    i += 1;
                }
                let hex: String = chars[hex_start..i].iter().collect();
                let value = u64::from_str_radix(&hex, 16)
                    .map(|v| v as f64)
                    .unwrap_or(f64::NAN);
                tokens.push(Token {
                    tok: Tok::Number(value),
                    line,
                });
                continue;
            }
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            if i < chars.len() && chars[i] == '.' {
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                let save = i;
                i += 1;
                if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
                    i += 1;
                }
                let digits_start = i;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                if i == digits_start {
                    i = save;
                }
            }
            let text: String = chars[start..i].iter().collect();
            let value = text.parse::<f64>().unwrap_or(f64::NAN);
            tokens.push(Token {
                tok: Tok::Number(value),
                line,
            });
            continue;
        }
        if c.is_alphabetic() || c == '_' || c == '$' {
            let start = i;
            i += 1;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            let name: String = chars[start..i].iter().collect();
            tokens.push(Token {
                tok: Tok::Ident(name),
                line,
            });
            continue;
        }

        // Punctuation and operators, longest match first.
        let rest: String = chars[i..chars.len().min(i + 3)].iter().collect();
        let mut matched = None;
        for op in [
            "===", "!==", "&&=", "||=", "??=", ">>>", "==", "!=", "<=", ">=", "&&", "||", "??",
            "++", "--", "+=", "-=", "*=", "/=", "%=", "^=", "&=", "|=", "=>", "?.", "**",
        ] {
            if rest.starts_with(op) {
                matched = Some(op);
                break;
            }
        }
        if let Some(op) = matched {
            i += op.chars().count();
            tokens.push(Token {
                tok: Tok::Punct(op.to_string()),
                line,
            });
            continue;
        }
        if "+-*/%!=<>?:.,;(){}[]&|^~".contains(c) {
            i += 1;
            tokens.push(Token {
                tok: Tok::Punct(c.to_string()),
                line,
            });
            continue;
        }
        return Err(JsError::new(format!("unexpected character '{c}'")).at_line(line));
    }

    tokens.push(Token {
        tok: Tok::Eof,
        line,
    });
    Ok(tokens)
}

// ---------------------------------------------------------------------------
// AST
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Stmt {
    Empty,
    Block(Vec<Stmt>),
    VarDecl(Vec<(String, Option<Expr>)>),
    Expr(Expr),
    If {
        cond: Expr,
        then_branch: Box<Stmt>,
        else_branch: Option<Box<Stmt>>,
    },
    While {
        cond: Expr,
        body: Box<Stmt>,
    },
    For {
        init: Option<Box<Stmt>>,
        cond: Option<Expr>,
        update: Option<Expr>,
        body: Box<Stmt>,
    },
    Return(Option<Expr>),
    Break,
    Continue,
    FunctionDecl {
        name: String,
        params: Vec<String>,
        body: Vec<Stmt>,
    },
    Try {
        body: Box<Stmt>,
        param: Option<String>,
        handler: Option<Box<Stmt>>,
        finalizer: Option<Box<Stmt>>,
    },
    ForIn {
        var_name: String,
        object: Expr,
        body: Box<Stmt>,
        of: bool,
    },
    Switch {
        discriminant: Expr,
        cases: Vec<(Option<Expr>, Vec<Stmt>)>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnOp {
    Not,
    Neg,
    Pos,
    Typeof,
    BitNot,
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    StrictEq,
    StrictNe,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    UShr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LogicalOp {
    And,
    Or,
    Nullish,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssignOp {
    Assign,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    BitXor,
    BitAnd,
    BitOr,
    Or,
    And,
    Nullish,
}

#[derive(Debug, Clone)]
enum AssignTarget {
    Ident(String),
    Member {
        object: Box<Expr>,
        property: String,
    },
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
    },
}

#[derive(Debug, Clone)]
enum Expr {
    Number(f64),
    String(String),
    Bool(bool),
    Null,
    Undefined,
    Ident(String),
    Array(Vec<Expr>),
    Object(Vec<(String, Expr)>),
    Unary {
        op: UnOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Logical {
        op: LogicalOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Conditional {
        cond: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
    },
    Assign {
        target: AssignTarget,
        op: AssignOp,
        value: Box<Expr>,
    },
    Update {
        target: AssignTarget,
        increment: bool,
        prefix: bool,
    },
    Member {
        object: Box<Expr>,
        property: String,
    },
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    Regex(String, String),
    FunctionExpr {
        params: Vec<String>,
        body: Rc<Vec<Stmt>>,
        #[allow(dead_code)]
        arrow: bool,
    },
    New {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    OptionalChain {
        base: Box<Expr>,
        steps: Vec<ChainStep>,
    },
}

#[derive(Debug, Clone)]
enum ChainStep {
    Member {
        property: String,
        optional: bool,
    },
    Index {
        index: Box<Expr>,
        optional: bool,
    },
    Call {
        args: Vec<Expr>,
        optional: bool,
    },
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> &Tok {
        &self.tokens[self.pos.min(self.tokens.len() - 1)].tok
    }

    fn line(&self) -> usize {
        self.tokens[self.pos.min(self.tokens.len() - 1)].line
    }

    fn error<T>(&self, message: impl Into<String>) -> Result<T, JsError> {
        Err(JsError::new(message).at_line(self.line()))
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek(), Tok::Eof)
    }

    fn is_punct(&self, punct: &str) -> bool {
        matches!(self.peek(), Tok::Punct(value) if value == punct)
    }

    fn eat_punct(&mut self, punct: &str) -> bool {
        if self.is_punct(punct) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect_punct(&mut self, punct: &str) -> Result<(), JsError> {
        if self.eat_punct(punct) {
            Ok(())
        } else {
            self.error(format!("expected '{punct}'"))
        }
    }

    fn is_ident(&self, name: &str) -> bool {
        matches!(self.peek(), Tok::Ident(value) if value == name)
    }

    fn eat_ident(&mut self, name: &str) -> bool {
        if self.is_ident(name) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn take_ident(&mut self) -> Result<String, JsError> {
        match self.peek().clone() {
            Tok::Ident(value) => {
                self.pos += 1;
                Ok(value)
            }
            other => self.error(format!("expected identifier, found {other:?}")),
        }
    }

    fn take_property_name(&mut self) -> Result<String, JsError> {
        match self.peek().clone() {
            Tok::Ident(value) => {
                self.pos += 1;
                Ok(value)
            }
            Tok::Str(value) => {
                self.pos += 1;
                Ok(value)
            }
            Tok::Number(value) => {
                self.pos += 1;
                Ok(QmlValue::Number(value).to_js_string())
            }
            other => self.error(format!("expected property name, found {other:?}")),
        }
    }

    fn parse_call_args_after_paren(&mut self) -> Result<Vec<Expr>, JsError> {
        let mut args = Vec::new();
        if !self.is_punct(")") {
            loop {
                args.push(self.parse_assignment()?);
                if !self.eat_punct(",") {
                    break;
                }
                if self.is_punct(")") {
                    break;
                }
            }
        }
        self.expect_punct(")")?;
        Ok(args)
    }

    fn parse_param_list(&mut self) -> Result<Vec<String>, JsError> {
        let mut params = Vec::new();
        if !self.eat_punct("(") {
            return Ok(params);
        }
        if self.eat_punct(")") {
            return Ok(params);
        }
        loop {
            let name = self.take_ident()?;
            params.push(name);
            if !self.eat_punct(",") {
                break;
            }
            if self.is_punct(")") {
                break;
            }
        }
        self.expect_punct(")")?;
        Ok(params)
    }

    fn parse_function_expr(&mut self, arrow: bool) -> Result<Expr, JsError> {
        let params = self.parse_param_list()?;
        let body = if arrow && !self.is_punct("{") {
            let expr = self.parse_assignment()?;
            vec![Stmt::Return(Some(expr))]
        } else if self.is_punct("{") {
            match self.parse_block()? {
                Stmt::Block(statements) => statements,
                _ => Vec::new(),
            }
        } else {
            return self.error("expected function body");
        };
        Ok(Expr::FunctionExpr {
            params,
            body: Rc::new(body),
            arrow,
        })
    }

    fn parse_program(&mut self) -> Result<Vec<Stmt>, JsError> {
        let mut statements = Vec::new();
        while !self.at_eof() {
            statements.push(self.parse_stmt()?);
        }
        Ok(statements)
    }

    fn parse_stmt(&mut self) -> Result<Stmt, JsError> {
        if self.eat_punct(";") {
            return Ok(Stmt::Empty);
        }
        if self.is_punct("{") {
            return self.parse_block();
        }
        if self.is_ident("let") || self.is_ident("const") || self.is_ident("var") {
            self.pos += 1;
            let decl = self.parse_var_decl()?;
            self.eat_punct(";");
            return Ok(decl);
        }
        if self.eat_ident("if") {
            self.expect_punct("(")?;
            let cond = self.parse_expression()?;
            self.expect_punct(")")?;
            let then_branch = Box::new(self.parse_stmt()?);
            let else_branch = if self.eat_ident("else") {
                Some(Box::new(self.parse_stmt()?))
            } else {
                None
            };
            return Ok(Stmt::If {
                cond,
                then_branch,
                else_branch,
            });
        }
        if self.eat_ident("while") {
            self.expect_punct("(")?;
            let cond = self.parse_expression()?;
            self.expect_punct(")")?;
            let body = Box::new(self.parse_stmt()?);
            return Ok(Stmt::While { cond, body });
        }
        if self.eat_ident("switch") {
            self.expect_punct("(")?;
            let discriminant = self.parse_expression()?;
            self.expect_punct(")")?;
            self.expect_punct("{")?;
            let mut cases: Vec<(Option<Expr>, Vec<Stmt>)> = Vec::new();
            loop {
                while self.eat_punct(";") {}
                if self.eat_punct("}") {
                    break;
                }
                let label = if self.eat_ident("case") {
                    let expr = self.parse_expression()?;
                    self.expect_punct(":")?;
                    Some(expr)
                } else if self.eat_ident("default") {
                    self.expect_punct(":")?;
                    None
                } else {
                    return self.error("expected case or default in switch");
                };
                let mut statements = Vec::new();
                while !self.is_punct("}") && !self.is_ident("case") && !self.is_ident("default") {
                    if self.at_eof() {
                        return self.error("unterminated switch");
                    }
                    statements.push(self.parse_stmt()?);
                }
                cases.push((label, statements));
            }
            return Ok(Stmt::Switch {
                discriminant,
                cases,
            });
        }
        if self.eat_ident("try") {
            let body = Box::new(self.parse_block()?);
            let mut param = None;
            let mut handler = None;
            if self.eat_ident("catch") {
                if self.eat_punct("(") {
                    param = Some(self.take_ident()?);
                    self.expect_punct(")")?;
                }
                handler = Some(Box::new(self.parse_block()?));
            }
            let finalizer = if self.eat_ident("finally") {
                Some(Box::new(self.parse_block()?))
            } else {
                None
            };
            return Ok(Stmt::Try {
                body,
                param,
                handler,
                finalizer,
            });
        }
        if self.eat_ident("for") {
            self.expect_punct("(")?;
            let mark = self.pos;
            if self.is_ident("let") || self.is_ident("const") || self.is_ident("var") {
                self.pos += 1;
                if let Ok(var_name) = self.take_ident() {
                    let of = if self.eat_ident("in") {
                        Some(false)
                    } else if self.eat_ident("of") {
                        Some(true)
                    } else {
                        None
                    };
                    if let Some(of) = of {
                        let object = self.parse_expression()?;
                        self.expect_punct(")")?;
                        let body = Box::new(self.parse_stmt()?);
                        return Ok(Stmt::ForIn {
                            var_name,
                            object,
                            body,
                            of,
                        });
                    }
                }
            }
            self.pos = mark;
            let init = if self.eat_punct(";") {
                None
            } else if self.is_ident("let") || self.is_ident("const") || self.is_ident("var") {
                self.pos += 1;
                let decl = self.parse_var_decl()?;
                self.expect_punct(";")?;
                Some(Box::new(decl))
            } else {
                let expr = self.parse_expression()?;
                self.expect_punct(";")?;
                Some(Box::new(Stmt::Expr(expr)))
            };
            let cond = if self.is_punct(";") {
                None
            } else {
                Some(self.parse_expression()?)
            };
            self.expect_punct(";")?;
            let update = if self.is_punct(")") {
                None
            } else {
                Some(self.parse_expression()?)
            };
            self.expect_punct(")")?;
            let body = Box::new(self.parse_stmt()?);
            return Ok(Stmt::For {
                init,
                cond,
                update,
                body,
            });
        }
        if self.eat_ident("return") {
            let value = if self.is_punct(";") || self.is_punct("}") || self.at_eof() {
                None
            } else {
                Some(self.parse_expression()?)
            };
            self.eat_punct(";");
            return Ok(Stmt::Return(value));
        }
        if self.eat_ident("break") {
            self.eat_punct(";");
            return Ok(Stmt::Break);
        }
        if self.eat_ident("continue") {
            self.eat_punct(";");
            return Ok(Stmt::Continue);
        }
        if self.eat_ident("function") {
            let name = self.take_ident()?;
            let params = self.parse_param_list()?;
            let body = match self.parse_block()? {
                Stmt::Block(statements) => statements,
                _ => Vec::new(),
            };
            return Ok(Stmt::FunctionDecl { name, params, body });
        }
        let expr = self.parse_expression()?;
        self.eat_punct(";");
        Ok(Stmt::Expr(expr))
    }

    fn parse_block(&mut self) -> Result<Stmt, JsError> {
        self.expect_punct("{")?;
        let mut statements = Vec::new();
        while !self.is_punct("}") {
            if self.at_eof() {
                return self.error("unterminated block");
            }
            statements.push(self.parse_stmt()?);
        }
        self.expect_punct("}")?;
        Ok(Stmt::Block(statements))
    }

    fn parse_var_decl(&mut self) -> Result<Stmt, JsError> {
        let mut decls = Vec::new();
        loop {
            let name = self.take_ident()?;
            let init = if self.eat_punct("=") {
                Some(self.parse_assignment()?)
            } else {
                None
            };
            decls.push((name, init));
            if !self.eat_punct(",") {
                break;
            }
        }
        Ok(Stmt::VarDecl(decls))
    }

    fn parse_expression(&mut self) -> Result<Expr, JsError> {
        self.parse_assignment()
    }

    fn parse_assignment(&mut self) -> Result<Expr, JsError> {
        let left = self.parse_conditional()?;
        let op = if self.eat_punct("=") {
            Some(AssignOp::Assign)
        } else if self.eat_punct("+=") {
            Some(AssignOp::Add)
        } else if self.eat_punct("-=") {
            Some(AssignOp::Sub)
        } else if self.eat_punct("*=") {
            Some(AssignOp::Mul)
        } else if self.eat_punct("/=") {
            Some(AssignOp::Div)
        } else if self.eat_punct("%=") {
            Some(AssignOp::Mod)
        } else if self.eat_punct("^=") {
            Some(AssignOp::BitXor)
        } else if self.eat_punct("&=") {
            Some(AssignOp::BitAnd)
        } else if self.eat_punct("|=") {
            Some(AssignOp::BitOr)
        } else if self.eat_punct("||=") {
            Some(AssignOp::Or)
        } else if self.eat_punct("&&=") {
            Some(AssignOp::And)
        } else if self.eat_punct("??=") {
            Some(AssignOp::Nullish)
        } else {
            None
        };
        if let Some(op) = op {
            let target = expr_to_target(left)?;
            let value = Box::new(self.parse_assignment()?);
            return Ok(Expr::Assign {
                target,
                op,
                value,
            });
        }
        Ok(left)
    }

    fn parse_conditional(&mut self) -> Result<Expr, JsError> {
        let cond = self.parse_nullish()?;
        if self.eat_punct("?") {
            let then_expr = self.parse_assignment()?;
            self.expect_punct(":")?;
            let else_expr = self.parse_assignment()?;
            Ok(Expr::Conditional {
                cond: Box::new(cond),
                then_expr: Box::new(then_expr),
                else_expr: Box::new(else_expr),
            })
        } else {
            Ok(cond)
        }
    }

    fn parse_nullish(&mut self) -> Result<Expr, JsError> {
        let mut left = self.parse_or()?;
        while self.eat_punct("??") {
            let right = self.parse_or()?;
            left = Expr::Logical {
                op: LogicalOp::Nullish,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_or(&mut self) -> Result<Expr, JsError> {
        let mut left = self.parse_and()?;
        while self.eat_punct("||") {
            let right = self.parse_and()?;
            left = Expr::Logical {
                op: LogicalOp::Or,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, JsError> {
        let mut left = self.parse_equality()?;
        while self.eat_punct("&&") {
            let right = self.parse_equality()?;
            left = Expr::Logical {
                op: LogicalOp::And,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_equality(&mut self) -> Result<Expr, JsError> {
        let mut left = self.parse_bitwise_or()?;
        loop {
            let op = if self.eat_punct("===") {
                Some(BinOp::StrictEq)
            } else if self.eat_punct("!==") {
                Some(BinOp::StrictNe)
            } else if self.eat_punct("==") {
                Some(BinOp::Eq)
            } else if self.eat_punct("!=") {
                Some(BinOp::Ne)
            } else {
                None
            };
            let Some(op) = op else { break };
            let right = self.parse_bitwise_or()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_bitwise_or(&mut self) -> Result<Expr, JsError> {
        let mut left = self.parse_bitwise_xor()?;
        while self.eat_punct("|") {
            let right = self.parse_bitwise_xor()?;
            left = Expr::Binary { op: BinOp::BitOr, left: Box::new(left), right: Box::new(right) };
        }
        Ok(left)
    }

    fn parse_bitwise_xor(&mut self) -> Result<Expr, JsError> {
        let mut left = self.parse_bitwise_and()?;
        while self.eat_punct("^") {
            let right = self.parse_bitwise_and()?;
            left = Expr::Binary { op: BinOp::BitXor, left: Box::new(left), right: Box::new(right) };
        }
        Ok(left)
    }

    fn parse_bitwise_and(&mut self) -> Result<Expr, JsError> {
        let mut left = self.parse_shift()?;
        while self.eat_punct("&") {
            let right = self.parse_shift()?;
            left = Expr::Binary { op: BinOp::BitAnd, left: Box::new(left), right: Box::new(right) };
        }
        Ok(left)
    }

    fn parse_shift(&mut self) -> Result<Expr, JsError> {
        let mut left = self.parse_relational()?;
        loop {
            let op = if self.eat_punct("<<") {
                Some(BinOp::Shl)
            } else if self.eat_punct(">>") {
                Some(BinOp::Shr)
            } else if self.eat_punct(">>>") {
                Some(BinOp::UShr)
            } else {
                None
            };
            let Some(op) = op else { break };
            let right = self.parse_relational()?;
            left = Expr::Binary { op, left: Box::new(left), right: Box::new(right) };
        }
        Ok(left)
    }

    fn parse_relational(&mut self) -> Result<Expr, JsError> {
        let mut left = self.parse_additive()?;
        loop {
            let op = if self.eat_punct("<=") {
                Some(BinOp::Le)
            } else if self.eat_punct(">=") {
                Some(BinOp::Ge)
            } else if self.eat_punct("<") {
                Some(BinOp::Lt)
            } else if self.eat_punct(">") {
                Some(BinOp::Gt)
            } else {
                None
            };
            let Some(op) = op else { break };
            let right = self.parse_additive()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_additive(&mut self) -> Result<Expr, JsError> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let op = if self.eat_punct("+") {
                Some(BinOp::Add)
            } else if self.eat_punct("-") {
                Some(BinOp::Sub)
            } else {
                None
            };
            let Some(op) = op else { break };
            let right = self.parse_multiplicative()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, JsError> {
        let mut left = self.parse_unary()?;
        loop {
            let op = if self.eat_punct("*") {
                Some(BinOp::Mul)
            } else if self.eat_punct("/") {
                Some(BinOp::Div)
            } else if self.eat_punct("%") {
                Some(BinOp::Mod)
            } else {
                None
            };
            let Some(op) = op else { break };
            let right = self.parse_unary()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, JsError> {
        if self.eat_punct("!") {
            return Ok(Expr::Unary {
                op: UnOp::Not,
                expr: Box::new(self.parse_unary()?),
            });
        }
        if self.eat_punct("-") {
            return Ok(Expr::Unary {
                op: UnOp::Neg,
                expr: Box::new(self.parse_unary()?),
            });
        }
        if self.eat_punct("+") {
            return Ok(Expr::Unary {
                op: UnOp::Pos,
                expr: Box::new(self.parse_unary()?),
            });
        }
        if self.eat_punct("~") {
            return Ok(Expr::Unary {
                op: UnOp::BitNot,
                expr: Box::new(self.parse_unary()?),
            });
        }
        if self.eat_ident("delete") {
            return Ok(Expr::Unary {
                op: UnOp::Delete,
                expr: Box::new(self.parse_unary()?),
            });
        }
        if self.eat_ident("typeof") {
            return Ok(Expr::Unary {
                op: UnOp::Typeof,
                expr: Box::new(self.parse_unary()?),
            });
        }
        if self.eat_punct("++") {
            let expr = self.parse_unary()?;
            let target = expr_to_target(expr)?;
            return Ok(Expr::Update {
                target,
                increment: true,
                prefix: true,
            });
        }
        if self.eat_punct("--") {
            let expr = self.parse_unary()?;
            let target = expr_to_target(expr)?;
            return Ok(Expr::Update {
                target,
                increment: false,
                prefix: true,
            });
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expr, JsError> {
        let mut normal = self.parse_primary()?;
        let mut chain: Option<(Expr, Vec<ChainStep>)> = None;
        loop {
            let step = if self.eat_punct("?.") {
                if self.eat_punct("[") {
                    let index = self.parse_expression()?;
                    self.expect_punct("]")?;
                    ChainStep::Index {
                        index: Box::new(index),
                        optional: true,
                    }
                } else if self.eat_punct("(") {
                    ChainStep::Call {
                        args: self.parse_call_args_after_paren()?,
                        optional: true,
                    }
                } else {
                    let property = self.take_property_name()?;
                    ChainStep::Member {
                        property,
                        optional: true,
                    }
                }
            } else if self.eat_punct(".") {
                let property = self.take_property_name()?;
                ChainStep::Member {
                    property,
                    optional: false,
                }
            } else if self.eat_punct("[") {
                let index = self.parse_expression()?;
                self.expect_punct("]")?;
                ChainStep::Index {
                    index: Box::new(index),
                    optional: false,
                }
            } else if self.eat_punct("(") {
                ChainStep::Call {
                    args: self.parse_call_args_after_paren()?,
                    optional: false,
                }
            } else if self.eat_punct("++") {
                if chain.is_some() {
                    return self.error("invalid update target in optional chain");
                }
                let target = expr_to_target(normal)?;
                normal = Expr::Update {
                    target,
                    increment: true,
                    prefix: false,
                };
                continue;
            } else if self.eat_punct("--") {
                if chain.is_some() {
                    return self.error("invalid update target in optional chain");
                }
                let target = expr_to_target(normal)?;
                normal = Expr::Update {
                    target,
                    increment: false,
                    prefix: false,
                };
                continue;
            } else {
                break;
            };
            if let Some((_, steps)) = chain.as_mut() {
                steps.push(step);
            } else {
                let optional = matches!(
                    step,
                    ChainStep::Member { optional: true, .. }
                        | ChainStep::Index { optional: true, .. }
                        | ChainStep::Call { optional: true, .. }
                );
                if optional {
                    let base = std::mem::replace(&mut normal, Expr::Undefined);
                    chain = Some((base, vec![step]));
                } else {
                    normal = match step {
                        ChainStep::Member { property, .. } => Expr::Member {
                            object: Box::new(normal),
                            property,
                        },
                        ChainStep::Index { index, .. } => Expr::Index {
                            object: Box::new(normal),
                            index,
                        },
                        ChainStep::Call { args, .. } => Expr::Call {
                            callee: Box::new(normal),
                            args,
                        },
                    };
                }
            }
        }
        Ok(match chain {
            Some((base, steps)) => Expr::OptionalChain {
                base: Box::new(base),
                steps,
            },
            None => normal,
        })
    }

    fn find_matching_paren(&self) -> Option<usize> {
        let mut depth = 1usize;
        let mut idx = self.pos;
        while idx < self.tokens.len() {
            match &self.tokens[idx].tok {
                Tok::Punct(p) if p == "(" => depth += 1,
                Tok::Punct(p) if p == ")" => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(idx);
                    }
                }
                Tok::Eof => return None,
                _ => {}
            }
            idx += 1;
        }
        None
    }

    fn parse_new_expression(&mut self) -> Result<Expr, JsError> {
        let mut callee = Expr::Ident(self.take_ident()?);
        while self.eat_punct(".") {
            let property = self.take_property_name()?;
            callee = Expr::Member {
                object: Box::new(callee),
                property,
            };
        }
        let mut args = Vec::new();
        if self.eat_punct("(") {
            if !self.is_punct(")") {
                loop {
                    args.push(self.parse_assignment()?);
                    if !self.eat_punct(",") {
                        break;
                    }
                    if self.is_punct(")") {
                        break;
                    }
                }
            }
            self.expect_punct(")")?;
        }
        Ok(Expr::New {
            callee: Box::new(callee),
            args,
        })
    }

    fn parse_primary(&mut self) -> Result<Expr, JsError> {
        match self.peek().clone() {
            Tok::Number(value) => {
                self.pos += 1;
                Ok(Expr::Number(value))
            }
            Tok::Str(value) => {
                self.pos += 1;
                Ok(Expr::String(value))
            }
            Tok::Regex(pattern, flags) => {
                self.pos += 1;
                Ok(Expr::Regex(pattern, flags))
            }
            Tok::Ident(name) => {
                self.pos += 1;
                match name.as_str() {
                    "true" => Ok(Expr::Bool(true)),
                    "false" => Ok(Expr::Bool(false)),
                    "null" => Ok(Expr::Null),
                    "undefined" => Ok(Expr::Undefined),
                    "function" => self.parse_function_expr(false),
                    "new" => self.parse_new_expression(),
                    _ => {
                        if self.is_punct("=>") {
                            self.pos += 1;
                            let body = if self.is_punct("{") {
                                match self.parse_block()? {
                                    Stmt::Block(statements) => statements,
                                    _ => Vec::new(),
                                }
                            } else {
                                vec![Stmt::Return(Some(self.parse_assignment()?))]
                            };
                            Ok(Expr::FunctionExpr {
                                params: vec![name],
                                body: Rc::new(body),
                                arrow: true,
                            })
                        } else {
                            Ok(Expr::Ident(name))
                        }
                    }
                }
            }
            Tok::Punct(punct) if punct == "(" => {
                // Arrow function parameter list `(a, b) => ...`?
                let mark = self.pos;
                self.pos += 1;
                if let Some(close) = self.find_matching_paren() {
                    let after = self.tokens.get(close + 1).map(|t| &t.tok);
                    if matches!(after, Some(Tok::Punct(p)) if p == "=>") {
                        let mut params = Vec::new();
                        let mut idx = self.pos;
                        let mut valid = true;
                        if close > self.pos {
                            loop {
                                if idx >= close {
                                    valid = false;
                                    break;
                                }
                                match self.tokens.get(idx).map(|t| &t.tok) {
                                    Some(Tok::Ident(name)) => {
                                        params.push(name.clone());
                                        idx += 1;
                                    }
                                    _ => {
                                        valid = false;
                                        break;
                                    }
                                }
                                if idx == close {
                                    break;
                                }
                                match self.tokens.get(idx).map(|t| &t.tok) {
                                    Some(Tok::Punct(p)) if p == "," => idx += 1,
                                    _ => {
                                        valid = false;
                                        break;
                                    }
                                }
                            }
                        }
                        if valid {
                            self.pos = close + 2;
                            let body = if self.is_punct("{") {
                                match self.parse_block()? {
                                    Stmt::Block(statements) => statements,
                                    _ => Vec::new(),
                                }
                            } else {
                                vec![Stmt::Return(Some(self.parse_assignment()?))]
                            };
                            return Ok(Expr::FunctionExpr {
                                params,
                                body: Rc::new(body),
                                arrow: true,
                            });
                        }
                    }
                }
                self.pos = mark;
                self.pos += 1;
                let expr = self.parse_expression()?;
                self.expect_punct(")")?;
                Ok(expr)
            }
            Tok::Punct(punct) if punct == "[" => {
                self.pos += 1;
                let mut elements = Vec::new();
                if !self.eat_punct("]") {
                    loop {
                        if self.is_punct("]") {
                            break;
                        }
                        elements.push(self.parse_assignment()?);
                        if !self.eat_punct(",") {
                            break;
                        }
                    }
                    self.expect_punct("]")?;
                }
                Ok(Expr::Array(elements))
            }
            Tok::Punct(punct) if punct == "{" => {
                self.pos += 1;
                let mut entries = Vec::new();
                if !self.eat_punct("}") {
                    loop {
                        if self.is_punct("}") {
                            break;
                        }
                        let key = self.take_property_name()?;
                        self.expect_punct(":")?;
                        let value = self.parse_assignment()?;
                        entries.push((key, value));
                        if !self.eat_punct(",") {
                            break;
                        }
                    }
                    self.expect_punct("}")?;
                }
                Ok(Expr::Object(entries))
            }
            other => self.error(format!("unexpected token {other:?}")),
        }
    }
}

fn expr_to_target(expr: Expr) -> Result<AssignTarget, JsError> {
    match expr {
        Expr::Ident(name) => Ok(AssignTarget::Ident(name)),
        Expr::Member { object, property } => Ok(AssignTarget::Member { object, property }),
        Expr::Index { object, index } => Ok(AssignTarget::Index { object, index }),
        _ => Err(JsError::new("invalid assignment target")),
    }
}

// ---------------------------------------------------------------------------
// Interpreter
// ---------------------------------------------------------------------------

type Program = Rc<Vec<Stmt>>;
type Scope = Rc<RefCell<FastMap<String, QmlValue>>>;

#[derive(Debug)]
struct Closure {
    params: Vec<String>,
    body: Rc<Vec<Stmt>>,
    env: Vec<Scope>,
}

struct DeferredCall {
    callback: QmlValue,
    args: Vec<QmlValue>,
    scope: Option<ObjectId>,
}

/// Built-in MiniJs evaluator.
#[derive(Clone, Default)]
pub struct MiniJs {
    cache: Rc<RefCell<FastMap<String, Program>>>,
    pointer_cache: Rc<RefCell<FastMap<(usize, usize), (String, Program)>>>,
    regex_cache: Rc<RefCell<FastMap<(String, String), Option<Rc<RustRegex>>>>>,
    closures: Rc<RefCell<FastMap<u64, Rc<Closure>>>>,
    next_closure_id: Rc<Cell<u64>>,
    deferred: Rc<RefCell<VecDeque<DeferredCall>>>,
}

impl MiniJs {
    pub fn new() -> Self {
        Self::default()
    }

    fn program(&mut self, source: &str) -> Result<Program, JsError> {
        cached_program(&self.cache, &self.pointer_cache, source)
    }
}

type PointerCache = Rc<RefCell<FastMap<(usize, usize), (String, Program)>>>;

fn cached_program(
    cache: &Rc<RefCell<FastMap<String, Program>>>,
    pointer_cache: &PointerCache,
    source: &str,
) -> Result<Program, JsError> {
    let pointer_key = (source.as_ptr() as usize, source.len());
    if let Some((stored, program)) = pointer_cache.borrow().get(&pointer_key) {
        if stored.as_str() == source {
            return Ok(Rc::clone(program));
        }
    }
    if let Some(program) = cache.borrow().get(source) {
        let program = Rc::clone(program);
        pointer_cache
            .borrow_mut()
            .insert(pointer_key, (source.to_string(), Rc::clone(&program)));
        return Ok(program);
    }
    let tokens = lex(source)?;
    let mut parser = Parser::new(tokens);
    let statements = parser.parse_program()?;
    let program = Rc::new(statements);
    cache
        .borrow_mut()
        .insert(source.to_string(), Rc::clone(&program));
    pointer_cache
        .borrow_mut()
        .insert(pointer_key, (source.to_string(), Rc::clone(&program)));
    Ok(program)
}

impl JsEngine for MiniJs {
    fn fork(&self) -> Option<Box<dyn JsEngine>> {
        Some(Box::new(self.clone()))
    }

    fn eval(&mut self, source: &str, host: &mut dyn JsHost) -> Result<QmlValue, JsError> {
        let program = self.program(source)?;
        let mut interp = self.interp(host, vec![Rc::new(RefCell::new(FastMap::default()))]);
        let flow = interp.exec_stmts(&program)?;
        flow.into_value()
    }

    fn exec(
        &mut self,
        source: &str,
        host: &mut dyn JsHost,
        params: &[String],
        args: &[QmlValue],
    ) -> Result<JsFlow, JsError> {
        let program = self.program(source)?;
        let mut initial = FastMap::default();
        for (index, param) in params.iter().enumerate() {
            initial.insert(
                param.clone(),
                args.get(index).cloned().unwrap_or(QmlValue::Undefined),
            );
        }
        let mut interp = self.interp(host, vec![Rc::new(RefCell::new(initial))]);
        interp.exec_stmts(&program)
    }

    fn drain_deferred(&mut self, host: &mut dyn JsHost) -> Result<(), JsError> {
        let mut interp = self.interp(host, vec![Rc::new(RefCell::new(FastMap::default()))]);
        let mut drained = 0usize;
        loop {
            let next = self.deferred.borrow_mut().pop_front();
            let Some(call) = next else { break };
            drained += 1;
            if drained > MAX_LOOP_ITERATIONS {
                return Err(JsError::new("deferred callback limit exceeded"));
            }
            let pushed = call.scope.is_some();
            if let Some(scope) = call.scope {
                interp.host.push_scope(scope);
            }
            let result = interp.invoke_value(call.callback, call.args);
            if pushed {
                interp.host.pop_scope();
            }
            result?;
        }
        Ok(())
    }

    fn invoke_callable(
        &mut self,
        host: &mut dyn JsHost,
        callback: QmlValue,
        args: Vec<QmlValue>,
    ) -> Result<QmlValue, JsError> {
        let mut interp = self.interp(host, vec![Rc::new(RefCell::new(FastMap::default()))]);
        interp.invoke_value(callback, args)
    }
}

impl MiniJs {
    fn interp<'a>(&self, host: &'a mut dyn JsHost, scopes: Vec<Scope>) -> Interp<'a> {
        Interp {
            host,
            cache: Rc::clone(&self.cache),
            pointer_cache: Rc::clone(&self.pointer_cache),
            regex_cache: Rc::clone(&self.regex_cache),
            closures: Rc::clone(&self.closures),
            next_closure_id: Rc::clone(&self.next_closure_id),
            deferred: Rc::clone(&self.deferred),
            host_cache: FastMap::default(),
            scopes,
            depth: 0,
        }
    }
}

struct Interp<'a> {
    host: &'a mut dyn JsHost,
    cache: Rc<RefCell<FastMap<String, Program>>>,
    pointer_cache: Rc<RefCell<FastMap<(usize, usize), (String, Program)>>>,
    regex_cache: Rc<RefCell<FastMap<(String, String), Option<Rc<RustRegex>>>>>,
    closures: Rc<RefCell<FastMap<u64, Rc<Closure>>>>,
    next_closure_id: Rc<Cell<u64>>,
    deferred: Rc<RefCell<VecDeque<DeferredCall>>>,
    host_cache: FastMap<String, QmlValue>,
    scopes: Vec<Scope>,
    depth: usize,
}

const MAX_LOOP_ITERATIONS: usize = 100_000;
const MAX_CALL_DEPTH: usize = 64;

impl<'a> Interp<'a> {
    fn exec_stmts(&mut self, statements: &[Stmt]) -> Result<JsFlow, JsError> {
        let mut last = QmlValue::Undefined;
        for stmt in statements {
            match self.exec_stmt(stmt)? {
                JsFlow::Normal(value) => last = value,
                other => return Ok(other),
            }
        }
        Ok(JsFlow::Normal(last))
    }

    fn exec_stmt(&mut self, stmt: &Stmt) -> Result<JsFlow, JsError> {
        match stmt {
            Stmt::Empty => Ok(JsFlow::Normal(QmlValue::Undefined)),
            Stmt::Block(statements) => {
                self.scopes.push(Rc::new(RefCell::new(FastMap::default())));
                let result = self.exec_stmts(statements);
                self.scopes.pop();
                result
            }
            Stmt::VarDecl(decls) => {
                for (name, init) in decls {
                    let value = match init {
                        Some(expr) => self.eval_expr(expr)?,
                        None => QmlValue::Undefined,
                    };
                    if let Some(scope) = self.scopes.last() {
                        scope.borrow_mut().insert(name.clone(), value);
                    }
                }
                Ok(JsFlow::Normal(QmlValue::Undefined))
            }
            Stmt::Expr(expr) => Ok(JsFlow::Normal(self.eval_expr(expr)?)),
            Stmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                if self.eval_expr(cond)?.is_truthy() {
                    self.exec_stmt(then_branch)
                } else if let Some(else_branch) = else_branch {
                    self.exec_stmt(else_branch)
                } else {
                    Ok(JsFlow::Normal(QmlValue::Undefined))
                }
            }
            Stmt::While { cond, body } => {
                let mut count = 0usize;
                loop {
                    if !self.eval_expr(cond)?.is_truthy() {
                        break;
                    }
                    count += 1;
                    if count > MAX_LOOP_ITERATIONS {
                        return Err(JsError::new("loop iteration limit exceeded"));
                    }
                    match self.exec_stmt(body)? {
                        JsFlow::Normal(_) => {}
                        JsFlow::Continue => continue,
                        JsFlow::Break => break,
                        JsFlow::Return(value) => return Ok(JsFlow::Return(value)),
                    }
                }
                Ok(JsFlow::Normal(QmlValue::Undefined))
            }
            Stmt::For {
                init,
                cond,
                update,
                body,
            } => {
                self.scopes.push(Rc::new(RefCell::new(FastMap::default())));
                let result = (|| -> Result<JsFlow, JsError> {
                    if let Some(init) = init {
                        match self.exec_stmt(init)? {
                            JsFlow::Normal(_) => {}
                            other => return Ok(other),
                        }
                    }
                    let mut count = 0usize;
                    loop {
                        if let Some(cond) = cond {
                            if !self.eval_expr(cond)?.is_truthy() {
                                break;
                            }
                        }
                        count += 1;
                        if count > MAX_LOOP_ITERATIONS {
                            return Err(JsError::new("loop iteration limit exceeded"));
                        }
                        match self.exec_stmt(body)? {
                            JsFlow::Normal(_) => {}
                            JsFlow::Continue => {}
                            JsFlow::Break => break,
                            JsFlow::Return(value) => return Ok(JsFlow::Return(value)),
                        }
                        if let Some(update) = update {
                            self.eval_expr(update)?;
                        }
                    }
                    Ok(JsFlow::Normal(QmlValue::Undefined))
                })();
                self.scopes.pop();
                result
            }
            Stmt::Return(expr) => {
                let value = match expr {
                    Some(expr) => self.eval_expr(expr)?,
                    None => QmlValue::Undefined,
                };
                Ok(JsFlow::Return(value))
            }
            Stmt::Break => Ok(JsFlow::Break),
            Stmt::Continue => Ok(JsFlow::Continue),
            Stmt::Switch { discriminant, cases } => {
                let value = self.eval_expr(discriminant)?;
                let mut start = None;
                let mut default_index = None;
                for (index, (label, _)) in cases.iter().enumerate() {
                    match label {
                        Some(label) => {
                            if self.eval_expr(label)?.strict_eq(&value) {
                                start = Some(index);
                                break;
                            }
                        }
                        None => default_index = Some(index),
                    }
                }
                let Some(mut index) = start.or(default_index) else {
                    return Ok(JsFlow::Normal(QmlValue::Undefined));
                };
                while index < cases.len() {
                    for stmt in &cases[index].1 {
                        match self.exec_stmt(stmt)? {
                            JsFlow::Normal(_) => {}
                            JsFlow::Break => return Ok(JsFlow::Normal(QmlValue::Undefined)),
                            JsFlow::Continue => return Ok(JsFlow::Continue),
                            JsFlow::Return(value) => return Ok(JsFlow::Return(value)),
                        }
                    }
                    index += 1;
                }
                Ok(JsFlow::Normal(QmlValue::Undefined))
            }
            Stmt::FunctionDecl { name, params, body } => {
                let id = self.make_closure(params.clone(), Rc::new(body.clone()));
                let value = QmlValue::Function(FunctionRef::Local(id));
                if let Some(scope) = self.scopes.last() {
                    scope.borrow_mut().insert(name.clone(), value);
                }
                Ok(JsFlow::Normal(QmlValue::Undefined))
            }
            Stmt::Try {
                body,
                param,
                handler,
                finalizer,
            } => {
                let mut result = self.exec_stmt(body);
                if let Err(error) = &result {
                    if let Some(handler) = handler {
                        self.scopes.push(Rc::new(RefCell::new(FastMap::default())));
                        if let Some(param) = param {
                            if let Some(scope) = self.scopes.last() {
                                scope.borrow_mut().insert(
                                    param.clone(),
                                    QmlValue::String(error.message.clone()),
                                );
                            }
                        }
                        result = self.exec_stmt(handler);
                        self.scopes.pop();
                    }
                }
                if let Some(finalizer) = finalizer {
                    let final_result = self.exec_stmt(finalizer)?;
                    if !matches!(final_result, JsFlow::Normal(_)) {
                        return Ok(final_result);
                    }
                }
                result
            }
            Stmt::ForIn {
                var_name,
                object,
                body,
                of,
            } => {
                let value = self.eval_expr(object)?;
                let mut items: Vec<QmlValue> = Vec::new();
                if *of {
                    match value {
                        QmlValue::Array(values) => items = values,
                        QmlValue::String(text) => {
                            items = text
                                .chars()
                                .map(|ch| QmlValue::String(ch.to_string()))
                                .collect()
                        }
                        QmlValue::Map(map) => {
                            for (_, entry) in map {
                                items.push(entry);
                            }
                        }
                        _ => {}
                    }
                } else {
                    match value {
                        QmlValue::Array(values) => {
                            for index in 0..values.len() {
                                items.push(QmlValue::String(index.to_string()));
                            }
                        }
                        QmlValue::Map(map) => {
                            for key in map.keys() {
                                items.push(QmlValue::String(key.clone()));
                            }
                        }
                        _ => {}
                    }
                }
                self.scopes.push(Rc::new(RefCell::new(FastMap::default())));
                let result = (|| -> Result<JsFlow, JsError> {
                    for item in items {
                        if let Some(scope) = self.scopes.last() {
                            scope.borrow_mut().insert(var_name.clone(), item);
                        }
                        match self.exec_stmt(body)? {
                            JsFlow::Normal(_) => {}
                            JsFlow::Continue => continue,
                            JsFlow::Break => break,
                            JsFlow::Return(value) => return Ok(JsFlow::Return(value)),
                        }
                    }
                    Ok(JsFlow::Normal(QmlValue::Undefined))
                })();
                self.scopes.pop();
                result
            }
        }
    }

    fn lookup_local(&self, name: &str) -> Option<QmlValue> {
        for scope in self.scopes.iter().rev() {
            if let Some(value) = scope.borrow().get(name) {
                return Some(value.clone());
            }
        }
        None
    }

    fn local_scope(&self, name: &str) -> Option<Scope> {
        for scope in self.scopes.iter().rev() {
            if scope.borrow().contains_key(name) {
                return Some(Rc::clone(scope));
            }
        }
        None
    }

    fn make_closure(&mut self, params: Vec<String>, body: Rc<Vec<Stmt>>) -> u64 {
        let id = self.next_closure_id.get();
        self.next_closure_id.set(id + 1);
        let closure = Rc::new(Closure {
            params,
            body,
            env: self.scopes.clone(),
        });
        self.closures.borrow_mut().insert(id, closure);
        id
    }

    fn call_closure(&mut self, id: u64, args: Vec<QmlValue>) -> Result<QmlValue, JsError> {
        let closure = match self.closures.borrow().get(&id) {
            Some(closure) => Rc::clone(closure),
            None => return Err(JsError::new("unknown closure")),
        };
        if self.depth >= MAX_CALL_DEPTH {
            return Err(JsError::new("maximum call depth exceeded"));
        }
        self.depth += 1;
        let saved_scopes = std::mem::replace(&mut self.scopes, closure.env.clone());
        let mut params_scope = FastMap::default();
        for (index, param) in closure.params.iter().enumerate() {
            params_scope.insert(
                param.clone(),
                args.get(index).cloned().unwrap_or(QmlValue::Undefined),
            );
        }
        self.scopes.push(Rc::new(RefCell::new(params_scope)));
        let result = self.exec_stmts(&closure.body);
        self.scopes = saved_scopes;
        self.depth -= 1;
        let flow = result?;
        match flow {
            JsFlow::Return(value) | JsFlow::Normal(value) => Ok(value),
            JsFlow::Break => Err(JsError::new("'break' outside a loop")),
            JsFlow::Continue => Err(JsError::new("'continue' outside a loop")),
        }
    }

    fn lookup_host_identifier(&mut self, name: &str) -> Option<QmlValue> {
        if let Some(value) = self.host_cache.get(name) {
            return Some(value.clone());
        }
        let value = self.host.lookup_identifier(name)?;
        // Only cache stable identity values (QML objects/functions); property
        // values may change during script execution.
        if matches!(value, QmlValue::Object(_) | QmlValue::Function(_)) {
            self.host_cache.insert(name.to_string(), value.clone());
        }
        Some(value)
    }

    fn set_local(&mut self, name: &str, value: QmlValue) -> bool {
        for scope in self.scopes.iter().rev() {
            if let Some(slot) = scope.borrow_mut().get_mut(name) {
                *slot = value;
                return true;
            }
        }
        false
    }

    fn eval_expr(&mut self, expr: &Expr) -> Result<QmlValue, JsError> {
        match expr {
            Expr::Number(value) => Ok(QmlValue::Number(*value)),
            Expr::String(value) => Ok(QmlValue::String(value.clone())),
            Expr::Bool(value) => Ok(QmlValue::Bool(*value)),
            Expr::Null => Ok(QmlValue::Null),
            Expr::Undefined => Ok(QmlValue::Undefined),
            Expr::Ident(name) => {
                if let Some(value) = self.lookup_local(name) {
                    return Ok(value);
                }
                if name == "NaN" {
                    return Ok(QmlValue::Number(f64::NAN));
                }
                if name == "Infinity" {
                    return Ok(QmlValue::Number(f64::INFINITY));
                }
                if name == "undefined" {
                    return Ok(QmlValue::Undefined);
                }
                if matches!(
                    name.as_str(),
                    "Math"
                        | "console"
                        | "Date"
                        | "JSON"
                        | "Object"
                        | "Array"
                        | "Number"
                        | "String"
                        | "Boolean"
                ) {
                    return Ok(QmlValue::Undefined);
                }
                if let Some(value) = self.lookup_host_identifier(name) {
                    return Ok(value);
                }
                Err(JsError::new(format!("unknown identifier '{name}'")))
            }
            Expr::Array(elements) => {
                let mut values = Vec::with_capacity(elements.len());
                for element in elements {
                    values.push(self.eval_expr(element)?);
                }
                Ok(QmlValue::Array(values))
            }
            Expr::Object(entries) => {
                let mut map = BTreeMap::new();
                for (key, value_expr) in entries {
                    let value = self.eval_expr(value_expr)?;
                    map.insert(key.clone(), value);
                }
                Ok(QmlValue::Map(map))
            }
            Expr::Unary { op, expr } => match op {
                UnOp::Not => Ok(QmlValue::Bool(!self.eval_expr(expr)?.is_truthy())),
                UnOp::Neg => Ok(QmlValue::Number(-self.eval_expr(expr)?.to_number_js())),
                UnOp::Pos => Ok(QmlValue::Number(self.eval_expr(expr)?.to_number_js())),
                UnOp::BitNot => {
                    let value = self.eval_expr(expr)?.to_number_js() as i64;
                    Ok(QmlValue::Number((!value) as f64))
                }
                UnOp::Delete => Ok(QmlValue::Bool(self.eval_delete(expr)?)),
                UnOp::Typeof => {
                    if matches!(expr.as_ref(), Expr::Ident(_)) {
                        match self.eval_expr(expr) {
                            Ok(value) => {
                                if matches!(value, QmlValue::Undefined) {
                                    Ok(QmlValue::String("undefined".to_string()))
                                } else {
                                    Ok(QmlValue::String(value.type_of().to_string()))
                                }
                            }
                            Err(_) => Ok(QmlValue::String("undefined".to_string())),
                        }
                    } else {
                        let value = self.eval_expr(expr)?;
                        Ok(QmlValue::String(value.type_of().to_string()))
                    }
                }
            },
            Expr::Binary { op, left, right } => {
                let left = self.eval_expr(left)?;
                let right = self.eval_expr(right)?;
                Ok(eval_binary(*op, &left, &right))
            }
            Expr::Logical { op, left, right } => {
                let left = self.eval_expr(left)?;
                match op {
                    LogicalOp::And => {
                        if left.is_truthy() {
                            self.eval_expr(right)
                        } else {
                            Ok(left)
                        }
                    }
                    LogicalOp::Or => {
                        if left.is_truthy() {
                            Ok(left)
                        } else {
                            self.eval_expr(right)
                        }
                    }
                    LogicalOp::Nullish => {
                        if left.is_nullish() {
                            self.eval_expr(right)
                        } else {
                            Ok(left)
                        }
                    }
                }
            }
            Expr::Conditional {
                cond,
                then_expr,
                else_expr,
            } => {
                if self.eval_expr(cond)?.is_truthy() {
                    self.eval_expr(then_expr)
                } else {
                    self.eval_expr(else_expr)
                }
            }
            Expr::Assign { target, op, value } => self.eval_assign(target, *op, value),
            Expr::Update {
                target,
                increment,
                prefix,
            } => {
                let old = self.read_target(target)?;
                let number = old.to_number_js();
                let next = if *increment { number + 1.0 } else { number - 1.0 };
                let new_value = QmlValue::Number(next);
                self.write_target(target, new_value.clone())?;
                if *prefix {
                    Ok(new_value)
                } else {
                    Ok(QmlValue::Number(number))
                }
            }
            Expr::Member { object, property } => {
                if let Expr::Ident(name) = object.as_ref() {
                    if matches!(name.as_str(), "Object" | "Array" | "String" | "Number" | "Boolean")
                        && property == "prototype"
                    {
                        let mut map = BTreeMap::new();
                        map.insert("__proto".into(), QmlValue::String(name.clone()));
                        return Ok(QmlValue::Map(map));
                    }
                    if name == "Math" {
                        return Ok(match property.as_str() {
                            "PI" => QmlValue::Number(std::f64::consts::PI),
                            "E" => QmlValue::Number(std::f64::consts::E),
                            "LN2" => QmlValue::Number(std::f64::consts::LN_2),
                            "LN10" => QmlValue::Number(std::f64::consts::LN_10),
                            "SQRT2" => QmlValue::Number(std::f64::consts::SQRT_2),
                            _ => QmlValue::Undefined,
                        });
                    }
                    if name == "console" {
                        return Ok(QmlValue::Undefined);
                    }
                }
                let object_value = self.eval_expr(object)?;
                self.read_member(&object_value, property)
            }
            Expr::Index { object, index } => {
                let object_value = self.eval_expr(object)?;
                let index_value = self.eval_expr(index)?;
                self.read_index(&object_value, &index_value)
            }
            Expr::Call { callee, args } => self.eval_call(callee, args),
            Expr::Regex(pattern, flags) => Ok(regex_to_qml(pattern, flags)),
            Expr::FunctionExpr { params, body, .. } => {
                let id = self.make_closure(params.clone(), Rc::clone(body));
                Ok(QmlValue::Function(FunctionRef::Local(id)))
            }
            Expr::OptionalChain { base, steps } => self.eval_optional_chain(base, steps),
            Expr::New { callee, args } => {
                let values = self.eval_args(args)?;
                let name = match callee.as_ref() {
                    Expr::Ident(name) => name.as_str(),
                    _ => "",
                };
                match name {
                    "Date" => Ok(make_date(&values, self.host.now_ms())),
                    "Array" => {
                        if values.len() == 1 {
                            if let Some(len) = values[0].as_f64() {
                                let len = len.max(0.0) as usize;
                                return Ok(QmlValue::Array(vec![QmlValue::Undefined; len.min(100_000)]));
                            }
                        }
                        Ok(QmlValue::Array(values))
                    }
                    "RegExp" => {
                        let pattern = values.first().map(QmlValue::to_js_string).unwrap_or_default();
                        let flags = values.get(1).map(QmlValue::to_js_string).unwrap_or_default();
                        Ok(regex_to_qml(&pattern, &flags))
                    }
                    _ => Ok(QmlValue::Undefined),
                }
            }
        }
    }

    fn read_member(&mut self, object: &QmlValue, property: &str) -> Result<QmlValue, JsError> {
        match object {
            QmlValue::Object(id) => Ok(self
                .host
                .read_property(*id, property)
                .unwrap_or(QmlValue::Undefined)),
            QmlValue::Array(values) => {
                if property == "length" {
                    return Ok(QmlValue::Number(values.len() as f64));
                }
                if let Some(index) = parse_index(property) {
                    return Ok(values.get(index).cloned().unwrap_or(QmlValue::Undefined));
                }
                Ok(QmlValue::Undefined)
            }
            QmlValue::String(value) => {
                if property == "length" {
                    return Ok(QmlValue::Number(value.chars().count() as f64));
                }
                if let Some(index) = parse_index(property) {
                    return Ok(value
                        .chars()
                        .nth(index)
                        .map(|ch| QmlValue::String(ch.to_string()))
                        .unwrap_or(QmlValue::Undefined));
                }
                if matches!(property, "r" | "g" | "b" | "a") {
                    if let Some((r, g, b, a)) = parse_qml_color(value) {
                        let channel = match property {
                            "r" => r,
                            "g" => g,
                            "b" => b,
                            _ => a,
                        };
                        return Ok(QmlValue::Number(channel));
                    }
                }
                Ok(QmlValue::Undefined)
            }
            QmlValue::Map(map) => {
                if let Some(QmlValue::String(proto)) = map.get("__proto") {
                    return Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                        "{proto}.{property}"
                    ))));
                }
                Ok(map.get(property).cloned().unwrap_or(QmlValue::Undefined))
            }
            QmlValue::Null => Err(JsError::new(format!(
                "cannot read property '{property}' of null"
            ))),
            QmlValue::Undefined => Err(JsError::new(format!(
                "cannot read property '{property}' of undefined"
            ))),
            _ => Ok(QmlValue::Undefined),
        }
    }

    fn read_index(&mut self, object: &QmlValue, index: &QmlValue) -> Result<QmlValue, JsError> {
        match object {
            QmlValue::Object(id) => {
                let key = index.to_js_string();
                Ok(self.host.read_property(*id, &key).unwrap_or(QmlValue::Undefined))
            }
            QmlValue::Array(values) => {
                let Some(idx) = index_to_usize(index) else {
                    return Ok(QmlValue::Undefined);
                };
                Ok(values.get(idx).cloned().unwrap_or(QmlValue::Undefined))
            }
            QmlValue::String(value) => {
                let key = index.to_js_string();
                if key == "length" {
                    return Ok(QmlValue::Number(value.chars().count() as f64));
                }
                let Some(idx) = index_to_usize(index) else {
                    return Ok(QmlValue::Undefined);
                };
                Ok(value
                    .chars()
                    .nth(idx)
                    .map(|ch| QmlValue::String(ch.to_string()))
                    .unwrap_or(QmlValue::Undefined))
            }
            QmlValue::Map(map) => {
                let key = index.to_js_string();
                Ok(map.get(&key).cloned().unwrap_or(QmlValue::Undefined))
            }
            QmlValue::Null => Err(JsError::new("cannot index null")),
            QmlValue::Undefined => Err(JsError::new("cannot index undefined")),
            _ => Ok(QmlValue::Undefined),
        }
    }

    fn read_target(&mut self, target: &AssignTarget) -> Result<QmlValue, JsError> {
        match target {
            AssignTarget::Ident(name) => {
                if let Some(value) = self.lookup_local(name) {
                    return Ok(value);
                }
                if let Some(value) = self.lookup_host_identifier(name) {
                    return Ok(value);
                }
                Err(JsError::new(format!("unknown identifier '{name}'")))
            }
            AssignTarget::Member { object, property } => {
                let object_value = self.eval_expr(object)?;
                self.read_member(&object_value, property)
            }
            AssignTarget::Index { object, index } => {
                let object_value = self.eval_expr(object)?;
                let index_value = self.eval_expr(index)?;
                self.read_index(&object_value, &index_value)
            }
        }
    }

    fn write_target(&mut self, target: &AssignTarget, value: QmlValue) -> Result<(), JsError> {
        match target {
            AssignTarget::Ident(name) => {
                if self.set_local(name, value.clone()) {
                    return Ok(());
                }
                self.host.write_identifier(name, value)
            }
            AssignTarget::Member { object, property } => {
                if let Expr::Ident(name) = object.as_ref() {
                    if let Some(scope) = self.local_scope(name) {
                        let mut borrowed = scope.borrow_mut();
                        if let Some(slot) = borrowed.get_mut(name) {
                            match slot {
                                QmlValue::Map(map) => {
                                    map.insert(property.clone(), value);
                                    return Ok(());
                                }
                                QmlValue::Array(values) => {
                                    if property == "length" {
                                        let len = value.to_number_js().max(0.0) as usize;
                                        values.resize(len, QmlValue::Undefined);
                                        return Ok(());
                                    }
                                    if let Some(index) = parse_index(property) {
                                        if values.len() <= index {
                                            values.resize(index + 1, QmlValue::Undefined);
                                        }
                                        values[index] = value;
                                        return Ok(());
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                let object_value = self.eval_expr(object)?;
                match object_value {
                    QmlValue::Object(id) => self
                        .host
                        .write_property(id, property, value)
                        .map_err(|err| err),
                    QmlValue::Map(_) => {
                        if let Expr::Ident(identifier) = object.as_ref() {
                            if self
                                .host
                                .update_map_property(identifier, property, value.clone())?
                            {
                                return Ok(());
                            }
                        }
                        // Map values are copied across the QML boundary; keep
                        // going without failing the whole expression when a
                        // temporary object is mutated.
                        Ok(())
                    }
                    QmlValue::Array(_) => Err(JsError::new(format!(
                        "cannot assign property '{property}' on a temporary array"
                    ))),
                    QmlValue::Null => Err(JsError::new("cannot set property of null")),
                    QmlValue::Undefined => Err(JsError::new("cannot set property of undefined")),
                    other => Err(JsError::new(format!(
                        "cannot set property '{property}' on {}",
                        other.type_of()
                    ))),
                }
            }
            AssignTarget::Index { object, index } => {
                let index_value = self.eval_expr(index)?;
                if let Expr::Ident(name) = object.as_ref() {
                    if let Some(scope) = self.local_scope(name) {
                        let mut borrowed = scope.borrow_mut();
                        if let Some(slot) = borrowed.get_mut(name) {
                            match slot {
                                QmlValue::Array(values) => {
                                    if let Some(i) = index_to_usize(&index_value) {
                                        if values.len() <= i {
                                            values.resize(i + 1, QmlValue::Undefined);
                                        }
                                        values[i] = value;
                                        return Ok(());
                                    }
                                }
                                QmlValue::Map(map) => {
                                    map.insert(index_value.to_js_string(), value);
                                    return Ok(());
                                }
                                _ => {}
                            }
                        }
                    }
                }
                let key = index_value.to_js_string();
                if let Expr::Ident(identifier) = object.as_ref() {
                    if self
                        .host
                        .update_map_property(identifier, &key, value.clone())?
                    {
                        return Ok(());
                    }
                }
                let object_value = self.eval_expr(object)?;
                match object_value {
                    QmlValue::Object(id) => self.host.write_property(id, &key, value),
                    QmlValue::Map(_) | QmlValue::Array(_) => Ok(()),
                    _ => Err(JsError::new("invalid indexed assignment target")),
                }
            }
        }
    }

    fn eval_assign(
        &mut self,
        target: &AssignTarget,
        op: AssignOp,
        value_expr: &Expr,
    ) -> Result<QmlValue, JsError> {
        if op == AssignOp::Assign {
            let value = self.eval_expr(value_expr)?;
            self.write_target(target, value.clone())?;
            return Ok(value);
        }
        let current = self.read_target(target)?;
        match op {
            AssignOp::Assign => unreachable!(),
            AssignOp::Or => {
                if current.is_truthy() {
                    return Ok(current);
                }
                let value = self.eval_expr(value_expr)?;
                self.write_target(target, value.clone())?;
                return Ok(value);
            }
            AssignOp::And => {
                if !current.is_truthy() {
                    return Ok(current);
                }
                let value = self.eval_expr(value_expr)?;
                self.write_target(target, value.clone())?;
                return Ok(value);
            }
            AssignOp::Nullish => {
                if !current.is_nullish() {
                    return Ok(current);
                }
                let value = self.eval_expr(value_expr)?;
                self.write_target(target, value.clone())?;
                return Ok(value);
            }
            _ => {}
        }
        let right = self.eval_expr(value_expr)?;
        let next = match op {
            AssignOp::Add => current.add(&right),
            AssignOp::Sub => QmlValue::Number(current.to_number_js() - right.to_number_js()),
            AssignOp::Mul => QmlValue::Number(current.to_number_js() * right.to_number_js()),
            AssignOp::Div => QmlValue::Number(current.to_number_js() / right.to_number_js()),
            AssignOp::Mod => QmlValue::Number(current.to_number_js() % right.to_number_js()),
            AssignOp::BitXor => QmlValue::Number(
                ((current.to_number_js() as i64) ^ (right.to_number_js() as i64)) as f64,
            ),
            AssignOp::BitAnd => QmlValue::Number(
                ((current.to_number_js() as i64) & (right.to_number_js() as i64)) as f64,
            ),
            AssignOp::BitOr => QmlValue::Number(
                ((current.to_number_js() as i64) | (right.to_number_js() as i64)) as f64,
            ),
            _ => unreachable!(),
        };
        self.write_target(target, next.clone())?;
        Ok(next)
    }

    fn eval_call(&mut self, callee: &Expr, args_expr: &[Expr]) -> Result<QmlValue, JsError> {
        // Special-cased global namespaces and constructors.
        if let Expr::Member { object, property } = callee {
            if let Expr::Ident(namespace) = object.as_ref() {
                match namespace.as_str() {
                    "Math" => {
                        let args = self.eval_args(args_expr)?;
                        return eval_math(property, &args);
                    }
                    "console" => {
                        let args = self.eval_args(args_expr)?;
                        let message = args
                            .iter()
                            .map(QmlValue::to_js_string)
                            .collect::<Vec<_>>()
                            .join(" ");
                        self.host.log(&message);
                        return Ok(QmlValue::Undefined);
                    }
                    "Date" if property == "now" => {
                        return Ok(QmlValue::Number(self.host.now_ms()));
                    }
                    "Date" if property == "UTC" => {
                        let args = self.eval_args(args_expr)?;
                        return Ok(QmlValue::Number(date_utc_from_args(&args)));
                    }
                    "Date" if property == "parse" => {
                        let args = self.eval_args(args_expr)?;
                        let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                        return Ok(QmlValue::Number(parse_iso_date_ms(&text).unwrap_or(f64::NAN)));
                    }
                    "Qt" if property == "callLater" && self.lookup_local("Qt").is_none() => {
                        let args = self.eval_args(args_expr)?;
                        if let Some(callback) = args.first().cloned() {
                            let scope = self.host.current_scope_object();
                            self.deferred.borrow_mut().push_back(DeferredCall {
                                callback,
                                args: args[1..].to_vec(),
                                scope,
                            });
                        }
                        return Ok(QmlValue::Undefined);
                    }
                    "Array" if property == "isArray" => {
                        let args = self.eval_args(args_expr)?;
                        return Ok(QmlValue::Bool(matches!(
                            args.first(),
                            Some(QmlValue::Array(_))
                        )));
                    }
                    "Number" if property == "isFinite" => {
                        let args = self.eval_args(args_expr)?;
                        return Ok(QmlValue::Bool(
                            args.first()
                                .and_then(QmlValue::as_f64)
                                .is_some_and(f64::is_finite),
                        ));
                    }
                    "Number" if property == "isInteger" => {
                        let args = self.eval_args(args_expr)?;
                        return Ok(QmlValue::Bool(
                            args.first()
                                .and_then(QmlValue::as_f64)
                                .is_some_and(f64::is_finite),
                        ));
                    }
                    "Object" => {
                        let args = self.eval_args(args_expr)?;
                        return call_object_static(property, &args);
                    }
                    "Array" => {
                        let args = self.eval_args(args_expr)?;
                        if let Some(result) = call_array_static(property, &args) {
                            return Ok(result);
                        }
                    }
                    "String" => {
                        let args = self.eval_args(args_expr)?;
                        match property.as_str() {
                            "fromCharCode" => {
                                let text: String = args
                                    .iter()
                                    .filter_map(|arg| arg.as_f64())
                                    .filter_map(|code| char::from_u32(code as u32))
                                    .collect();
                                return Ok(QmlValue::String(text));
                            }
                            "fromCodePoint" => {
                                let text: String = args
                                    .iter()
                                    .filter_map(|arg| arg.as_f64())
                                    .filter_map(|code| char::from_u32(code as u32))
                                    .collect();
                                return Ok(QmlValue::String(text));
                            }
                            _ => {}
                        }
                    }
                    "JSON" => {
                        let args = self.eval_args(args_expr)?;
                        return match property.as_str() {
                            "stringify" => Ok(QmlValue::String(
                                args.first()
                                    .map(json_stringify)
                                    .unwrap_or_else(|| "undefined".to_string()),
                            )),
                            "parse" => {
                                let text = args
                                    .first()
                                    .map(QmlValue::to_js_string)
                                    .unwrap_or_default();
                                Ok(json_parse(&text)?)
                            }
                            _ => Err(JsError::new(format!(
                                "JSON.{property} is not supported by MiniJs"
                            ))),
                        };
                    }
                    _ => {}
                }
            }
        }

        if let Expr::FunctionExpr { params, body, .. } = callee {
            let args = self.eval_args(args_expr)?;
            let id = self.make_closure(params.clone(), Rc::clone(body));
            return self.call_closure(id, args);
        }

        if let Expr::Ident(name) = callee {
            if let Some(value) = self.lookup_local(name) {
                let args = self.eval_args(args_expr)?;
                return self.invoke_value(value, args);
            }
            if let Some(result) = builtin_function(name, self, args_expr)? {
                return Ok(result);
            }
            let args = self.eval_args(args_expr)?;
            if let Some(result) = self.host.call_global_function(name, &args) {
                return result;
            }
            if self.host.call_signal(name, &args) {
                return Ok(QmlValue::Undefined);
            }
            if let Some(result) = self.host.call_scope_method(name, &args) {
                return result;
            }
            if let Some(info) = self.host.lookup_function(name) {
                return self.call_qml_function(&info, args);
            }
            if let Some(value) = self.lookup_host_identifier(name) {
                if matches!(value, QmlValue::Function(_)) {
                    return self.invoke_value(value, args);
                }
            }
            return Err(JsError::new(format!("unknown function '{name}'")));
        }

        if let Expr::Member { object, property } = callee {
            // Don't read the member as a property: it is a method invocation.
            if let Expr::Ident(name) = object.as_ref() {
                if matches!(name.as_str(), "Math" | "console" | "Date" | "JSON" | "Array" | "Number")
                    && self.lookup_local(name).is_none()
                {
                    // Already handled above for known namespaces; fall through
                    // for unknown namespace methods.
                }
            }
            if property == "call" {
                if let Some(result) = self.try_prototype_call(object, args_expr)? {
                    return Ok(result);
                }
            }
            if is_callback_method(property) && !args_expr.is_empty() {
                if let Some(result) = self.try_array_callback_method(object, property, args_expr)? {
                    return Ok(result);
                }
            }
            if matches!(
                property.as_str(),
                "push" | "pop" | "shift" | "unshift" | "splice" | "reverse" | "sort"
            ) {
                if let Some(result) = self.try_mutate_array_method(object, property, args_expr)? {
                    return Ok(result);
                }
            }
            let receiver = self.eval_expr(object)?;
            let args = self.eval_args(args_expr)?;
            if let QmlValue::Map(map) = &receiver {
                if map.contains_key("__date_ms") {
                    if let Some(new_ms) = date_set_ms(map, property, &args)? {
                        if let Expr::Ident(name) = object.as_ref() {
                            if let Some(scope) = self.local_scope(name) {
                                let mut borrowed = scope.borrow_mut();
                                if let Some(QmlValue::Map(slot)) = borrowed.get_mut(name) {
                                    slot.insert("__date_ms".into(), QmlValue::Number(new_ms));
                                }
                            }
                        }
                        return Ok(QmlValue::Number(new_ms));
                    }
                }
            }
            self.call_method_on_value(&receiver, property, args)
        } else {
            let callee_value = self.eval_expr(callee)?;
            let args = self.eval_args(args_expr)?;
            self.invoke_value(callee_value, args)
        }
    }

    fn invoke_value(&mut self, value: QmlValue, args: Vec<QmlValue>) -> Result<QmlValue, JsError> {
        match value {
            QmlValue::Function(FunctionRef::Qml { owner, name }) => {
                if let Some(info) = self.host.function_info(owner, &name) {
                    self.call_qml_function(&info, args)
                } else {
                    Err(JsError::new(format!("unknown function '{name}'")))
                }
            }
            QmlValue::Function(FunctionRef::Local(id)) => self.call_closure(id, args),
            QmlValue::Function(FunctionRef::Signal { owner, signal }) => {
                self.host.emit_object_signal(owner, &signal, &args)?;
                Ok(QmlValue::Undefined)
            }
            QmlValue::Function(FunctionRef::Builtin(kind)) => {
                call_builtin_value(&kind, &args)
            }
            _ => Err(JsError::new("value is not callable")),
        }
    }

    fn call_method_on_value(
        &mut self,
        receiver: &QmlValue,
        property: &str,
        args: Vec<QmlValue>,
    ) -> Result<QmlValue, JsError> {
        match receiver {
            QmlValue::Object(id) => {
                if let Some(result) = self.host.call_method(*id, property, &args) {
                    return result;
                }
                if let Some(info) = self.host.function_info(*id, property) {
                    return self.call_qml_function(&info, args);
                }
                if let Some(value) = self.host.read_property(*id, property) {
                    if matches!(value, QmlValue::Function(_)) {
                        return self.invoke_value(value, args);
                    }
                }
                Err(JsError::new(format!(
                    "'{property}' is not a function on object {id}"
                )))
            }
            QmlValue::Function(FunctionRef::Qml { owner, name }) => {
                let owner = *owner;
                let name = name.clone();
                if let Some(info) = self.host.function_info(owner, &name) {
                    self.call_qml_function(&info, args)
                } else {
                    Err(JsError::new(format!("unknown function '{name}'")))
                }
            }
            QmlValue::Function(FunctionRef::Signal { owner, signal }) => match property {
                "connect" => {
                    let callback = args.first().cloned().unwrap_or(QmlValue::Undefined);
                    self.host.connect_signal(*owner, signal, callback)?;
                    Ok(QmlValue::Undefined)
                }
                "disconnect" => {
                    let callback = args.first().cloned().unwrap_or(QmlValue::Undefined);
                    self.host.disconnect_signal(*owner, signal, callback)?;
                    Ok(QmlValue::Undefined)
                }
                "call" => {
                    let mut rest = args;
                    if !rest.is_empty() {
                        rest.remove(0);
                    }
                    self.invoke_value(receiver.clone(), rest)
                }
                "apply" => {
                    let mut rest = args;
                    let applied = if rest.len() >= 2 {
                        rest.remove(0);
                        match rest.remove(1) {
                            QmlValue::Array(values) => values,
                            _ => Vec::new(),
                        }
                    } else {
                        Vec::new()
                    };
                    self.invoke_value(receiver.clone(), applied)
                }
                _ => Err(JsError::new(format!(
                    "'{property}' is not a function on signal"
                ))),
            },
            QmlValue::Function(FunctionRef::Local(_)) | QmlValue::Function(FunctionRef::Builtin(_)) => {
                match property {
                    "call" => {
                        let mut rest = args;
                        if !rest.is_empty() {
                            rest.remove(0);
                        }
                        self.invoke_value(receiver.clone(), rest)
                    }
                    "apply" => {
                        let mut rest = args;
                        if rest.len() >= 2 {
                            rest.remove(0);
                            let applied = match rest.remove(1) {
                                QmlValue::Array(values) => values,
                                _ => Vec::new(),
                            };
                            self.invoke_value(receiver.clone(), applied)
                        } else {
                            self.invoke_value(receiver.clone(), Vec::new())
                        }
                    }
                    _ => Err(JsError::new(format!(
                        "'{property}' is not a function on function"
                    ))),
                }
            }
            QmlValue::String(value) => {
                self.call_string_method_value(value.clone(), property, args)
            }
            QmlValue::Array(values) => {
                if is_callback_method(property) {
                    if let Some(callback) = args.first().cloned() {
                        if matches!(callback, QmlValue::Function(_)) {
                            return self.call_array_callback_values(values, property, &args);
                        }
                    }
                }
                call_array_method(values, property, &args)
            }
            QmlValue::Number(value) => call_number_method(*value, property, &args),
            QmlValue::Bool(value) => call_bool_method(*value, property, &args),
            QmlValue::Map(map) => {
                if map.contains_key("__regex") {
                    return call_regex_method(map, property, &args, &self.regex_cache);
                }
                if map.contains_key("__date_ms") {
                    if let Some(new_ms) = date_set_ms(map, property, &args)? {
                        return Ok(QmlValue::Number(new_ms));
                    }
                    return call_date_method(map, property, &args);
                }
                if property == "toString" {
                    return Ok(QmlValue::String("[object Object]".into()));
                }
                if property == "hasOwnProperty" {
                    let key = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                    return Ok(QmlValue::Bool(map.contains_key(&key)));
                }
                if let Some(value) = map.get(property).cloned() {
                    if matches!(value, QmlValue::Function(_)) {
                        return self.invoke_value(value, args);
                    }
                }
                Err(JsError::new(format!(
                    "'{property}' is not a function on object"
                )))
            }
            QmlValue::Null => Err(JsError::new(format!(
                "cannot call method '{property}' of null"
            ))),
            QmlValue::Undefined => Err(JsError::new(format!(
                "cannot call method '{property}' of undefined"
            ))),
        }
    }

    fn eval_args(&mut self, args_expr: &[Expr]) -> Result<Vec<QmlValue>, JsError> {
        let mut args = Vec::with_capacity(args_expr.len());
        for arg in args_expr {
            args.push(self.eval_expr(arg)?);
        }
        Ok(args)
    }

    fn call_string_method_value(
        &mut self,
        value: String,
        method: &str,
        args: Vec<QmlValue>,
    ) -> Result<QmlValue, JsError> {
        if matches!(method, "replace" | "replaceAll") {
            if matches!(args.get(1), Some(QmlValue::Function(_))) {
                return self.replace_with_function(&value, method, &args);
            }
        }
        call_string_method(&value, method, &args, &self.regex_cache)
    }

    fn replace_with_function(
        &mut self,
        value: &str,
        method: &str,
        args: &[QmlValue],
    ) -> Result<QmlValue, JsError> {
        let Some(callback) = args.get(1).cloned() else {
            return Err(JsError::new("String.replace requires a replacer"));
        };
        let all = method == "replaceAll";
        if let Some(QmlValue::Map(map)) = args.first() {
            if map.contains_key("__regex") {
                let Some(regex) = regex_from_qml(map, &self.regex_cache) else {
                    return Ok(QmlValue::String(value.to_string()));
                };
                let global = all
                    || map
                        .get("__flags")
                        .map(|flags| flags.to_js_string().contains('g'))
                        .unwrap_or(false);
                let mut matches: Vec<(usize, usize, Vec<Option<String>>)> = Vec::new();
                if global {
                    for caps in regex.captures_iter(value) {
                        let Some(m) = caps.get(0) else { continue };
                        let groups = (1..caps.len())
                            .map(|index| caps.get(index).map(|cap| cap.as_str().to_string()))
                            .collect::<Vec<_>>();
                        matches.push((m.start(), m.end(), groups));
                    }
                } else if let Some(caps) = regex.captures(value) {
                    let Some(m) = caps.get(0) else {
                        return Ok(QmlValue::String(value.to_string()));
                    };
                    let groups = (1..caps.len())
                        .map(|index| caps.get(index).map(|cap| cap.as_str().to_string()))
                        .collect::<Vec<_>>();
                    matches.push((m.start(), m.end(), groups));
                }
                let mut out = String::new();
                let mut last = 0usize;
                for (start, end, groups) in matches {
                    if start < last {
                        continue;
                    }
                    out.push_str(&value[last..start]);
                    let offset = value[..start].chars().count() as f64;
                    let mut call_args = Vec::with_capacity(groups.len() + 3);
                    call_args.push(QmlValue::String(value[start..end].to_string()));
                    for group in groups {
                        call_args.push(match group {
                            Some(text) => QmlValue::String(text),
                            None => QmlValue::Undefined,
                        });
                    }
                    call_args.push(QmlValue::Number(offset));
                    call_args.push(QmlValue::String(value.to_string()));
                    let replacement = self
                        .invoke_value(callback.clone(), call_args)?
                        .to_js_string();
                    out.push_str(&replacement);
                    last = end;
                }
                out.push_str(&value[last..]);
                return Ok(QmlValue::String(out));
            }
        }
        let search = args
            .first()
            .map(QmlValue::to_js_string)
            .unwrap_or_else(|| "undefined".to_string());
        let mut positions: Vec<(usize, usize)> = Vec::new();
        if search.is_empty() {
            if all {
                positions.push((0, 0));
                for (index, ch) in value.char_indices() {
                    positions.push((index + ch.len_utf8(), index + ch.len_utf8()));
                }
            } else {
                positions.push((0, 0));
            }
        } else if all {
            let mut cursor = 0usize;
            while cursor <= value.len() {
                let Some(relative) = value[cursor..].find(&search) else {
                    break;
                };
                let start = cursor + relative;
                let end = start + search.len();
                positions.push((start, end));
                cursor = end;
            }
        } else if let Some(start) = value.find(&search) {
            positions.push((start, start + search.len()));
        }
        let mut out = String::new();
        let mut last = 0usize;
        for (start, end) in positions {
            out.push_str(&value[last..start]);
            let offset = value[..start].chars().count() as f64;
            let replacement = self
                .invoke_value(
                    callback.clone(),
                    vec![
                        QmlValue::String(value[start..end].to_string()),
                        QmlValue::Number(offset),
                        QmlValue::String(value.to_string()),
                    ],
                )?
                .to_js_string();
            out.push_str(&replacement);
            last = end;
        }
        out.push_str(&value[last..]);
        Ok(QmlValue::String(out))
    }

    fn call_array_callback_values(
        &mut self,
        values: &[QmlValue],
        method: &str,
        args: &[QmlValue],
    ) -> Result<QmlValue, JsError> {
        let Some(callback) = args.first().cloned() else {
            return Err(JsError::new("callback is not a function"));
        };
        let result = match method {
            "map" | "flatMap" => {
                let mut out = Vec::with_capacity(values.len());
                for (index, value) in values.iter().enumerate() {
                    let mapped = self.invoke_value(
                        callback.clone(),
                        vec![
                            value.clone(),
                            QmlValue::Number(index as f64),
                            QmlValue::Array(values.to_vec()),
                        ],
                    )?;
                    if method == "flatMap" {
                        match mapped {
                            QmlValue::Array(inner) => out.extend(inner),
                            other => out.push(other),
                        }
                    } else {
                        out.push(mapped);
                    }
                }
                QmlValue::Array(out)
            }
            "filter" => {
                let mut out = Vec::new();
                for (index, value) in values.iter().enumerate() {
                    let keep = self.invoke_value(
                        callback.clone(),
                        vec![
                            value.clone(),
                            QmlValue::Number(index as f64),
                            QmlValue::Array(values.to_vec()),
                        ],
                    )?;
                    if keep.is_truthy() {
                        out.push(value.clone());
                    }
                }
                QmlValue::Array(out)
            }
            "forEach" => {
                for (index, value) in values.iter().enumerate() {
                    self.invoke_value(
                        callback.clone(),
                        vec![
                            value.clone(),
                            QmlValue::Number(index as f64),
                            QmlValue::Array(values.to_vec()),
                        ],
                    )?;
                }
                QmlValue::Undefined
            }
            "some" | "every" | "find" | "findIndex" => {
                let mut outcome = if method == "every" {
                    QmlValue::Bool(true)
                } else if method == "find" {
                    QmlValue::Undefined
                } else if method == "findIndex" {
                    QmlValue::Number(-1.0)
                } else {
                    QmlValue::Bool(false)
                };
                for (index, value) in values.iter().enumerate() {
                    let keep = self.invoke_value(
                        callback.clone(),
                        vec![
                            value.clone(),
                            QmlValue::Number(index as f64),
                            QmlValue::Array(values.to_vec()),
                        ],
                    )?;
                    let truthy = keep.is_truthy();
                    match method {
                        "some" => {
                            outcome = QmlValue::Bool(truthy);
                            if truthy {
                                break;
                            }
                        }
                        "every" => {
                            if !truthy {
                                outcome = QmlValue::Bool(false);
                                break;
                            }
                        }
                        "find" => {
                            if truthy {
                                outcome = value.clone();
                                break;
                            }
                        }
                        "findIndex" => {
                            if truthy {
                                outcome = QmlValue::Number(index as f64);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                outcome
            }
            "reduce" => {
                let (mut acc, start) = if args.len() >= 2 {
                    (args[1].clone(), 0usize)
                } else if let Some(first) = values.first() {
                    (first.clone(), 1usize)
                } else {
                    return Err(JsError::new("reduce of empty array with no initial value"));
                };
                for index in start..values.len() {
                    let value = &values[index];
                    acc = self.invoke_value(
                        callback.clone(),
                        vec![
                            acc,
                            value.clone(),
                            QmlValue::Number(index as f64),
                            QmlValue::Array(values.to_vec()),
                        ],
                    )?;
                }
                acc
            }
            "sort" => {
                let mut sorted = values.to_vec();
                let mut swapped = true;
                while swapped {
                    swapped = false;
                    for index in 0..sorted.len().saturating_sub(1) {
                        let cmp = self.invoke_value(
                            callback.clone(),
                            vec![sorted[index].clone(), sorted[index + 1].clone()],
                        )?;
                        if cmp.to_number_js() > 0.0 {
                            sorted.swap(index, index + 1);
                            swapped = true;
                        }
                    }
                }
                QmlValue::Array(sorted)
            }
            _ => return Err(JsError::new(format!("Array.{method} is not supported by MiniJs"))),
        };
        Ok(result)
    }

    fn eval_delete(&mut self, expr: &Expr) -> Result<bool, JsError> {
        match expr {
            Expr::Member { object, property } => {
                if let Expr::Ident(name) = object.as_ref() {
                    if let Some(scope) = self.local_scope(name) {
                        let mut borrowed = scope.borrow_mut();
                        if let Some(slot) = borrowed.get_mut(name) {
                            if let QmlValue::Map(map) = slot {
                                map.remove(property);
                                return Ok(true);
                            }
                            if matches!(slot, QmlValue::Array(_)) {
                                return Ok(false);
                            }
                        }
                    }
                }
                let value = self.eval_expr(object)?;
                Ok(!matches!(value, QmlValue::Object(_) | QmlValue::Function(_)))
            }
            Expr::Index { object, index } => {
                if let Expr::Ident(name) = object.as_ref() {
                    let key = self.eval_expr(index)?.to_js_string();
                    if let Some(scope) = self.local_scope(name) {
                        let mut borrowed = scope.borrow_mut();
                        if let Some(slot) = borrowed.get_mut(name) {
                            match slot {
                                QmlValue::Map(map) => {
                                    map.remove(&key);
                                    return Ok(true);
                                }
                                QmlValue::Array(values) => {
                                    if let Some(i) = parse_index(&key) {
                                        if i < values.len() {
                                            values[i] = QmlValue::Undefined;
                                        }
                                        return Ok(true);
                                    }
                                    return Ok(false);
                                }
                                _ => {}
                            }
                        }
                    }
                    let _ = self.eval_expr(object)?;
                    return Ok(true);
                }
                let value = self.eval_expr(object)?;
                let _ = self.eval_expr(index)?;
                Ok(!matches!(value, QmlValue::Object(_) | QmlValue::Function(_)))
            }
            Expr::Ident(_) => Ok(false),
            other => {
                let _ = self.eval_expr(other)?;
                Ok(true)
            }
        }
    }

    fn eval_optional_chain(
        &mut self,
        base: &Expr,
        steps: &[ChainStep],
    ) -> Result<QmlValue, JsError> {
        let mut current = self.eval_expr(base)?;
        let mut index = 0usize;
        while index < steps.len() {
            match &steps[index] {
                ChainStep::Member {
                    property,
                    optional,
                } => {
                    if *optional && current.is_nullish() {
                        return Ok(QmlValue::Undefined);
                    }
                    if let Some(ChainStep::Call {
                        args,
                        optional: call_optional,
                    }) = steps.get(index + 1)
                    {
                        if !*call_optional {
                            let evaluated = self.eval_args(args)?;
                            current = self.call_method_on_value(&current, property, evaluated)?;
                            index += 2;
                            continue;
                        }
                    }
                    current = self.read_member(&current, property)?;
                }
                ChainStep::Index { index: expr_index, optional } => {
                    if *optional && current.is_nullish() {
                        return Ok(QmlValue::Undefined);
                    }
                    let key = self.eval_expr(expr_index)?;
                    if let Some(ChainStep::Call {
                        args,
                        optional: call_optional,
                    }) = steps.get(index + 1)
                    {
                        if !*call_optional {
                            let evaluated = self.eval_args(args)?;
                            current = self.call_method_on_value(
                                &current,
                                &key.to_js_string(),
                                evaluated,
                            )?;
                            index += 2;
                            continue;
                        }
                    }
                    current = self.read_index(&current, &key)?;
                }
                ChainStep::Call { args, optional } => {
                    if *optional && current.is_nullish() {
                        return Ok(QmlValue::Undefined);
                    }
                    let evaluated = self.eval_args(args)?;
                    current = self.invoke_value(current, evaluated)?;
                }
            }
            index += 1;
        }
        Ok(current)
    }

    fn try_prototype_call(
        &mut self,
        object: &Expr,
        args_expr: &[Expr],
    ) -> Result<Option<QmlValue>, JsError> {
        let target = self.eval_expr(object)?;
        let kind = match target {
            QmlValue::Function(FunctionRef::Builtin(kind)) => kind,
            _ => return Ok(None),
        };
        let Some((proto_name, method)) = kind.split_once('.') else {
            return Ok(None);
        };
        if !matches!(
            proto_name,
            "Object" | "Array" | "String" | "Number" | "Boolean"
        ) {
            return Ok(None);
        }
        let args = self.eval_args(args_expr)?;
        let Some(receiver) = args.first().cloned() else {
            return Ok(Some(QmlValue::Undefined));
        };
        let rest = &args[1..];
        let result = match proto_name {
            "Object" => match method {
                "hasOwnProperty" => {
                    let key = rest.first().map(QmlValue::to_js_string).unwrap_or_default();
                    let found = match &receiver {
                        QmlValue::Map(map) => map.contains_key(&key),
                        QmlValue::Array(values) => key
                            .parse::<usize>()
                            .is_ok_and(|index| index < values.len()),
                        QmlValue::String(text) => key == "length"
                            || key.parse::<usize>().is_ok_and(|i| i < text.chars().count()),
                        _ => false,
                    };
                    QmlValue::Bool(found)
                }
                "toString" => QmlValue::String("[object Object]".into()),
                _ => QmlValue::Undefined,
            },
            "Array" => match &receiver {
                QmlValue::Array(values) => call_array_method(values, method, rest)?,
                _ => QmlValue::Undefined,
            },
            "String" => {
                self.call_string_method_value(receiver.to_js_string(), method, rest.to_vec())?
            }
            "Number" => call_number_method(receiver.to_number_js(), method, rest)?,
            "Boolean" => call_bool_method(receiver.is_truthy(), method, rest)?,
            _ => QmlValue::Undefined,
        };
        Ok(Some(result))
    }

    fn try_array_callback_method(
        &mut self,
        object: &Expr,
        method: &str,
        args_expr: &[Expr],
    ) -> Result<Option<QmlValue>, JsError> {
        let receiver = self.eval_expr(object)?;
        let QmlValue::Array(values) = receiver else {
            return Ok(None);
        };
        let Some(callback_expr) = args_expr.first() else {
            return Ok(None);
        };
        let callback = self.eval_expr(callback_expr)?;
        if !matches!(callback, QmlValue::Function(_)) {
            return Ok(None);
        }
        let mut args = Vec::with_capacity(args_expr.len());
        args.push(callback);
        for expr in args_expr.iter().skip(1) {
            args.push(self.eval_expr(expr)?);
        }
        let result = self.call_array_callback_values(&values, method, &args)?;
        if method == "sort" {
            if let QmlValue::Array(sorted) = &result {
                if let Ok(target) = expr_to_target(object.clone()) {
                    let _ = self.write_target(&target, QmlValue::Array(sorted.clone()));
                }
            }
        }
        Ok(Some(result))
    }

    fn try_mutate_array_method(
        &mut self,
        object: &Expr,
        method: &str,
        args_expr: &[Expr],
    ) -> Result<Option<QmlValue>, JsError> {
        // Only mutate when the receiver is an assignable path (local ident,
        // member or index). Temporary literals stay immutable.
        let target = match expr_to_target(object.clone()) {
            Ok(target) => target,
            Err(_) => return Ok(None),
        };
        // Fast path: local array slot.
        if let AssignTarget::Ident(name) = &target {
            let is_local_array = matches!(self.lookup_local(name), Some(QmlValue::Array(_)));
            if is_local_array {
                let args = self.eval_args(args_expr)?;
                if let Some(scope) = self.local_scope(name) {
                    let mut borrowed = scope.borrow_mut();
                    if let Some(QmlValue::Array(values)) = borrowed.get_mut(name) {
                        let result = mutate_array_in_place(values, method, &args)?;
                        return Ok(Some(result));
                    }
                }
                return Ok(None);
            }
            if self.lookup_local(name).is_some() {
                return Ok(None);
            }
        }
        let current = self.read_target(&target)?;
        let QmlValue::Array(mut values) = current else {
            return Ok(None);
        };
        let args = self.eval_args(args_expr)?;
        let result = mutate_array_in_place(&mut values, method, &args)?;
        self.write_target(&target, QmlValue::Array(values))?;
        Ok(Some(result))
    }

    fn call_qml_function(
        &mut self,
        info: &FunctionInfo,
        args: Vec<QmlValue>,
    ) -> Result<QmlValue, JsError> {
        if self.depth >= MAX_CALL_DEPTH {
            return Err(JsError::new("maximum call depth exceeded"));
        }
        let program = match cached_program(&self.cache, &self.pointer_cache, &info.body) {
            Ok(program) => program,
            Err(error) => return Err(error),
        };
        self.depth += 1;
        self.host.push_scope(info.owner);
        self.host_cache.clear();
        let mut params_scope = FastMap::default();
        for (index, param) in info.params.iter().enumerate() {
            params_scope.insert(
                param.clone(),
                args.get(index).cloned().unwrap_or(QmlValue::Undefined),
            );
        }
        self.scopes.push(Rc::new(RefCell::new(params_scope)));
        let result = self.exec_stmts(&program);
        self.scopes.pop();
        self.host.pop_scope();
        self.host_cache.clear();
        self.depth -= 1;
        let flow = result?;
        match flow {
            JsFlow::Return(value) | JsFlow::Normal(value) => Ok(value),
            JsFlow::Break => Err(JsError::new("'break' outside a loop")),
            JsFlow::Continue => Err(JsError::new("'continue' outside a loop")),
        }
    }
}

fn eval_binary(op: BinOp, left: &QmlValue, right: &QmlValue) -> QmlValue {
    match op {
        BinOp::Add => left.add(right),
        BinOp::Sub => QmlValue::Number(left.to_number_js() - right.to_number_js()),
        BinOp::Mul => QmlValue::Number(left.to_number_js() * right.to_number_js()),
        BinOp::Div => QmlValue::Number(left.to_number_js() / right.to_number_js()),
        BinOp::Mod => QmlValue::Number(left.to_number_js() % right.to_number_js()),
        BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
            let left_date = date_ms_of(left);
            let right_date = date_ms_of(right);
            let ordering = if left_date.is_some() || right_date.is_some() {
                let l = left_date.unwrap_or_else(|| left.to_number_js());
                let r = right_date.unwrap_or_else(|| right.to_number_js());
                l.partial_cmp(&r)
            } else {
                match (left, right) {
                    (QmlValue::String(a), QmlValue::String(b)) => {
                        if op == BinOp::Lt {
                            return QmlValue::Bool(a < b);
                        }
                        if op == BinOp::Le {
                            return QmlValue::Bool(a <= b);
                        }
                        if op == BinOp::Gt {
                            return QmlValue::Bool(a > b);
                        }
                        return QmlValue::Bool(a >= b);
                    }
                    _ => left.to_number_js().partial_cmp(&right.to_number_js()),
                }
            };
            let result = match (op, ordering) {
                (BinOp::Lt, Some(std::cmp::Ordering::Less)) => true,
                (BinOp::Le, Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)) => true,
                (BinOp::Gt, Some(std::cmp::Ordering::Greater)) => true,
                (BinOp::Ge, Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)) => true,
                _ => false,
            };
            QmlValue::Bool(result)
        }
        BinOp::Eq => QmlValue::Bool(date_loose_eq(left, right).unwrap_or_else(|| left.loose_eq(right))),
        BinOp::Ne => QmlValue::Bool(!date_loose_eq(left, right).unwrap_or_else(|| left.loose_eq(right))),
        BinOp::StrictEq => QmlValue::Bool(left.strict_eq(right)),
        BinOp::StrictNe => QmlValue::Bool(!left.strict_eq(right)),
        BinOp::BitAnd => {
            QmlValue::Number(((left.to_number_js() as i64) & (right.to_number_js() as i64)) as f64)
        }
        BinOp::BitOr => {
            QmlValue::Number(((left.to_number_js() as i64) | (right.to_number_js() as i64)) as f64)
        }
        BinOp::BitXor => {
            QmlValue::Number(((left.to_number_js() as i64) ^ (right.to_number_js() as i64)) as f64)
        }
        BinOp::Shl => {
            QmlValue::Number(
                ((left.to_number_js() as i64) << (right.to_number_js() as u32 & 63)) as f64,
            )
        }
        BinOp::Shr => {
            QmlValue::Number(
                ((left.to_number_js() as i64) >> (right.to_number_js() as u32 & 63)) as f64,
            )
        }
        BinOp::UShr => {
            QmlValue::Number(
                ((left.to_number_js() as u64) >> (right.to_number_js() as u32 & 63)) as f64,
            )
        }
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(value) = u8::from_str_radix(&text[i + 1..i + 3], 16) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn parse_index(property: &str) -> Option<usize> {
    if property.is_empty() || !property.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    property.parse::<usize>().ok()
}

fn index_to_usize(index: &QmlValue) -> Option<usize> {
    match index {
        QmlValue::Number(value) if value.is_finite() && *value >= 0.0 => {
            Some(value.trunc() as usize)
        }
        QmlValue::String(value) => parse_index(value.trim()),
        _ => None,
    }
}

fn builtin_function(
    name: &str,
    interp: &mut Interp<'_>,
    args_expr: &[Expr],
) -> Result<Option<QmlValue>, JsError> {
    let known = matches!(
        name,
        "Number"
            | "String"
            | "Boolean"
            | "parseInt"
            | "parseFloat"
            | "isNaN"
            | "isFinite"
            | "decodeURIComponent"
            | "encodeURIComponent"
    );
    if !known {
        return Ok(None);
    }
    let args = interp.eval_args(args_expr)?;
    let value = match name {
        "Number" => match args.first() {
            Some(value) => QmlValue::Number(value.to_number_js()),
            None => QmlValue::Number(0.0),
        },
        "String" => match args.first() {
            Some(value) => QmlValue::String(value.to_js_string()),
            None => QmlValue::String(String::new()),
        },
        "Boolean" => QmlValue::Bool(args.first().is_some_and(QmlValue::is_truthy)),
        "parseInt" => {
            let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let radix = args
                .get(1)
                .and_then(QmlValue::as_f64)
                .map(|value| value as u32)
                .filter(|radix| (2..=36).contains(radix))
                .unwrap_or(10);
            let trimmed = text.trim();
            let mut end = 0usize;
            let mut chars = trimmed.chars().peekable();
            if let Some(sign) = chars.peek().copied() {
                if sign == '+' || sign == '-' {
                    end += 1;
                    chars.next();
                }
            }
            while let Some(ch) = chars.peek().copied() {
                if ch.to_digit(radix).is_some() {
                    end += 1;
                    chars.next();
                } else {
                    break;
                }
            }
            let prefix: String = trimmed.chars().take(end).collect();
            let parsed = i64::from_str_radix(&prefix, radix)
                .map(|v| v as f64)
                .unwrap_or(f64::NAN);
            QmlValue::Number(parsed)
        }
        "parseFloat" => {
            let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let trimmed = text.trim();
            let mut end = 0usize;
            let mut seen_dot = false;
            let mut seen_exp = false;
            for (index, ch) in trimmed.chars().enumerate() {
                let ok = if ch.is_ascii_digit() {
                    true
                } else if (ch == '+' || ch == '-') && index == 0 {
                    true
                } else if ch == '.' && !seen_dot && !seen_exp {
                    seen_dot = true;
                    true
                } else if (ch == 'e' || ch == 'E') && !seen_exp {
                    seen_exp = true;
                    true
                } else {
                    false
                };
                if ok {
                    end = index + ch.len_utf8();
                } else {
                    break;
                }
            }
            let parsed = trimmed[..end].parse::<f64>().unwrap_or(f64::NAN);
            QmlValue::Number(parsed)
        }
        "isNaN" => QmlValue::Bool(
            args.first()
                .map(|value| value.to_number_js().is_nan())
                .unwrap_or(true),
        ),
        "isFinite" => QmlValue::Bool(
            args.first()
                .map(|value| value.to_number_js().is_finite())
                .unwrap_or(false),
        ),
        "decodeURIComponent" => {
            let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            QmlValue::String(percent_decode(&text))
        }
        "encodeURIComponent" => {
            let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            QmlValue::String(percent_encode(&text))
        }
        _ => QmlValue::Undefined,
    };
    Ok(Some(value))
}

fn eval_math(property: &str, args: &[QmlValue]) -> Result<QmlValue, JsError> {
    let number = |index: usize| -> f64 {
        args.get(index)
            .map(QmlValue::to_number_js)
            .unwrap_or(f64::NAN)
    };
    let value = match property {
        "abs" => number(0).abs(),
        "round" => (number(0) + 0.5).floor(),
        "floor" => number(0).floor(),
        "ceil" => number(0).ceil(),
        "trunc" => number(0).trunc(),
        "sign" => {
            let value = number(0);
            if value.is_nan() {
                f64::NAN
            } else if value > 0.0 {
                1.0
            } else if value < 0.0 {
                -1.0
            } else {
                value
            }
        }
        "min" => {
            if args.is_empty() {
                f64::INFINITY
            } else {
                args.iter()
                    .map(QmlValue::to_number_js)
                    .fold(f64::INFINITY, f64::min)
            }
        }
        "max" => {
            if args.is_empty() {
                f64::NEG_INFINITY
            } else {
                args.iter()
                    .map(QmlValue::to_number_js)
                    .fold(f64::NEG_INFINITY, f64::max)
            }
        }
        "pow" => number(0).powf(number(1)),
        "sqrt" => number(0).sqrt(),
        "cbrt" => number(0).cbrt(),
        "imul" => {
            let a = js_to_int32(number(0));
            let b = js_to_int32(number(1));
            a.wrapping_mul(b) as f64
        }
        "hypot" => {
            let mut sum = 0.0f64;
            let mut has_inf = false;
            let mut has_nan = false;
            for arg in args {
                let value = arg.to_number_js();
                if value.is_nan() {
                    has_nan = true;
                } else if value.is_infinite() {
                    has_inf = true;
                } else {
                    let magnitude = value.abs();
                    sum += magnitude * magnitude;
                }
            }
            if has_inf {
                f64::INFINITY
            } else if has_nan {
                f64::NAN
            } else {
                sum.sqrt()
            }
        }
        "sin" => number(0).sin(),
        "cos" => number(0).cos(),
        "tan" => number(0).tan(),
        "asin" => number(0).asin(),
        "acos" => number(0).acos(),
        "atan" => number(0).atan(),
        "atan2" => number(0).atan2(number(1)),
        "sinh" => number(0).sinh(),
        "cosh" => number(0).cosh(),
        "tanh" => number(0).tanh(),
        "asinh" => number(0).asinh(),
        "acosh" => number(0).acosh(),
        "atanh" => number(0).atanh(),
        "log" => number(0).ln(),
        "log2" => number(0).log2(),
        "log10" => number(0).log10(),
        "log1p" => number(0).ln_1p(),
        "exp" => number(0).exp(),
        "expm1" => number(0).exp_m1(),
        "clz32" => (js_to_int32(number(0)) as u32).leading_zeros() as f64,
        "fround" => (number(0) as f32) as f64,
        "random" => next_pseudo_random(),
        other => {
            return Err(JsError::new(format!("Math.{other} is not supported by MiniJs")));
        }
    };
    Ok(QmlValue::Number(value))
}

fn is_callback_method(method: &str) -> bool {
    matches!(
        method,
        "map" | "filter" | "forEach" | "some" | "every" | "find" | "findIndex"
            | "reduce" | "sort" | "flatMap"
    )
}

fn regex_to_qml(pattern: &str, flags: &str) -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert("__regex".into(), QmlValue::String(pattern.to_string()));
    map.insert("__flags".into(), QmlValue::String(flags.to_string()));
    QmlValue::Map(map)
}

fn build_rust_regex(pattern: &str, flags: &str) -> Option<RustRegex> {
    let mut prefix = String::new();
    if flags.contains('i') {
        prefix.push('i');
    }
    if flags.contains('m') {
        prefix.push('m');
    }
    if flags.contains('s') {
        prefix.push('s');
    }
    let mut pattern = pattern.to_string();
    if pattern.starts_with('/') && pattern.ends_with('/') && pattern.len() >= 2 {
        pattern = pattern[1..pattern.len() - 1].to_string();
    }
    if prefix.is_empty() {
        RustRegex::new(&pattern).ok()
    } else {
        RustRegex::new(&format!("(?{prefix}){pattern}")).ok().or_else(|| RustRegex::new(&pattern).ok())
    }
}

fn regex_from_qml(
    map: &BTreeMap<String, QmlValue>,
    cache: &Rc<RefCell<FastMap<(String, String), Option<Rc<RustRegex>>>>>,
) -> Option<Rc<RustRegex>> {
    let pattern = map.get("__regex")?.to_js_string();
    let flags = map
        .get("__flags")
        .map(QmlValue::to_js_string)
        .unwrap_or_default();
    let key = (pattern.clone(), flags.clone());
    if let Some(cached) = cache.borrow().get(&key) {
        return cached.clone();
    }
    let built = build_rust_regex(&pattern, &flags).map(Rc::new);
    cache.borrow_mut().insert(key, built.clone());
    built
}

fn expand_replacement(template: &str, caps: &regex::Captures<'_>) -> String {
    let mut out = String::new();
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '$' {
            match chars.peek().copied() {
                Some('&') => {
                    chars.next();
                    out.push_str(caps.get(0).map(|m| m.as_str()).unwrap_or(""));
                }
                Some('$') => {
                    chars.next();
                    out.push('$');
                }
                Some(c) if c.is_ascii_digit() => {
                    let mut num = String::new();
                    while let Some(d) = chars.peek().copied() {
                        if d.is_ascii_digit() && num.len() < 2 {
                            num.push(d);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    if let Ok(index) = num.parse::<usize>() {
                        out.push_str(caps.get(index).map(|m| m.as_str()).unwrap_or(""));
                    }
                }
                _ => out.push('$'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn call_regex_method(
    map: &BTreeMap<String, QmlValue>,
    property: &str,
    args: &[QmlValue],
    cache: &Rc<RefCell<FastMap<(String, String), Option<Rc<RustRegex>>>>>,
) -> Result<QmlValue, JsError> {
    let Some(regex) = regex_from_qml(map, cache) else {
        return Ok(match property {
            "test" => QmlValue::Bool(false),
            "exec" | "match" => QmlValue::Null,
            _ => QmlValue::Undefined,
        });
    };
    match property {
        "test" => {
            let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            Ok(QmlValue::Bool(regex.is_match(&text)))
        }
        "exec" => {
            let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            if let Some(caps) = regex.captures(&text) {
                let values = caps
                    .iter()
                    .map(|m| {
                        QmlValue::String(m.map(|m| m.as_str().to_string()).unwrap_or_default())
                    })
                    .collect();
                Ok(QmlValue::Array(values))
            } else {
                Ok(QmlValue::Null)
            }
        }
        "toString" => {
            let pattern = map.get("__regex").map(QmlValue::to_js_string).unwrap_or_default();
            let flags = map.get("__flags").map(QmlValue::to_js_string).unwrap_or_default();
            Ok(QmlValue::String(format!("/{pattern}/{flags}")))
        }
        other => Err(JsError::new(format!(
            "RegExp.{other} is not supported by MiniJs"
        ))),
    }
}

fn date_ms_of(value: &QmlValue) -> Option<f64> {
    match value {
        QmlValue::Map(map) => map.get("__date_ms").and_then(QmlValue::as_f64),
        _ => None,
    }
}

fn date_loose_eq(left: &QmlValue, right: &QmlValue) -> Option<bool> {
    let left_date = date_ms_of(left);
    let right_date = date_ms_of(right);
    if left_date.is_none() && right_date.is_none() {
        return None;
    }
    let compare = |date: f64, other: &QmlValue| -> Option<bool> {
        match other {
            QmlValue::Number(number) => Some(date == *number),
            QmlValue::String(text) => text.trim().parse::<f64>().ok().map(|number| date == number),
            QmlValue::Bool(flag) => Some(date == if *flag { 1.0 } else { 0.0 }),
            QmlValue::Map(map) if map.contains_key("__date_ms") => {
                Some(date == map.get("__date_ms").and_then(QmlValue::as_f64).unwrap_or(f64::NAN))
            }
            _ => Some(false),
        }
    };
    if let Some(date) = left_date {
        compare(date, right)
    } else {
        right_date.and_then(|date| compare(date, left))
    }
}

fn parse_iso_date_ms(text: &str) -> Option<f64> {
    let text = text.trim();
    let bytes = text.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i64 = text[0..4].parse().ok()?;
    let month: i64 = text[5..7].parse().ok()?;
    let day: i64 = text[8..10].parse().ok()?;
    let mut hours = 0.0f64;
    let mut minutes = 0.0f64;
    let mut seconds = 0.0f64;
    let mut millis = 0.0f64;
    if bytes.len() > 10 && (bytes[10] == b'T' || bytes[10] == b't' || bytes[10] == b' ') {
        let time_part = &text[11..];
        let time_part = time_part.trim_end_matches('Z').trim_end_matches('z');
        let mut pieces = time_part.split(':');
        if let Some(hour) = pieces.next() {
            hours = hour.parse().ok()?;
        }
        if let Some(minute) = pieces.next() {
            minutes = minute.parse().ok()?;
        }
        if let Some(second) = pieces.next() {
            if let Some((whole, frac)) = second.split_once('.') {
                seconds = whole.parse().ok()?;
                let digits: String = frac.chars().take(3).collect();
                let padded = format!("{digits:0<3}");
                millis = padded.parse().ok()?;
            } else {
                seconds = second.parse().ok()?;
            }
        }
    }
    Some(date_parts_to_ms(year, month - 1, day as f64, hours, minutes, seconds, millis))
}

fn date_utc_from_args(args: &[QmlValue]) -> f64 {
    if args.is_empty() {
        return f64::NAN;
    }
    let number = |index: usize, default: f64| -> f64 {
        match args.get(index) {
            Some(value) => value.to_number_js(),
            None => default,
        }
    };
    let mut year = number(0, f64::NAN);
    if !year.is_finite() {
        return f64::NAN;
    }
    let year_int = year.trunc();
    if (0.0..=99.0).contains(&year_int) {
        year = 1900.0 + year_int;
    }
    let month = number(1, 0.0);
    let day = number(2, 1.0);
    let hours = number(3, 0.0);
    let minutes = number(4, 0.0);
    let seconds = number(5, 0.0);
    let millis = number(6, 0.0);
    if [year, month, day, hours, minutes, seconds, millis]
        .iter()
        .any(|value| !value.is_finite())
    {
        return f64::NAN;
    }
    date_parts_to_ms(
        year as i64,
        month as i64,
        day,
        hours,
        minutes,
        seconds,
        millis,
    )
}

fn date_parts_to_ms(
    year: i64,
    month_index: i64,
    day: f64,
    hours: f64,
    minutes: f64,
    seconds: f64,
    millis: f64,
) -> f64 {
    let total_months = year * 12 + month_index;
    let normalized_year = total_months.div_euclid(12);
    let normalized_month = total_months.rem_euclid(12) + 1;
    let days = days_from_civil(normalized_year, normalized_month, 1) as f64 + (day - 1.0);
    days * 86_400_000.0
        + hours * 3_600_000.0
        + minutes * 60_000.0
        + seconds * 1000.0
        + millis
}

fn make_date(args: &[QmlValue], now_ms: f64) -> QmlValue {
    let ms = if args.is_empty() {
        now_ms
    } else if args.len() == 1 {
        match &args[0] {
            QmlValue::Number(value) => *value,
            QmlValue::String(text) => parse_iso_date_ms(text).unwrap_or(f64::NAN),
            other => other.to_number_js(),
        }
    } else {
        let number = |index: usize, default: f64| -> f64 {
            match args.get(index) {
                Some(value) => value.to_number_js(),
                None => default,
            }
        };
        let mut year = number(0, 0.0);
        let year_int = year.trunc();
        if (0.0..=99.0).contains(&year_int) {
            year = 1900.0 + year_int;
        }
        let month = number(1, 0.0);
        let day = number(2, 1.0);
        let hours = number(3, 0.0);
        let minutes = number(4, 0.0);
        let seconds = number(5, 0.0);
        let millis = number(6, 0.0);
        if [year, month, day, hours, minutes, seconds, millis]
            .iter()
            .any(|value| !value.is_finite())
        {
            f64::NAN
        } else {
            date_parts_to_ms(
                year as i64,
                month as i64,
                day,
                hours,
                minutes,
                seconds,
                millis,
            )
        }
    };
    let mut result = BTreeMap::new();
    result.insert("__date_ms".into(), QmlValue::Number(ms));
    QmlValue::Map(result)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn date_decompose(ms: f64) -> (i64, i64, i64, i64, i64, i64, i64) {
    let total_days = (ms / 86_400_000.0).floor() as i64;
    let day_ms = ms - total_days as f64 * 86_400_000.0;
    let (year, month, day) = civil_from_days(total_days);
    let hours = (day_ms / 3_600_000.0).floor() as i64;
    let minutes = ((day_ms - hours as f64 * 3_600_000.0) / 60_000.0).floor() as i64;
    let seconds = ((day_ms
        - hours as f64 * 3_600_000.0
        - minutes as f64 * 60_000.0)
        / 1000.0)
        .floor() as i64;
    let millis = (ms - total_days as f64 * 86_400_000.0
        - hours as f64 * 3_600_000.0
        - minutes as f64 * 60_000.0
        - seconds as f64 * 1000.0)
        .floor() as i64;
    (year, month, day, hours, minutes, seconds, millis)
}

fn date_set_ms(
    map: &BTreeMap<String, QmlValue>,
    property: &str,
    args: &[QmlValue],
) -> Result<Option<f64>, JsError> {
    let ms = map
        .get("__date_ms")
        .and_then(QmlValue::as_f64)
        .unwrap_or(f64::NAN);
    if property == "setTime" {
        return Ok(Some(
            args.first().map(QmlValue::to_number_js).unwrap_or(f64::NAN),
        ));
    }
    if !matches!(
        property,
        "setDate"
            | "setUTCDate"
            | "setHours"
            | "setUTCHours"
            | "setMinutes"
            | "setUTCMinutes"
            | "setSeconds"
            | "setUTCSeconds"
            | "setMilliseconds"
            | "setUTCMilliseconds"
            | "setMonth"
            | "setUTCMonth"
            | "setFullYear"
            | "setUTCFullYear"
    ) {
        return Ok(None);
    }
    if !ms.is_finite() {
        return Ok(Some(f64::NAN));
    }
    let (year, month, day, hours, minutes, seconds, millis) = date_decompose(ms);
    let arg_num = |index: usize, default: f64| -> f64 {
        match args.get(index) {
            Some(value) => value.to_number_js(),
            None => default,
        }
    };
    let mut new_year = year;
    let mut new_month = month - 1;
    let mut new_day = day as f64;
    let mut new_hours = hours as f64;
    let mut new_minutes = minutes as f64;
    let mut new_seconds = seconds as f64;
    let mut new_millis = millis as f64;
    match property {
        "setDate" | "setUTCDate" => {
            new_day = arg_num(0, f64::NAN);
        }
        "setHours" | "setUTCHours" => {
            new_hours = arg_num(0, f64::NAN);
            if args.len() > 1 {
                new_minutes = arg_num(1, f64::NAN);
            }
            if args.len() > 2 {
                new_seconds = arg_num(2, f64::NAN);
            }
            if args.len() > 3 {
                new_millis = arg_num(3, f64::NAN);
            }
        }
        "setMinutes" | "setUTCMinutes" => {
            new_minutes = arg_num(0, f64::NAN);
            if args.len() > 1 {
                new_seconds = arg_num(1, f64::NAN);
            }
            if args.len() > 2 {
                new_millis = arg_num(2, f64::NAN);
            }
        }
        "setSeconds" | "setUTCSeconds" => {
            new_seconds = arg_num(0, f64::NAN);
            if args.len() > 1 {
                new_millis = arg_num(1, f64::NAN);
            }
        }
        "setMilliseconds" | "setUTCMilliseconds" => {
            new_millis = arg_num(0, f64::NAN);
        }
        "setMonth" | "setUTCMonth" => {
            new_month = arg_num(0, f64::NAN).trunc() as i64;
            if args.len() > 1 {
                new_day = arg_num(1, f64::NAN);
            }
        }
        "setFullYear" | "setUTCFullYear" => {
            new_year = arg_num(0, f64::NAN).trunc() as i64;
            if args.len() > 1 {
                new_month = arg_num(1, f64::NAN).trunc() as i64;
            }
            if args.len() > 2 {
                new_day = arg_num(2, f64::NAN);
            }
        }
        _ => {}
    }
    let values = [
        new_day,
        new_hours,
        new_minutes,
        new_seconds,
        new_millis,
    ];
    if values.iter().any(|value| !value.is_finite()) || args.first().is_some_and(|v| !v.to_number_js().is_finite()) {
        return Ok(Some(f64::NAN));
    }
    Ok(Some(date_parts_to_ms(
        new_year,
        new_month,
        new_day,
        new_hours,
        new_minutes,
        new_seconds,
        new_millis,
    )))
}

fn call_date_method(
    map: &BTreeMap<String, QmlValue>,
    property: &str,
    _args: &[QmlValue],
) -> Result<QmlValue, JsError> {
    let ms = map
        .get("__date_ms")
        .and_then(QmlValue::as_f64)
        .unwrap_or(f64::NAN);
    let (year, month, day, hours, minutes, seconds, millis) = date_decompose(ms);
    let total_days = (ms / 86_400_000.0).floor() as i64;
    let weekday = ((total_days + 4).rem_euclid(7)) as f64;
    let value = match property {
        "getTime" | "valueOf" => QmlValue::Number(ms),
        "getFullYear" | "getUTCFullYear" => QmlValue::Number(year as f64),
        "getMonth" | "getUTCMonth" => QmlValue::Number((month - 1) as f64),
        "getDate" | "getUTCDate" => QmlValue::Number(day as f64),
        "getDay" | "getUTCDay" => QmlValue::Number(weekday),
        "getHours" | "getUTCHours" => QmlValue::Number(hours as f64),
        "getMinutes" | "getUTCMinutes" => QmlValue::Number(minutes as f64),
        "getSeconds" | "getUTCSeconds" => QmlValue::Number(seconds as f64),
        "getMilliseconds" | "getUTCMilliseconds" => QmlValue::Number(millis as f64),
        "getTimezoneOffset" => QmlValue::Number(0.0),
        "toString" | "toISOString" | "toJSON" => QmlValue::String(format!(
            "{year:04}-{month:02}-{day:02}T{hours:02}:{minutes:02}:{seconds:02}.{millis:03}Z"
        )),
        other => {
            return Err(JsError::new(format!(
                "Date.{other} is not supported by MiniJs"
            )))
        }
    };
    Ok(value)
}

fn js_to_int32(value: f64) -> i32 {
    if !value.is_finite() || value == 0.0 {
        return 0;
    }
    let wrapped = value.trunc().rem_euclid(4_294_967_296.0);
    if wrapped >= 2_147_483_648.0 {
        (wrapped - 4_294_967_296.0) as i32
    } else {
        wrapped as i32
    }
}

fn call_object_static(
    property: &str,
    args: &[QmlValue],
) -> Result<QmlValue, JsError> {
    let keys_of = |value: &QmlValue| -> Vec<QmlValue> {
        match value {
            QmlValue::Map(map) => map
                .keys()
                .map(|key| QmlValue::String(key.clone()))
                .collect(),
            QmlValue::Array(values) => (0..values.len())
                .map(|index| QmlValue::String(index.to_string()))
                .collect(),
            QmlValue::String(text) => (0..text.chars().count())
                .map(|index| QmlValue::String(index.to_string()))
                .collect(),
            _ => Vec::new(),
        }
    };
    let value = match property {
        "keys" | "getOwnPropertyNames" => {
            QmlValue::Array(args.first().map(keys_of).unwrap_or_default())
        }
        "values" => {
            let values = match args.first() {
                Some(QmlValue::Map(map)) => map.values().cloned().collect(),
                Some(QmlValue::Array(values)) => values.clone(),
                _ => Vec::new(),
            };
            QmlValue::Array(values)
        }
        "entries" => {
            let entries = match args.first() {
                Some(QmlValue::Map(map)) => map
                    .iter()
                    .map(|(key, value)| {
                        QmlValue::Array(vec![
                            QmlValue::String(key.clone()),
                            value.clone(),
                        ])
                    })
                    .collect(),
                Some(QmlValue::Array(values)) => values
                    .iter()
                    .enumerate()
                    .map(|(index, value)| {
                        QmlValue::Array(vec![
                            QmlValue::String(index.to_string()),
                            value.clone(),
                        ])
                    })
                    .collect(),
                _ => Vec::new(),
            };
            QmlValue::Array(entries)
        }
        "fromEntries" => {
            let mut map = BTreeMap::new();
            if let Some(QmlValue::Array(entries)) = args.first() {
                for entry in entries {
                    if let QmlValue::Array(pair) = entry {
                        if let (Some(key), Some(value)) = (pair.first(), pair.get(1)) {
                            map.insert(key.to_js_string(), value.clone());
                        }
                    }
                }
            }
            QmlValue::Map(map)
        }
        "assign" => {
            let mut result = match args.first() {
                Some(QmlValue::Map(map)) => map.clone(),
                Some(QmlValue::Array(values)) => {
                    let mut map = BTreeMap::new();
                    for (index, value) in values.iter().enumerate() {
                        map.insert(index.to_string(), value.clone());
                    }
                    map
                }
                _ => BTreeMap::new(),
            };
            for source in args.iter().skip(1) {
                if let QmlValue::Map(map) = source {
                    for (key, value) in map {
                        result.insert(key.clone(), value.clone());
                    }
                } else if let QmlValue::Array(values) = source {
                    for (index, value) in values.iter().enumerate() {
                        result.insert(index.to_string(), value.clone());
                    }
                }
            }
            QmlValue::Map(result)
        }
        "freeze" | "seal" | "preventExtensions" => {
            args.first().cloned().unwrap_or(QmlValue::Undefined)
        }
        "create" => QmlValue::Map(BTreeMap::new()),
        "is" => {
            let left = args.first().cloned().unwrap_or(QmlValue::Undefined);
            let right = args.get(1).cloned().unwrap_or(QmlValue::Undefined);
            let both_nan = matches!(
                (&left, &right),
                (QmlValue::Number(a), QmlValue::Number(b)) if a.is_nan() && b.is_nan()
            );
            QmlValue::Bool(both_nan || left.strict_eq(&right))
        }
        "hasOwn" => {
            let object = args.first().cloned().unwrap_or(QmlValue::Undefined);
            let key = args.get(1).map(QmlValue::to_js_string).unwrap_or_default();
            let found = match object {
                QmlValue::Map(map) => map.contains_key(&key),
                QmlValue::Array(values) => key
                    .parse::<usize>()
                    .is_ok_and(|index| index < values.len()),
                _ => false,
            };
            QmlValue::Bool(found)
        }
        "defineProperty" => {
            let mut target = match args.first() {
                Some(QmlValue::Map(map)) => map.clone(),
                _ => BTreeMap::new(),
            };
            let key = args.get(1).map(QmlValue::to_js_string).unwrap_or_default();
            let descriptor = args.get(2).cloned().unwrap_or(QmlValue::Undefined);
            let value = match descriptor {
                QmlValue::Map(map) => map
                    .get("value")
                    .cloned()
                    .unwrap_or(QmlValue::Undefined),
                other => other,
            };
            target.insert(key, value);
            QmlValue::Map(target)
        }
        other => {
            return Err(JsError::new(format!(
                "Object.{other} is not supported by MiniJs"
            )))
        }
    };
    Ok(value)
}

fn call_array_static(property: &str, args: &[QmlValue]) -> Option<QmlValue> {
    match property {
        "isArray" => Some(QmlValue::Bool(matches!(
            args.first(),
            Some(QmlValue::Array(_))
        ))),
        "from" => {
            let values = match args.first() {
                Some(QmlValue::Array(values)) => values.clone(),
                Some(QmlValue::String(text)) => text
                    .chars()
                    .map(|ch| QmlValue::String(ch.to_string()))
                    .collect(),
                Some(QmlValue::Map(map)) => map.values().cloned().collect(),
                _ => Vec::new(),
            };
            Some(QmlValue::Array(values))
        }
        "of" => Some(QmlValue::Array(args.to_vec())),
        _ => None,
    }
}

fn call_builtin_value(kind: &str, args: &[QmlValue]) -> Result<QmlValue, JsError> {
    match kind {
        "hasOwnProperty" => {
            let key = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            Ok(QmlValue::Bool(key == "length"))
        }
        "toString" => Ok(QmlValue::String("[object Object]".into())),
        "function" | "noop" => Ok(QmlValue::Undefined),
        other => Err(JsError::new(format!(
            "built-in function {other} is not callable in this context"
        ))),
    }
}

fn next_pseudo_random() -> f64 {
    static STATE: AtomicU64 = AtomicU64::new(0x9E3779B97F4A7C15);
    let mut x = STATE.load(Ordering::Relaxed);
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    STATE.store(x, Ordering::Relaxed);
    ((x >> 11) as f64) / ((1u64 << 53) as f64)
}

fn call_string_method(
    value: &str,
    method: &str,
    args: &[QmlValue],
    cache: &Rc<RefCell<FastMap<(String, String), Option<Rc<RustRegex>>>>>,
) -> Result<QmlValue, JsError> {
    let chars = || value.chars().collect::<Vec<char>>();
    let arg_str = |index: usize| -> std::borrow::Cow<'_, str> {
        match args.get(index) {
            Some(QmlValue::String(text)) => std::borrow::Cow::Borrowed(text.as_str()),
            Some(value) => std::borrow::Cow::Owned(value.to_js_string()),
            None => std::borrow::Cow::Borrowed("undefined"),
        }
    };
    let result = match method {
        "trim" => QmlValue::String(value.trim().to_string()),
        "trimStart" => QmlValue::String(value.trim_start().to_string()),
        "trimEnd" => QmlValue::String(value.trim_end().to_string()),
        "toLowerCase" => QmlValue::String(value.to_lowercase()),
        "toUpperCase" => QmlValue::String(value.to_uppercase()),
        "includes" => QmlValue::Bool(value.contains(arg_str(0).as_ref())),
        "startsWith" => QmlValue::Bool(value.starts_with(arg_str(0).as_ref())),
        "endsWith" => QmlValue::Bool(value.ends_with(arg_str(0).as_ref())),
        "indexOf" => {
            let needle = arg_str(0).into_owned();
            let from = args
                .get(1)
                .and_then(QmlValue::as_f64)
                .map(|v| v.max(0.0) as usize)
                .unwrap_or(0);
            if from == 0 {
                match value.find(needle.as_str()) {
                    Some(byte_index) => {
                        QmlValue::Number(value[..byte_index].chars().count() as f64)
                    }
                    None => QmlValue::Number(-1.0),
                }
            } else {
                let chars = chars();
                if from >= chars.len() {
                    QmlValue::Number(-1.0)
                } else {
                    let hay: String = chars.iter().skip(from).collect();
                    match hay.find(needle.as_str()) {
                        Some(byte_index) => {
                            let char_index = hay[..byte_index].chars().count() + from;
                            QmlValue::Number(char_index as f64)
                        }
                        None => QmlValue::Number(-1.0),
                    }
                }
            }
        }
        "lastIndexOf" => {
            let needle = arg_str(0).into_owned();
            match value.rfind(needle.as_str()) {
                Some(byte_index) => {
                    QmlValue::Number(value[..byte_index].chars().count() as f64)
                }
                None => QmlValue::Number(-1.0),
            }
        }
        "slice" | "substring" => {
            let chars = chars();
            let len = chars.len() as i64;
            let normalize = |raw: i64, allow_negative: bool| -> usize {
                let mut index = raw;
                if allow_negative && index < 0 {
                    index = (len + index).max(0);
                }
                index.clamp(0, len) as usize
            };
            let start_raw = args
                .first()
                .and_then(QmlValue::as_f64)
                .map(|v| v.trunc() as i64)
                .unwrap_or(0);
            let end_raw = args
                .get(1)
                .and_then(QmlValue::as_f64)
                .map(|v| v.trunc() as i64)
                .unwrap_or(len);
            let allow_negative = method == "slice";
            let start = normalize(start_raw, allow_negative);
            let end = normalize(end_raw, allow_negative);
            let (start, end) = if method == "substring" && start > end {
                (end, start)
            } else {
                (start, end)
            };
            let text: String = if start < end {
                chars[start..end].iter().collect()
            } else {
                String::new()
            };
            QmlValue::String(text)
        }
        "split" => {
            if let Some(QmlValue::Map(map)) = args.first() {
                if map.contains_key("__regex") {
                    if let Some(regex) = regex_from_qml(map, cache) {
                        QmlValue::Array(
                            regex
                                .split(value)
                                .map(|part| QmlValue::String(part.to_string()))
                                .collect(),
                        )
                    } else {
                        QmlValue::Array(vec![QmlValue::String(value.to_string())])
                    }
                } else {
                    QmlValue::Array(vec![QmlValue::String(value.to_string())])
                }
            } else if args.is_empty() || matches!(args.first(), Some(QmlValue::Undefined)) {
                QmlValue::Array(vec![QmlValue::String(value.to_string())])
            } else {
                let separator = arg_str(0);
                if separator.is_empty() {
                    QmlValue::Array(
                        value
                            .chars()
                            .map(|ch| QmlValue::String(ch.to_string()))
                            .collect(),
                    )
                } else {
                    QmlValue::Array(
                        value
                            .split(separator.as_ref() as &str)
                            .map(|part| QmlValue::String(part.to_string()))
                            .collect(),
                    )
                }
            }
        }
        "charAt" => {
            let chars = chars();
            let index = args
                .first()
                .and_then(QmlValue::as_f64)
                .map(|v| v.trunc() as i64)
                .unwrap_or(0);
            let text = if index >= 0 {
                chars
                    .get(index as usize)
                    .map(|ch| ch.to_string())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            QmlValue::String(text)
        }
        "charCodeAt" => {
            let chars = chars();
            let index = args
                .first()
                .and_then(QmlValue::as_f64)
                .map(|v| v.trunc() as i64)
                .unwrap_or(0);
            let code = if index >= 0 {
                chars
                    .get(index as usize)
                    .map(|ch| *ch as u32 as f64)
                    .unwrap_or(f64::NAN)
            } else {
                f64::NAN
            };
            QmlValue::Number(code)
        }
        "toString" | "valueOf" => QmlValue::String(value.to_string()),
        "concat" => {
            let mut text = value.to_string();
            for arg in args {
                text.push_str(&arg.to_js_string());
            }
            QmlValue::String(text)
        }
        "repeat" => {
            let count = args
                .first()
                .and_then(QmlValue::as_f64)
                .map(|v| v.max(0.0).trunc() as usize)
                .unwrap_or(0);
            QmlValue::String(value.repeat(count.min(10_000)))
        }
        "replace" | "replaceAll" => {
            let replacement = arg_str(1).into_owned();
            if let Some(QmlValue::Map(map)) = args.first() {
                if map.contains_key("__regex") {
                    if let Some(regex) = regex_from_qml(map, cache) {
                        let global = method == "replaceAll"
                            || map
                                .get("__flags")
                                .map(|flags| flags.to_js_string().contains('g'))
                                .unwrap_or(false);
                        if global {
                            let result = regex
                                .replace_all(value, |caps: &regex::Captures<'_>| {
                                    expand_replacement(&replacement, caps)
                                })
                                .into_owned();
                            return Ok(QmlValue::String(result));
                        }
                        let result = regex
                            .replace(value, |caps: &regex::Captures<'_>| {
                                expand_replacement(&replacement, caps)
                            })
                            .into_owned();
                        return Ok(QmlValue::String(result));
                    }
                }
            }
            let search = arg_str(0).into_owned();
            if method == "replaceAll" {
                QmlValue::String(value.replace(&search, &replacement))
            } else {
                QmlValue::String(value.replacen(&search, &replacement, 1))
            }
        }
        "match" => {
            if let Some(QmlValue::Map(map)) = args.first() {
                if let Some(regex) = regex_from_qml(map, cache) {
                    if let Some(caps) = regex.captures(value) {
                        QmlValue::Array(
                            caps.iter()
                                .map(|m| {
                                    QmlValue::String(
                                        m.map(|m| m.as_str().to_string()).unwrap_or_default(),
                                    )
                                })
                                .collect(),
                        )
                    } else {
                        QmlValue::Null
                    }
                } else {
                    QmlValue::Null
                }
            } else {
                let needle = arg_str(0).into_owned();
                if value.find(&needle).is_some() {
                    QmlValue::Array(vec![QmlValue::String(needle)])
                } else {
                    QmlValue::Null
                }
            }
        }
        "search" => {
            if let Some(QmlValue::Map(map)) = args.first() {
                if let Some(regex) = regex_from_qml(map, cache) {
                    if let Some(m) = regex.find(value) {
                        let idx = value[..m.start()].chars().count() as f64;
                        QmlValue::Number(idx)
                    } else {
                        QmlValue::Number(-1.0)
                    }
                } else {
                    QmlValue::Number(-1.0)
                }
            } else {
                let needle = arg_str(0).into_owned();
                QmlValue::Number(
                    value
                        .find(&needle)
                        .map(|index| value[..index].chars().count() as f64)
                        .unwrap_or(-1.0),
                )
            }
        }
        "padStart" | "padEnd" => {
            let width = args
                .first()
                .and_then(QmlValue::as_f64)
                .map(|v| v.max(0.0) as usize)
                .unwrap_or(0);
            let fill = if args.len() > 1 {
                arg_str(1).into_owned()
            } else {
                " ".to_string()
            };
            let len = value.chars().count();
            if len >= width || fill.is_empty() {
                QmlValue::String(value.to_string())
            } else {
                let needed = width - len;
                let padding: String = fill.chars().cycle().take(needed).collect();
                if method == "padStart" {
                    QmlValue::String(format!("{padding}{value}"))
                } else {
                    QmlValue::String(format!("{value}{padding}"))
                }
            }
        }
        "localeCompare" => {
            let other = arg_str(0);
            let ordering = value.cmp(other.as_ref());
            QmlValue::Number(match ordering {
                std::cmp::Ordering::Less => -1.0,
                std::cmp::Ordering::Equal => 0.0,
                std::cmp::Ordering::Greater => 1.0,
            })
        }
        "substr" => {
            let chars = chars();
            let len = chars.len() as i64;
            let mut start = args
                .first()
                .and_then(QmlValue::as_f64)
                .map(|v| v.trunc() as i64)
                .unwrap_or(0);
            if start < 0 {
                start = (len + start).max(0);
            }
            start = start.clamp(0, len);
            let count = args
                .get(1)
                .and_then(QmlValue::as_f64)
                .map(|v| v.trunc().max(0.0) as usize)
                .unwrap_or((len - start) as usize);
            let end = (start as usize + count).min(chars.len());
            QmlValue::String(chars[start as usize..end].iter().collect())
        }
        "trimLeft" => QmlValue::String(value.trim_start().to_string()),
        "trimRight" => QmlValue::String(value.trim_end().to_string()),
        "at" => {
            let chars = chars();
            let len = chars.len() as i64;
            let index = args
                .first()
                .and_then(QmlValue::as_f64)
                .map(|v| v.trunc() as i64)
                .unwrap_or(0);
            let index = if index < 0 { len + index } else { index };
            if index >= 0 && index < len {
                QmlValue::String(chars[index as usize].to_string())
            } else {
                QmlValue::Undefined
            }
        }
        other => {
            return Err(JsError::new(format!(
                "String.{other} is not supported by MiniJs"
            )));
        }
    };
    Ok(result)
}

fn mutate_array_in_place(
    values: &mut Vec<QmlValue>,
    method: &str,
    args: &[QmlValue],
) -> Result<QmlValue, JsError> {
    match method {
        "push" => {
            values.extend(args.iter().cloned());
            Ok(QmlValue::Number(values.len() as f64))
        }
        "pop" => Ok(values.pop().unwrap_or(QmlValue::Undefined)),
        "shift" => {
            if values.is_empty() {
                Ok(QmlValue::Undefined)
            } else {
                Ok(values.remove(0))
            }
        }
        "unshift" => {
            for (index, arg) in args.iter().enumerate() {
                values.insert(index, arg.clone());
            }
            Ok(QmlValue::Number(values.len() as f64))
        }
        "splice" => {
            let len = values.len() as i64;
            let start_raw = args
                .first()
                .and_then(QmlValue::as_f64)
                .map(|v| v.trunc() as i64)
                .unwrap_or(0);
            let start = if start_raw < 0 {
                (len + start_raw).max(0) as usize
            } else {
                start_raw.min(len).max(0) as usize
            };
            let delete_count = if args.len() >= 2 {
                args.get(1)
                    .and_then(QmlValue::as_f64)
                    .map(|v| v.trunc().max(0.0) as usize)
                    .unwrap_or(0)
            } else {
                values.len().saturating_sub(start)
            };
            let end = (start + delete_count).min(values.len());
            let removed: Vec<QmlValue> = values.drain(start..end).collect();
            for (offset, item) in args.iter().skip(2).cloned().enumerate() {
                values.insert(start + offset, item);
            }
            Ok(QmlValue::Array(removed))
        }
        "reverse" => {
            values.reverse();
            Ok(QmlValue::Array(values.clone()))
        }
        "sort" => {
            // Default lexicographic sort; comparator callbacks are handled in
            // call_array_method when possible.
            values.sort_by(|a, b| a.to_js_string().cmp(&b.to_js_string()));
            Ok(QmlValue::Array(values.clone()))
        }
        other => Err(JsError::new(format!(
            "Array.{other} is not supported by MiniJs"
        ))),
    }
}

fn flatten_array(values: &[QmlValue], depth: usize) -> Vec<QmlValue> {
    let mut out = Vec::new();
    for value in values {
        if depth > 0 {
            if let QmlValue::Array(inner) = value {
                out.extend(flatten_array(inner, depth - 1));
                continue;
            }
        }
        out.push(value.clone());
    }
    out
}

fn call_array_method(
    values: &[QmlValue],
    method: &str,
    args: &[QmlValue],
) -> Result<QmlValue, JsError> {
    let result = match method {
        "join" => {
            let separator = match args.first() {
                Some(QmlValue::Undefined) | None => ",".to_string(),
                Some(value) => value.to_js_string(),
            };
            let joined = values
                .iter()
                .map(|value| match value {
                    QmlValue::Null | QmlValue::Undefined => String::new(),
                    other => other.to_js_string(),
                })
                .collect::<Vec<_>>()
                .join(&separator);
            QmlValue::String(joined)
        }
        "indexOf" => {
            let needle = args.first().cloned().unwrap_or(QmlValue::Undefined);
            let position = values
                .iter()
                .position(|value| value.strict_eq(&needle))
                .map(|index| index as f64)
                .unwrap_or(-1.0);
            QmlValue::Number(position)
        }
        "includes" => {
            let needle = args.first().cloned().unwrap_or(QmlValue::Undefined);
            QmlValue::Bool(values.iter().any(|value| value.strict_eq(&needle)))
        }
        "slice" => {
            let len = values.len() as i64;
            let normalize = |raw: i64| -> usize {
                let mut index = raw;
                if index < 0 {
                    index = (len + index).max(0);
                }
                index.clamp(0, len) as usize
            };
            let start = normalize(
                args.first()
                    .and_then(QmlValue::as_f64)
                    .map(|v| v.trunc() as i64)
                    .unwrap_or(0),
            );
            let end = normalize(
                args.get(1)
                    .and_then(QmlValue::as_f64)
                    .map(|v| v.trunc() as i64)
                    .unwrap_or(len),
            );
            if start < end {
                QmlValue::Array(values[start..end].to_vec())
            } else {
                QmlValue::Array(Vec::new())
            }
        }
        "concat" => {
            let mut out = values.to_vec();
            for arg in args {
                match arg {
                    QmlValue::Array(inner) => out.extend(inner.iter().cloned()),
                    other => out.push(other.clone()),
                }
            }
            QmlValue::Array(out)
        }
        "at" => {
            let len = values.len() as i64;
            let index = args
                .first()
                .and_then(QmlValue::as_f64)
                .map(|v| v.trunc() as i64)
                .unwrap_or(0);
            let index = if index < 0 { len + index } else { index };
            if index >= 0 && index < len {
                values[index as usize].clone()
            } else {
                QmlValue::Undefined
            }
        }
        "toString" => QmlValue::String(
            values
                .iter()
                .map(|value| match value {
                    QmlValue::Null | QmlValue::Undefined => String::new(),
                    other => other.to_js_string(),
                })
                .collect::<Vec<_>>()
                .join(","),
        ),
        "fill" => {
            let fill = args.first().cloned().unwrap_or(QmlValue::Undefined);
            let len = values.len() as i64;
            let start = args
                .get(1)
                .and_then(QmlValue::as_f64)
                .map(|v| {
                    let mut i = v.trunc() as i64;
                    if i < 0 {
                        i = (len + i).max(0);
                    }
                    i.clamp(0, len) as usize
                })
                .unwrap_or(0);
            let end = args
                .get(2)
                .and_then(QmlValue::as_f64)
                .map(|v| {
                    let mut i = v.trunc() as i64;
                    if i < 0 {
                        i = (len + i).max(0);
                    }
                    i.clamp(0, len) as usize
                })
                .unwrap_or(values.len());
            let mut out = values.to_vec();
            for index in start..end.min(out.len()) {
                out[index] = fill.clone();
            }
            QmlValue::Array(out)
        }
        "flat" => {
            let depth = args
                .first()
                .and_then(QmlValue::as_f64)
                .map(|v| v.max(0.0) as usize)
                .unwrap_or(1);
            QmlValue::Array(flatten_array(values, depth))
        }
        "reverse" => {
            let mut out = values.to_vec();
            out.reverse();
            QmlValue::Array(out)
        }
        "sort" => {
            let mut out = values.to_vec();
            out.sort_by(|a, b| a.to_js_string().cmp(&b.to_js_string()));
            QmlValue::Array(out)
        }
        other => {
            return Err(JsError::new(format!(
                "Array.{other} is not supported by MiniJs"
            )));
        }
    };
    Ok(result)
}

fn call_number_method(value: f64, method: &str, args: &[QmlValue]) -> Result<QmlValue, JsError> {
    let result = match method {
        "toString" => QmlValue::String(QmlValue::Number(value).to_js_string()),
        "toFixed" => {
            let digits = args
                .first()
                .and_then(QmlValue::as_f64)
                .map(|v| v.clamp(0.0, 20.0) as usize)
                .unwrap_or(0);
            QmlValue::String(format!("{value:.digits$}"))
        }
        "valueOf" => QmlValue::Number(value),
        other => {
            return Err(JsError::new(format!(
                "Number.{other} is not supported by MiniJs"
            )));
        }
    };
    Ok(result)
}

fn call_bool_method(value: bool, method: &str, _args: &[QmlValue]) -> Result<QmlValue, JsError> {
    match method {
        "toString" => Ok(QmlValue::String(if value { "true" } else { "false" }.to_string())),
        "valueOf" => Ok(QmlValue::Bool(value)),
        other => Err(JsError::new(format!(
            "Boolean.{other} is not supported by MiniJs"
        ))),
    }
}

fn hex_nibble(ch: char) -> Option<u8> {
    ch.to_digit(16).map(|value| value as u8)
}

fn parse_qml_color(input: &str) -> Option<(f64, f64, f64, f64)> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(hex) = lower.strip_prefix('#') {
        let digits = hex.as_bytes();
        let byte = |index: usize| -> Option<u8> {
            let high = hex_nibble(digits[index] as char)?;
            let low = hex_nibble(digits[index + 1] as char)?;
            Some(high * 16 + low)
        };
        let nibble = |index: usize| -> Option<f64> {
            hex_nibble(digits[index] as char).map(|value| (value * 17) as f64 / 255.0)
        };
        return match digits.len() {
            3 => Some((nibble(0)?, nibble(1)?, nibble(2)?, 1.0)),
            4 => Some((nibble(1)?, nibble(2)?, nibble(3)?, nibble(0)?)),
            6 => Some((
                byte(0)? as f64 / 255.0,
                byte(2)? as f64 / 255.0,
                byte(4)? as f64 / 255.0,
                1.0,
            )),
            8 => Some((
                byte(2)? as f64 / 255.0,
                byte(4)? as f64 / 255.0,
                byte(6)? as f64 / 255.0,
                byte(0)? as f64 / 255.0,
            )),
            _ => None,
        };
    }
    if lower.starts_with("rgb(") || lower.starts_with("rgba(") {
        let open = lower.find('(')?;
        let close = lower.rfind(')')?;
        if close != lower.len() - 1 || close <= open {
            return None;
        }
        let inner = &lower[open + 1..close];
        let tokens: Vec<&str> = inner
            .split(|ch: char| ch == ',' || ch == '/' || ch.is_whitespace())
            .filter(|token| !token.is_empty())
            .collect();
        if tokens.len() != 3 && tokens.len() != 4 {
            return None;
        }
        let channel = |token: &str| -> Option<f64> {
            if let Some(percent) = token.strip_suffix('%') {
                Some((percent.parse::<f64>().ok()? / 100.0).clamp(0.0, 1.0))
            } else {
                Some((token.parse::<f64>().ok()? / 255.0).clamp(0.0, 1.0))
            }
        };
        let alpha = |token: &str| -> Option<f64> {
            if let Some(percent) = token.strip_suffix('%') {
                Some((percent.parse::<f64>().ok()? / 100.0).clamp(0.0, 1.0))
            } else {
                let value = token.parse::<f64>().ok()?;
                if value > 1.0 {
                    Some((value / 255.0).clamp(0.0, 1.0))
                } else {
                    Some(value.clamp(0.0, 1.0))
                }
            }
        };
        let r = channel(tokens[0])?;
        let g = channel(tokens[1])?;
        let b = channel(tokens[2])?;
        let a = if tokens.len() == 4 {
            alpha(tokens[3])?
        } else {
            1.0
        };
        return Some((r, g, b, a));
    }
    let named: (u32, u32, u32, u32) = match lower.as_str() {
        "transparent" => (0, 0, 0, 0),
        "black" => (0, 0, 0, 255),
        "white" => (255, 255, 255, 255),
        "red" => (255, 0, 0, 255),
        "green" => (0, 128, 0, 255),
        "lime" => (0, 255, 0, 255),
        "blue" => (0, 0, 255, 255),
        "yellow" => (255, 255, 0, 255),
        "cyan" | "aqua" => (0, 255, 255, 255),
        "magenta" | "fuchsia" => (255, 0, 255, 255),
        "gray" | "grey" => (128, 128, 128, 255),
        "silver" => (192, 192, 192, 255),
        "maroon" => (128, 0, 0, 255),
        "olive" => (128, 128, 0, 255),
        "navy" => (0, 0, 128, 255),
        "purple" => (128, 0, 128, 255),
        "teal" => (0, 128, 128, 255),
        "orange" => (255, 165, 0, 255),
        "pink" => (255, 192, 203, 255),
        "brown" => (165, 42, 42, 255),
        "gold" => (255, 215, 0, 255),
        "darkgray" | "darkgrey" => (169, 169, 169, 255),
        "lightgray" | "lightgrey" => (211, 211, 211, 255),
        "darkred" => (139, 0, 0, 255),
        "darkgreen" => (0, 100, 0, 255),
        "darkblue" => (0, 0, 139, 255),
        "darkcyan" => (0, 139, 139, 255),
        "darkmagenta" => (139, 0, 139, 255),
        "darkyellow" => (128, 128, 0, 255),
        "lightblue" => (173, 216, 230, 255),
        "lightgreen" => (144, 238, 144, 255),
        _ => return None,
    };
    Some((
        named.0 as f64 / 255.0,
        named.1 as f64 / 255.0,
        named.2 as f64 / 255.0,
        named.3 as f64 / 255.0,
    ))
}

struct JsonReader {
    chars: Vec<char>,
    pos: usize,
}

impl JsonReader {
    fn new(text: &str) -> Self {
        Self {
            chars: text.chars().collect(),
            pos: 0,
        }
    }

    fn error<T>(&self, message: impl Into<String>) -> Result<T, JsError> {
        Err(JsError::new(format!(
            "JSON.parse: {} at position {}",
            message.into(),
            self.pos
        )))
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.chars.get(self.pos).copied() {
            if ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Result<QmlValue, JsError> {
        self.skip_ws();
        match self.peek() {
            Some('{') => self.parse_object(),
            Some('[') => self.parse_array(),
            Some('"') => Ok(QmlValue::String(self.parse_string()?)),
            Some('t') => {
                self.expect_literal("true")?;
                Ok(QmlValue::Bool(true))
            }
            Some('f') => {
                self.expect_literal("false")?;
                Ok(QmlValue::Bool(false))
            }
            Some('n') => {
                self.expect_literal("null")?;
                Ok(QmlValue::Null)
            }
            Some(ch) if ch == '-' || ch.is_ascii_digit() => self.parse_number(),
            Some(ch) => self.error(format!("unexpected character '{ch}'")),
            None => self.error("unexpected end of input"),
        }
    }

    fn expect_literal(&mut self, literal: &str) -> Result<(), JsError> {
        for expected in literal.chars() {
            if self.peek() != Some(expected) {
                return self.error(format!("expected '{literal}'"));
            }
            self.pos += 1;
        }
        Ok(())
    }

    fn parse_object(&mut self) -> Result<QmlValue, JsError> {
        self.pos += 1;
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some('}') {
            self.pos += 1;
            return Ok(QmlValue::Map(map));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some('"') {
                return self.error("expected string key");
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(':') {
                return self.error("expected ':' after object key");
            }
            self.pos += 1;
            let value = self.parse_value()?;
            map.insert(key, value);
            self.skip_ws();
            match self.peek() {
                Some(',') => {
                    self.pos += 1;
                }
                Some('}') => {
                    self.pos += 1;
                    return Ok(QmlValue::Map(map));
                }
                Some(ch) => return self.error(format!("unexpected character '{ch}' in object")),
                None => return self.error("unterminated object"),
            }
        }
    }

    fn parse_array(&mut self) -> Result<QmlValue, JsError> {
        self.pos += 1;
        let mut values = Vec::new();
        self.skip_ws();
        if self.peek() == Some(']') {
            self.pos += 1;
            return Ok(QmlValue::Array(values));
        }
        loop {
            values.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(',') => {
                    self.pos += 1;
                }
                Some(']') => {
                    self.pos += 1;
                    return Ok(QmlValue::Array(values));
                }
                Some(ch) => return self.error(format!("unexpected character '{ch}' in array")),
                None => return self.error("unterminated array"),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, JsError> {
        self.pos += 1;
        let mut out = String::new();
        loop {
            let Some(ch) = self.peek() else {
                return self.error("unterminated string");
            };
            self.pos += 1;
            match ch {
                '"' => return Ok(out),
                '\\' => {
                    let Some(esc) = self.peek() else {
                        return self.error("unterminated escape sequence");
                    };
                    self.pos += 1;
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{0008}'),
                        'f' => out.push('\u{000c}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                if self.peek() != Some('\\') {
                                    return self.error("unpaired high surrogate");
                                }
                                self.pos += 1;
                                if self.peek() != Some('u') {
                                    return self.error("unpaired high surrogate");
                                }
                                self.pos += 1;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return self.error("invalid low surrogate");
                                }
                                let combined =
                                    0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                                let Some(decoded) = char::from_u32(combined) else {
                                    return self.error("invalid unicode escape");
                                };
                                out.push(decoded);
                            } else if (0xDC00..=0xDFFF).contains(&code) {
                                return self.error("unpaired low surrogate");
                            } else {
                                let Some(decoded) = char::from_u32(code) else {
                                    return self.error("invalid unicode escape");
                                };
                                out.push(decoded);
                            }
                        }
                        other => {
                            return self.error(format!("invalid escape sequence '\\{other}'"));
                        }
                    }
                }
                ch if (ch as u32) < 0x20 => {
                    return self.error("unescaped control character in string");
                }
                other => out.push(other),
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u32, JsError> {
        let mut value = 0u32;
        for _ in 0..4 {
            let Some(ch) = self.peek() else {
                return self.error("incomplete unicode escape");
            };
            let Some(digit) = hex_nibble(ch) else {
                return self.error("invalid unicode escape");
            };
            self.pos += 1;
            value = (value << 4) | digit as u32;
        }
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<QmlValue, JsError> {
        let start = self.pos;
        if self.peek() == Some('-') {
            self.pos += 1;
        }
        match self.peek() {
            Some('0') => {
                self.pos += 1;
                if self.peek().is_some_and(|ch| ch.is_ascii_digit()) {
                    return self.error("leading zeros are not allowed");
                }
            }
            Some(ch) if ch.is_ascii_digit() => {
                while self.peek().is_some_and(|ch| ch.is_ascii_digit()) {
                    self.pos += 1;
                }
            }
            _ => return self.error("invalid number"),
        }
        if self.peek() == Some('.') {
            self.pos += 1;
            if !self.peek().is_some_and(|ch| ch.is_ascii_digit()) {
                return self.error("expected digit after decimal point");
            }
            while self.peek().is_some_and(|ch| ch.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some('e') | Some('E')) {
            self.pos += 1;
            if matches!(self.peek(), Some('+') | Some('-')) {
                self.pos += 1;
            }
            if !self.peek().is_some_and(|ch| ch.is_ascii_digit()) {
                return self.error("expected exponent digits");
            }
            while self.peek().is_some_and(|ch| ch.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        let value = text
            .parse::<f64>()
            .map_err(|_| JsError::new(format!("JSON.parse: invalid number '{text}'")))?;
        Ok(QmlValue::Number(value))
    }
}

fn json_parse(text: &str) -> Result<QmlValue, JsError> {
    let mut reader = JsonReader::new(text);
    let value = reader.parse_value()?;
    reader.skip_ws();
    if reader.pos != reader.chars.len() {
        return reader.error("unexpected trailing characters");
    }
    Ok(value)
}

fn json_stringify(value: &QmlValue) -> String {
    match value {
        QmlValue::Undefined => "undefined".to_string(),
        QmlValue::Null => "null".to_string(),
        QmlValue::Bool(value) => value.to_string(),
        QmlValue::Number(value) => QmlValue::Number(*value).to_js_string(),
        QmlValue::String(value) => {
            let escaped = value
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', "\\n")
                .replace('\r', "\\r")
                .replace('\t', "\\t");
            format!("\"{escaped}\"")
        }
        QmlValue::Array(values) => {
            let inner = values
                .iter()
                .map(|item| match item {
                    QmlValue::Undefined | QmlValue::Function(_) => "null".to_string(),
                    other => json_stringify(other),
                })
                .collect::<Vec<_>>()
                .join(",");
            format!("[{inner}]")
        }
        QmlValue::Map(map) => {
            let inner = map
                .iter()
                .filter(|(_, value)| !matches!(value, QmlValue::Undefined | QmlValue::Function(_)))
                .map(|(key, value)| {
                    format!("\"{}\":{}", key.replace('"', "\\\""), json_stringify(value))
                })
                .collect::<Vec<_>>()
                .join(",");
            format!("{{{inner}}}")
        }
        QmlValue::Object(_) => "{}".to_string(),
        QmlValue::Function(_) => "undefined".to_string(),
    }
}

// Keep ObjectId referenced in this module for FunctionInfo re-exports and
// future native method signatures.
#[allow(dead_code)]
fn _object_id_marker() -> Option<ObjectId> {
    None
}
