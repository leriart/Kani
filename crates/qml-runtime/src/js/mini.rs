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
use crate::js::regex::Regex as CustomRegex;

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
enum TemplateChunk {
    Text(String),
    Expr(String),
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Number(f64),
    Str(String),
    Template(Vec<TemplateChunk>, Vec<String>),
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
                | "<" | ">" | "<=" | ">=" | "<<" | ">>" | ">>>" | "&" | "|" | "^" | "~"
                | "=>" | "+=" | "-=" | "*=" | "/=" | "%=" | "^=" | "&=" | "|=" | "**"
        ),
        Some(Tok::Ident(name)) => matches!(
            name.as_str(),
            "return" | "typeof" | "case" | "delete" | "in" | "of" | "new" | "void"
                | "instanceof" | "else" | "do"
        ),
        _ => false,
    }
}

fn decode_js_escape(chars: &[char], i: &mut usize, line: &mut usize) -> char {
    // `i` points at the backslash.
    *i += 1;
    if *i >= chars.len() {
        return '\\';
    }
    let esc = chars[*i];
    *i += 1;
    match esc {
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        'b' => '\u{0008}',
        'f' => '\u{000c}',
        'v' => '\u{000b}',
        '0' => '\0',
        '\\' => '\\',
        '\'' => '\'',
        '"' => '"',
        '`' => '`',
        '\n' => {
            *line += 1;
            '\0'
        }
        '\r' => {
            if chars.get(*i) == Some(&'\n') {
                *i += 1;
            }
            *line += 1;
            '\0'
        }
        'u' => {
            if chars.get(*i) == Some(&'{') {
                *i += 1;
                let mut hex = String::new();
                while *i < chars.len() && chars[*i] != '}' {
                    hex.push(chars[*i]);
                    *i += 1;
                }
                if chars.get(*i) == Some(&'}') {
                    *i += 1;
                }
                u32::from_str_radix(&hex, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .unwrap_or('\u{fffd}')
            } else if *i + 4 <= chars.len() {
                let hex: String = chars[*i..*i + 4].iter().collect();
                if let Ok(code) = u32::from_str_radix(&hex, 16) {
                    *i += 4;
                    if (0xD800..=0xDBFF).contains(&code)
                        && *i + 6 <= chars.len()
                        && chars[*i] == '\\'
                        && chars[*i + 1] == 'u'
                    {
                        let low_hex: String = chars[*i + 2..*i + 6].iter().collect();
                        if let Ok(low) = u32::from_str_radix(&low_hex, 16) {
                            if (0xDC00..=0xDFFF).contains(&low) {
                                let combined =
                                    0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                                *i += 6;
                                return char::from_u32(combined).unwrap_or('\u{fffd}');
                            }
                        }
                    }
                    char::from_u32(code).unwrap_or('\u{fffd}')
                } else {
                    'u'
                }
            } else {
                'u'
            }
        }
        'x' => {
            if *i + 2 <= chars.len() {
                let hex: String = chars[*i..*i + 2].iter().collect();
                if let Ok(code) = u32::from_str_radix(&hex, 16) {
                    *i += 2;
                    char::from_u32(code).unwrap_or('\u{fffd}')
                } else {
                    'x'
                }
            } else {
                'x'
            }
        }
        other => other,
    }
}

fn scan_raw_template(chars: &[char], i: &mut usize, line: &mut usize) -> Result<String, JsError> {
    // `*i` points at the opening backtick.
    let start_line = *line;
    let mut raw = String::new();
    raw.push('`');
    *i += 1;
    while *i < chars.len() {
        let ch = chars[*i];
        if ch == '`' {
            *i += 1;
            raw.push('`');
            return Ok(raw);
        }
        if ch == '\\' {
            raw.push('\\');
            *i += 1;
            if *i < chars.len() {
                let esc = chars[*i];
                if esc == '\n' {
                    *line += 1;
                }
                raw.push(esc);
                *i += 1;
            }
            continue;
        }
        if ch == '$' && chars.get(*i + 1) == Some(&'{') {
            raw.push_str("${");
            *i += 2;
            let expr = scan_raw_template_expr(chars, i, line)?;
            raw.push_str(&expr);
            raw.push('}');
            continue;
        }
        if ch == '\n' {
            *line += 1;
        }
        raw.push(ch);
        *i += 1;
    }
    Err(JsError::new("unterminated template literal").at_line(start_line))
}

fn scan_raw_template_expr(chars: &[char], i: &mut usize, line: &mut usize) -> Result<String, JsError> {
    let start_line = *line;
    let mut out = String::new();
    let mut depth = 1usize;
    while *i < chars.len() {
        let ch = chars[*i];
        if ch == '\'' || ch == '"' {
            let quote = ch;
            out.push(ch);
            *i += 1;
            while *i < chars.len() {
                let c = chars[*i];
                if c == '\\' {
                    out.push(c);
                    *i += 1;
                    if *i < chars.len() {
                        if chars[*i] == '\n' {
                            *line += 1;
                        }
                        out.push(chars[*i]);
                        *i += 1;
                    }
                    continue;
                }
                if c == '\n' {
                    *line += 1;
                }
                out.push(c);
                *i += 1;
                if c == quote {
                    break;
                }
            }
            continue;
        }
        if ch == '`' {
            let raw = scan_raw_template(chars, i, line)?;
            out.push_str(&raw);
            continue;
        }
        if ch == '/' && chars.get(*i + 1) == Some(&'/') {
            while *i < chars.len() && chars[*i] != '\n' {
                out.push(chars[*i]);
                *i += 1;
            }
            continue;
        }
        if ch == '/' && chars.get(*i + 1) == Some(&'*') {
            out.push_str("/*");
            *i += 2;
            while *i < chars.len() {
                if chars[*i] == '*' && chars.get(*i + 1) == Some(&'/') {
                    out.push_str("*/");
                    *i += 2;
                    break;
                }
                if chars[*i] == '\n' {
                    *line += 1;
                }
                out.push(chars[*i]);
                *i += 1;
            }
            continue;
        }
        if ch == '{' {
            depth += 1;
            out.push(ch);
            *i += 1;
            continue;
        }
        if ch == '}' {
            depth -= 1;
            if depth == 0 {
                *i += 1;
                return Ok(out);
            }
            out.push(ch);
            *i += 1;
            continue;
        }
        if ch == '\n' {
            *line += 1;
        }
        out.push(ch);
        *i += 1;
    }
    Err(JsError::new("unterminated template interpolation").at_line(start_line))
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
        if c == '.' {
            let rest: String = chars[i..chars.len().min(i + 8)].iter().collect();
            if rest.starts_with(".pragma") {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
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
                        'v' => value.push('\u{000b}'),
                        '0' => value.push('\0'),
                        '\\' => value.push('\\'),
                        '\'' => value.push('\''),
                        '"' => value.push('"'),
                        'u' => {
                            if i + 4 < chars.len() {
                                let hex: String = chars[i + 1..=i + 4].iter().collect();
                                if let Ok(code) = u32::from_str_radix(&hex, 16) {
                                    if (0xD800..=0xDBFF).contains(&code)
                                        && i + 10 < chars.len()
                                        && chars[i + 5] == '\\'
                                        && chars[i + 6] == 'u'
                                    {
                                        let low_hex: String = chars[i + 7..=i + 10].iter().collect();
                                        if let Ok(low) = u32::from_str_radix(&low_hex, 16) {
                                            if (0xDC00..=0xDFFF).contains(&low) {
                                                let combined = 0x10000
                                                    + ((code - 0xD800) << 10)
                                                    + (low - 0xDC00);
                                                if let Some(ch) = char::from_u32(combined) {
                                                    value.push(ch);
                                                }
                                                i += 10;
                                            } else {
                                                value.push('\u{fffd}');
                                                i += 4;
                                            }
                                        } else {
                                            value.push('u');
                                        }
                                    } else if let Some(ch) = char::from_u32(code) {
                                        value.push(ch);
                                        i += 4;
                                    } else {
                                        value.push('\u{fffd}');
                                        i += 4;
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
            let start_line = line;
            i += 1;
            let mut chunks: Vec<TemplateChunk> = Vec::new();
            let mut raw_segments: Vec<String> = Vec::new();
            let mut value = String::new();
            let mut seg_start = i;
            let mut closed = false;
            while i < chars.len() {
                let ch = chars[i];
                if ch == '`' {
                    raw_segments.push(chars[seg_start..i].iter().collect());
                    i += 1;
                    closed = true;
                    break;
                }
                if ch == '$' && i + 1 < chars.len() && chars[i + 1] == '{' {
                    chunks.push(TemplateChunk::Text(std::mem::take(&mut value)));
                    raw_segments.push(chars[seg_start..i].iter().collect());
                    i += 2;
                    let expr = scan_raw_template_expr(&chars, &mut i, &mut line)?;
                    chunks.push(TemplateChunk::Expr(expr));
                    seg_start = i;
                    continue;
                }
                if ch == '\n' {
                    line += 1;
                }
                if ch == '\\' {
                    let decoded = decode_js_escape(&chars, &mut i, &mut line);
                    if decoded != '\0' || chars.get(i.wrapping_sub(1)) == Some(&'0') {
                        value.push(decoded);
                    }
                    continue;
                }
                value.push(ch);
                i += 1;
            }
            if !closed {
                return Err(JsError::new("unterminated template literal").at_line(start_line));
            }
            chunks.push(TemplateChunk::Text(value));
            tokens.push(Token {
                tok: Tok::Template(chunks, raw_segments),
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
        let rest: String = chars[i..chars.len().min(i + 4)].iter().collect();
        let mut matched = None;
        for op in [
            ">>>=", "<<=", ">>=", "...", "===", "!==", "&&=", "||=", "??=", ">>>", "**=",
            "<<", ">>", "==", "!=", "<=", ">=", "&&", "||", "??", "++", "--", "+=", "-=",
            "*=", "/=", "%=", "^=", "&=", "|=", "=>", "?.", "**",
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
enum Pattern {
    Ident(String),
    Array {
        elements: Vec<Option<Pattern>>,
        rest: Option<Box<Pattern>>,
    },
    Object {
        props: Vec<ObjectPatternProp>,
        rest: Option<Box<Pattern>>,
    },
    Default {
        pattern: Box<Pattern>,
        default: Expr,
    },
    Target(Box<AssignTarget>),
}

#[derive(Debug, Clone)]
struct ObjectPatternProp {
    key: PropKey,
    pattern: Pattern,
}

#[derive(Debug, Clone)]
struct Param {
    pattern: Pattern,
    rest: bool,
}

#[derive(Debug, Clone)]
enum PropKey {
    Static(String),
    Computed(Box<Expr>),
}

#[derive(Debug, Clone)]
enum ObjectProp {
    Key(PropKey, Expr),
    Shorthand(String),
    Spread(Expr),
    Getter(PropKey, Rc<Vec<Stmt>>),
    Setter(PropKey, Vec<Param>, Rc<Vec<Stmt>>),
    Method(PropKey, Vec<Param>, Rc<Vec<Stmt>>),
}

#[derive(Debug, Clone)]
enum ClassMember {
    Constructor(Vec<Param>, Rc<Vec<Stmt>>),
    Method {
        key: PropKey,
        params: Vec<Param>,
        body: Rc<Vec<Stmt>>,
        is_static: bool,
    },
    Getter {
        key: PropKey,
        body: Rc<Vec<Stmt>>,
        is_static: bool,
    },
    Setter {
        key: PropKey,
        params: Vec<Param>,
        body: Rc<Vec<Stmt>>,
        is_static: bool,
    },
    Field {
        key: PropKey,
        value: Option<Expr>,
        is_static: bool,
    },
}

#[derive(Debug, Clone)]
enum TemplatePart {
    Text(String),
    Expr(Expr),
}

#[derive(Debug, Clone)]
enum Stmt {
    Empty,
    Block(Vec<Stmt>),
    VarDecl(Vec<(Pattern, Option<Expr>)>),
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
    DoWhile {
        body: Box<Stmt>,
        cond: Expr,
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
    Throw(Expr),
    FunctionDecl {
        name: String,
        params: Vec<Param>,
        body: Vec<Stmt>,
        generator: bool,
        is_async: bool,
    },
    ClassDecl {
        name: String,
        super_class: Option<Box<Expr>>,
        members: Rc<Vec<ClassMember>>,
    },
    Try {
        body: Box<Stmt>,
        param: Option<Pattern>,
        handler: Option<Box<Stmt>>,
        finalizer: Option<Box<Stmt>>,
    },
    ForIn {
        pattern: Pattern,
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
    Void,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    StrictEq,
    StrictNe,
    In,
    InstanceOf,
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
    Pow,
    BitXor,
    BitAnd,
    BitOr,
    Shl,
    Shr,
    UShr,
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
    Pattern(Box<Pattern>),
}

#[derive(Debug, Clone)]
enum Expr {
    Number(f64),
    String(String),
    Template(Vec<TemplatePart>),
    TaggedTemplate {
        tag: Box<Expr>,
        strings: Vec<String>,
        raw: Vec<String>,
        exprs: Vec<Expr>,
    },
    Bool(bool),
    Null,
    Undefined,
    Ident(String),
    Array(Vec<Expr>),
    Object(Vec<ObjectProp>),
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
    Yield {
        delegate: bool,
        value: Option<Box<Expr>>,
    },
    Await(Box<Expr>),
    FunctionExpr {
        params: Vec<Param>,
        body: Rc<Vec<Stmt>>,
        arrow: bool,
        generator: bool,
        is_async: bool,
        #[allow(dead_code)]
        name: Option<String>,
    },
    ClassExpr {
        name: Option<String>,
        super_class: Option<Box<Expr>>,
        members: Rc<Vec<ClassMember>>,
    },
    Spread(Box<Expr>),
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

    fn parse_property_key(&mut self) -> Result<PropKey, JsError> {
        if self.eat_punct("[") {
            let expr = self.parse_assignment()?;
            self.expect_punct("]")?;
            return Ok(PropKey::Computed(Box::new(expr)));
        }
        Ok(PropKey::Static(self.take_property_name()?))
    }

    fn parse_param_list(&mut self) -> Result<Vec<Param>, JsError> {
        if !self.eat_punct("(") {
            return Ok(Vec::new());
        }
        self.parse_params_contents()
    }

    fn parse_params_contents(&mut self) -> Result<Vec<Param>, JsError> {
        let mut params = Vec::new();
        if self.eat_punct(")") {
            return Ok(params);
        }
        loop {
            if self.at_eof() {
                return self.error("unterminated parameter list");
            }
            if self.eat_punct("...") {
                let pattern = self.parse_pattern()?;
                params.push(Param { pattern, rest: true });
                let _ = self.eat_punct(",");
                self.expect_punct(")")?;
                break;
            }
            let pattern = self.parse_pattern_with_default()?;
            params.push(Param {
                pattern,
                rest: false,
            });
            if self.eat_punct(")") {
                break;
            }
            if !self.eat_punct(",") {
                self.expect_punct(")")?;
                break;
            }
            if self.is_punct(")") {
                self.pos += 1;
                break;
            }
        }
        Ok(params)
    }

    fn parse_pattern(&mut self) -> Result<Pattern, JsError> {
        if self.eat_punct("[") {
            let mut elements = Vec::new();
            let mut rest = None;
            loop {
                if self.eat_punct("]") {
                    break;
                }
                if self.at_eof() {
                    return self.error("unterminated array pattern");
                }
                if self.eat_punct(",") {
                    elements.push(None);
                    continue;
                }
                if self.eat_punct("...") {
                    let target = self.parse_pattern()?;
                    rest = Some(Box::new(target));
                    let _ = self.eat_punct(",");
                    self.expect_punct("]")?;
                    break;
                }
                let element = self.parse_pattern_with_default()?;
                elements.push(Some(element));
                if self.eat_punct("]") {
                    break;
                }
                if !self.eat_punct(",") {
                    self.expect_punct("]")?;
                    break;
                }
            }
            return Ok(Pattern::Array { elements, rest });
        }
        if self.eat_punct("{") {
            let mut props = Vec::new();
            let mut rest = None;
            loop {
                if self.eat_punct("}") {
                    break;
                }
                if self.at_eof() {
                    return self.error("unterminated object pattern");
                }
                if self.eat_punct("...") {
                    let target = self.parse_pattern()?;
                    rest = Some(Box::new(target));
                    let _ = self.eat_punct(",");
                    self.expect_punct("}")?;
                    break;
                }
                let key = self.parse_property_key()?;
                let pattern = if self.eat_punct(":") {
                    self.parse_pattern_with_default()?
                } else if let PropKey::Static(name) = &key {
                    let ident = Pattern::Ident(name.clone());
                    if self.eat_punct("=") {
                        let default = self.parse_assignment()?;
                        Pattern::Default {
                            pattern: Box::new(ident),
                            default,
                        }
                    } else {
                        ident
                    }
                } else {
                    return self.error("computed property in pattern requires ':'");
                };
                props.push(ObjectPatternProp { key, pattern });
                if self.eat_punct("}") {
                    break;
                }
                if !self.eat_punct(",") {
                    self.expect_punct("}")?;
                    break;
                }
            }
            return Ok(Pattern::Object { props, rest });
        }
        let name = self.take_ident()?;
        Ok(Pattern::Ident(name))
    }

    fn parse_pattern_with_default(&mut self) -> Result<Pattern, JsError> {
        let pattern = self.parse_pattern()?;
        if self.eat_punct("=") {
            let default = self.parse_assignment()?;
            Ok(Pattern::Default {
                pattern: Box::new(pattern),
                default,
            })
        } else {
            Ok(pattern)
        }
    }

    fn parse_function_expr(
        &mut self,
        arrow: bool,
        name: Option<String>,
        generator: bool,
        is_async: bool,
    ) -> Result<Expr, JsError> {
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
            generator,
            is_async,
            name,
        })
    }

    fn parse_arrow_body(&mut self) -> Result<Vec<Stmt>, JsError> {
        if self.is_punct("{") {
            match self.parse_block()? {
                Stmt::Block(statements) => Ok(statements),
                _ => Ok(Vec::new()),
            }
        } else {
            Ok(vec![Stmt::Return(Some(self.parse_assignment()?))])
        }
    }

    fn parse_class_members(&mut self) -> Result<Vec<ClassMember>, JsError> {
        self.expect_punct("{")?;
        let mut members = Vec::new();
        loop {
            if self.eat_punct("}") {
                break;
            }
            if self.eat_punct(";") {
                continue;
            }
            if self.at_eof() {
                return self.error("unterminated class body");
            }
            let is_static = if self.is_ident("static")
                && !matches!(
                    self.tokens.get(self.pos + 1).map(|t| &t.tok),
                    Some(Tok::Punct(p)) if p == "(" || p == "=" || p == ";"
                ) {
                self.pos += 1;
                true
            } else {
                false
            };
            let is_get = self.is_ident("get")
                && !matches!(
                    self.tokens.get(self.pos + 1).map(|t| &t.tok),
                    Some(Tok::Punct(p)) if p == "(" || p == "=" || p == ";"
                );
            let is_set = self.is_ident("set")
                && !matches!(
                    self.tokens.get(self.pos + 1).map(|t| &t.tok),
                    Some(Tok::Punct(p)) if p == "(" || p == "=" || p == ";"
                );
            if is_get || is_set {
                self.pos += 1;
            }
            let key = self.parse_property_key()?;
            if is_get {
                let _ = self.parse_param_list()?;
                let body = match self.parse_block()? {
                    Stmt::Block(statements) => statements,
                    _ => Vec::new(),
                };
                members.push(ClassMember::Getter {
                    key,
                    body: Rc::new(body),
                    is_static,
                });
                continue;
            }
            if is_set {
                let params = self.parse_param_list()?;
                let body = match self.parse_block()? {
                    Stmt::Block(statements) => statements,
                    _ => Vec::new(),
                };
                members.push(ClassMember::Setter {
                    key,
                    params,
                    body: Rc::new(body),
                    is_static,
                });
                continue;
            }
            if self.is_punct("(") {
                let params = self.parse_param_list()?;
                let body = match self.parse_block()? {
                    Stmt::Block(statements) => statements,
                    _ => Vec::new(),
                };
                if !is_static
                    && matches!(&key, PropKey::Static(name) if name == "constructor")
                {
                    members.push(ClassMember::Constructor(params, Rc::new(body)));
                } else {
                    members.push(ClassMember::Method {
                        key,
                        params,
                        body: Rc::new(body),
                        is_static,
                    });
                }
                continue;
            }
            let value = if self.eat_punct("=") {
                Some(self.parse_assignment()?)
            } else {
                None
            };
            self.eat_punct(";");
            members.push(ClassMember::Field {
                key,
                value,
                is_static,
            });
        }
        Ok(members)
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
        if self.eat_ident("do") {
            let body = Box::new(self.parse_stmt()?);
            if !self.eat_ident("while") {
                return self.error("expected 'while' after do body");
            }
            self.expect_punct("(")?;
            let cond = self.parse_expression()?;
            self.expect_punct(")")?;
            self.eat_punct(";");
            return Ok(Stmt::DoWhile { body, cond });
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
                    param = Some(self.parse_pattern()?);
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
            let after_paren = self.pos;
            if self.is_ident("let") || self.is_ident("const") || self.is_ident("var") {
                self.pos += 1;
                if let Ok(pattern) = self.parse_pattern() {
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
                            pattern,
                            object,
                            body,
                            of,
                        });
                    }
                }
                // Not a for-in/of loop: rewind before the declaration keyword
                // so the classic for-init parser can consume it as a VarDecl.
                self.pos = after_paren;
            } else {
                self.pos = after_paren;
            }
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
        if self.eat_ident("throw") {
            let expr = self.parse_expression()?;
            self.eat_punct(";");
            return Ok(Stmt::Throw(expr));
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
        let async_decl = if self.is_ident("async")
            && matches!(
                self.tokens.get(self.pos + 1).map(|t| &t.tok),
                Some(Tok::Ident(next)) if next == "function"
            ) {
            self.pos += 1;
            true
        } else {
            false
        };
        if self.eat_ident("function") {
            let generator = self.eat_punct("*");
            let name = self.take_ident()?;
            let params = self.parse_param_list()?;
            let body = match self.parse_block()? {
                Stmt::Block(statements) => statements,
                _ => Vec::new(),
            };
            return Ok(Stmt::FunctionDecl {
                name,
                params,
                body,
                generator,
                is_async: async_decl,
            });
        }
        if self.eat_ident("class") {
            let name = self.take_ident()?;
            let super_class = if self.eat_ident("extends") {
                Some(Box::new(self.parse_assignment()?))
            } else {
                None
            };
            let members = Rc::new(self.parse_class_members()?);
            return Ok(Stmt::ClassDecl {
                name,
                super_class,
                members,
            });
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
            let pattern = self.parse_pattern()?;
            let init = if self.eat_punct("=") {
                Some(self.parse_assignment()?)
            } else {
                None
            };
            decls.push((pattern, init));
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
        if self.is_ident("yield") {
            self.pos += 1;
            let delegate = self.eat_punct("*");
            let value = if self.is_punct(";")
                || self.is_punct(")")
                || self.is_punct("}")
                || self.is_punct(",")
                || self.is_punct("]")
                || self.at_eof()
            {
                None
            } else {
                Some(Box::new(self.parse_assignment()?))
            };
            return Ok(Expr::Yield { delegate, value });
        }
        if self.eat_punct("...") {
            let expr = self.parse_assignment()?;
            return Ok(Expr::Spread(Box::new(expr)));
        }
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
        } else if self.eat_punct("**=") {
            Some(AssignOp::Pow)
        } else if self.eat_punct("<<=") {
            Some(AssignOp::Shl)
        } else if self.eat_punct(">>=") {
            Some(AssignOp::Shr)
        } else if self.eat_punct(">>>=") {
            Some(AssignOp::UShr)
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
            } else if self.eat_ident("instanceof") {
                Some(BinOp::InstanceOf)
            } else if self.eat_ident("in") {
                Some(BinOp::In)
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
            let op = if self.eat_punct("**") {
                Some(BinOp::Pow)
            } else if self.eat_punct("*") {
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
        if self.is_ident("await") {
            self.pos += 1;
            return Ok(Expr::Await(Box::new(self.parse_unary()?)));
        }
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
        if self.eat_ident("void") {
            return Ok(Expr::Unary {
                op: UnOp::Void,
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
            if let Tok::Template(chunks, raw) = self.peek().clone() {
                self.pos += 1;
                let mut strings = Vec::new();
                let mut exprs = Vec::new();
                for chunk in chunks {
                    match chunk {
                        TemplateChunk::Text(text) => strings.push(text),
                        TemplateChunk::Expr(source) => {
                            let tokens = lex(&source)?;
                            let mut parser = Parser::new(tokens);
                            let expr = parser.parse_expression()?;
                            if !parser.at_eof() {
                                return parser.error("unexpected token in template interpolation");
                            }
                            exprs.push(expr);
                        }
                    }
                }
                let mut raw = raw;
                if raw.len() < strings.len() {
                    raw.resize(strings.len(), String::new());
                }
                normal = Expr::TaggedTemplate {
                    tag: Box::new(normal),
                    strings,
                    raw,
                    exprs,
                };
                continue;
            }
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

    #[allow(dead_code)]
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
        let mut callee = match self.peek().clone() {
            Tok::Ident(name) => {
                self.pos += 1;
                Expr::Ident(name)
            }
            Tok::Punct(p) if p == "(" => {
                self.pos += 1;
                let expr = self.parse_expression()?;
                self.expect_punct(")")?;
                expr
            }
            other => return self.error(format!("expected constructor after new, found {other:?}")),
        };
        loop {
            if self.eat_punct(".") {
                let property = self.take_property_name()?;
                callee = Expr::Member {
                    object: Box::new(callee),
                    property,
                };
            } else if self.eat_punct("[") {
                let index = self.parse_expression()?;
                self.expect_punct("]")?;
                callee = Expr::Index {
                    object: Box::new(callee),
                    index: Box::new(index),
                };
            } else {
                break;
            }
        }
        let mut args = Vec::new();
        if self.eat_punct("(") {
            args = self.parse_call_args_after_paren()?;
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
            Tok::Template(chunks, _raw) => {
                self.pos += 1;
                let mut parts = Vec::new();
                for chunk in chunks {
                    match chunk {
                        TemplateChunk::Text(text) => parts.push(TemplatePart::Text(text)),
                        TemplateChunk::Expr(source) => {
                            let tokens = lex(&source)?;
                            let mut parser = Parser::new(tokens);
                            let expr = parser.parse_expression()?;
                            if !parser.at_eof() {
                                return parser.error("unexpected token in template interpolation");
                            }
                            parts.push(TemplatePart::Expr(expr));
                        }
                    }
                }
                Ok(Expr::Template(parts))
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
                    "function" => {
                        let generator = self.eat_punct("*");
                        let fn_name = if matches!(self.peek(), Tok::Ident(_)) {
                            Some(self.take_ident()?)
                        } else {
                            None
                        };
                        self.parse_function_expr(false, fn_name, generator, false)
                    }
                    "async" => {
                        if self.eat_ident("function") {
                            let generator = self.eat_punct("*");
                            let fn_name = if matches!(self.peek(), Tok::Ident(_)) {
                                Some(self.take_ident()?)
                            } else {
                                None
                            };
                            self.parse_function_expr(false, fn_name, generator, true)
                        } else if self.is_punct("(") {
                            self.expect_punct("(")?;
                            let params = self.parse_params_contents()?;
                            self.expect_punct("=>")?;
                            let body = self.parse_arrow_body()?;
                            Ok(Expr::FunctionExpr {
                                params,
                                body: Rc::new(body),
                                arrow: true,
                                generator: false,
                                is_async: true,
                                name: None,
                            })
                        } else if matches!(self.peek(), Tok::Ident(_)) {
                            let param_name = self.take_ident()?;
                            self.expect_punct("=>")?;
                            let body = self.parse_arrow_body()?;
                            Ok(Expr::FunctionExpr {
                                params: vec![Param {
                                    pattern: Pattern::Ident(param_name),
                                    rest: false,
                                }],
                                body: Rc::new(body),
                                arrow: true,
                                generator: false,
                                is_async: true,
                                name: None,
                            })
                        } else {
                            Ok(Expr::Ident("async".to_string()))
                        }
                    }
                    "new" => self.parse_new_expression(),
                    "class" => {
                        let class_name = if matches!(self.peek(), Tok::Ident(_)) {
                            Some(self.take_ident()?)
                        } else {
                            None
                        };
                        let super_class = if self.eat_ident("extends") {
                            Some(Box::new(self.parse_assignment()?))
                        } else {
                            None
                        };
                        let members = Rc::new(self.parse_class_members()?);
                        Ok(Expr::ClassExpr {
                            name: class_name,
                            super_class,
                            members,
                        })
                    }
                    _ => {
                        if self.is_punct("=>") {
                            self.pos += 1;
                            let body = self.parse_arrow_body()?;
                            Ok(Expr::FunctionExpr {
                                params: vec![Param {
                                    pattern: Pattern::Ident(name),
                                    rest: false,
                                }],
                                body: Rc::new(body),
                                arrow: true,
                                generator: false,
                                is_async: false,
                                name: None,
                            })
                        } else {
                            Ok(Expr::Ident(name))
                        }
                    }
                }
            }
            Tok::Punct(punct) if punct == "(" => {
                let mark = self.pos;
                self.pos += 1;
                if let Ok(params) = self.parse_params_contents() {
                    if self.eat_punct("=>") {
                        let body = self.parse_arrow_body()?;
                        return Ok(Expr::FunctionExpr {
                            params,
                            body: Rc::new(body),
                            arrow: true,
                            generator: false,
                            is_async: false,
                            name: None,
                        });
                    }
                }
                self.pos = mark + 1;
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
                        if self.eat_punct(",") {
                            elements.push(Expr::Undefined);
                            continue;
                        }
                        elements.push(self.parse_assignment()?);
                        if !self.eat_punct(",") {
                            break;
                        }
                    }
                    if !self.eat_punct("]") {
                        return self.error("expected ']'");
                    }
                }
                Ok(Expr::Array(elements))
            }
            Tok::Punct(punct) if punct == "{" => {
                self.pos += 1;
                let mut entries = Vec::new();
                if !self.eat_punct("}") {
                    loop {
                        if self.is_punct("}") {
                            self.pos += 1;
                            break;
                        }
                        if self.at_eof() {
                            return self.error("unterminated object literal");
                        }
                        if self.eat_punct("...") {
                            let value = self.parse_assignment()?;
                            entries.push(ObjectProp::Spread(value));
                        } else {
                            let next_tok = self.tokens.get(self.pos + 1).map(|t| &t.tok);
                            let key_follows = match next_tok {
                                Some(Tok::Ident(_)) | Some(Tok::Str(_)) | Some(Tok::Number(_)) => true,
                                Some(Tok::Punct(p)) if p == "[" => true,
                                _ => false,
                            };
                            let accessor = if (self.is_ident("get") || self.is_ident("set"))
                                && key_follows
                            {
                                Some(self.is_ident("get"))
                            } else {
                                None
                            };
                            if accessor.is_some() {
                                self.pos += 1;
                            }
                            let key = self.parse_property_key()?;
                            if let Some(is_get) = accessor {
                                if is_get {
                                    let _ = self.parse_param_list()?;
                                    let body = match self.parse_block()? {
                                        Stmt::Block(statements) => statements,
                                        _ => Vec::new(),
                                    };
                                    entries.push(ObjectProp::Getter(key, Rc::new(body)));
                                } else {
                                    let params = self.parse_param_list()?;
                                    let body = match self.parse_block()? {
                                        Stmt::Block(statements) => statements,
                                        _ => Vec::new(),
                                    };
                                    entries.push(ObjectProp::Setter(key, params, Rc::new(body)));
                                }
                            } else if self.is_punct("(") {
                                let params = self.parse_param_list()?;
                                let body = match self.parse_block()? {
                                    Stmt::Block(statements) => statements,
                                    _ => Vec::new(),
                                };
                                entries.push(ObjectProp::Method(key, params, Rc::new(body)));
                            } else if self.eat_punct(":") {
                                let value = self.parse_assignment()?;
                                entries.push(ObjectProp::Key(key, value));
                            } else if let PropKey::Static(name) = key {
                                entries.push(ObjectProp::Shorthand(name));
                            } else {
                                return self.error("expected ':' after computed property");
                            }
                        }
                        if self.eat_punct("}") {
                            break;
                        }
                        if !self.eat_punct(",") {
                            return self.error("expected ',' or '}' in object literal");
                        }
                    }
                }
                Ok(Expr::Object(entries))
            }
            other => self.error(format!("unexpected token {other:?}")),
        }
    }
}

fn expr_to_pattern(expr: Expr) -> Result<Pattern, JsError> {
    match expr {
        Expr::Ident(name) => Ok(Pattern::Ident(name)),
        Expr::Assign {
            target,
            op: AssignOp::Assign,
            value,
        } => {
            let pattern = match target {
                AssignTarget::Ident(name) => Pattern::Ident(name),
                AssignTarget::Pattern(pattern) => *pattern,
                _ => return Err(JsError::new("invalid destructuring target")),
            };
            Ok(Pattern::Default {
                pattern: Box::new(pattern),
                default: *value,
            })
        }
        Expr::Array(elements) => {
            let mut patterns = Vec::new();
            let mut rest = None;
            for element in elements {
                match element {
                    Expr::Spread(inner) => {
                        rest = Some(Box::new(expr_to_pattern(*inner)?));
                    }
                    Expr::Undefined => patterns.push(None),
                    other => patterns.push(Some(expr_to_pattern(other)?)),
                }
            }
            Ok(Pattern::Array {
                elements: patterns,
                rest,
            })
        }
        Expr::Object(entries) => {
            let mut props = Vec::new();
            let mut rest = None;
            for entry in entries {
                match entry {
                    ObjectProp::Shorthand(name) => props.push(ObjectPatternProp {
                        key: PropKey::Static(name.clone()),
                        pattern: Pattern::Ident(name),
                    }),
                    ObjectProp::Key(key, value) => props.push(ObjectPatternProp {
                        key,
                        pattern: expr_to_pattern(value)?,
                    }),
                    ObjectProp::Spread(inner) => {
                        rest = Some(Box::new(expr_to_pattern(inner)?));
                    }
                    _ => return Err(JsError::new("invalid object destructuring target")),
                }
            }
            Ok(Pattern::Object { props, rest })
        }
        Expr::Member { object, property } => Ok(Pattern::Target(Box::new(
            AssignTarget::Member { object, property },
        ))),
        Expr::Index { object, index } => Ok(Pattern::Target(Box::new(
            AssignTarget::Index { object, index },
        ))),
        _ => Err(JsError::new("invalid destructuring target")),
    }
}

fn expr_to_target(expr: Expr) -> Result<AssignTarget, JsError> {
    match expr {
        Expr::Ident(name) => Ok(AssignTarget::Ident(name)),
        Expr::Member { object, property } => Ok(AssignTarget::Member { object, property }),
        Expr::Index { object, index } => Ok(AssignTarget::Index { object, index }),
        Expr::Array(_) | Expr::Object(_) => {
            Ok(AssignTarget::Pattern(Box::new(expr_to_pattern(expr)?)))
        }
        _ => Err(JsError::new("invalid assignment target")),
    }
}

// ---------------------------------------------------------------------------
// Interpreter
// ---------------------------------------------------------------------------

type Program = Rc<Vec<Stmt>>;
type Scope = Rc<RefCell<FastMap<String, QmlValue>>>;

#[derive(Debug, Clone)]
struct ClassInfo {
    is_class: bool,
    has_constructor: bool,
    super_class: Option<QmlValue>,
    methods: BTreeMap<String, u64>,
    getters: BTreeMap<String, u64>,
    setters: BTreeMap<String, u64>,
    static_methods: BTreeMap<String, u64>,
    static_getters: BTreeMap<String, u64>,
    static_setters: BTreeMap<String, u64>,
    instance_fields: Vec<(String, Option<Expr>)>,
}

impl Default for ClassInfo {
    fn default() -> Self {
        Self {
            is_class: false,
            has_constructor: false,
            super_class: None,
            methods: BTreeMap::new(),
            getters: BTreeMap::new(),
            setters: BTreeMap::new(),
            static_methods: BTreeMap::new(),
            static_getters: BTreeMap::new(),
            static_setters: BTreeMap::new(),
            instance_fields: Vec::new(),
        }
    }
}

#[derive(Debug)]
struct BoundInfo {
    target: QmlValue,
    this_arg: QmlValue,
    args: Vec<QmlValue>,
}

#[derive(Debug)]
struct Closure {
    params: Vec<Param>,
    body: Rc<Vec<Stmt>>,
    env: Vec<Scope>,
    arrow: bool,
    name: Option<String>,
    props: Rc<RefCell<BTreeMap<String, QmlValue>>>,
    prototype: Rc<RefCell<BTreeMap<String, QmlValue>>>,
    class_info: Option<Rc<RefCell<ClassInfo>>>,
    bound: Option<Box<BoundInfo>>,
    generator: bool,
    is_async: bool,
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
    regex_cache: Rc<RefCell<FastMap<(String, String), Option<Rc<JsRegex>>>>>,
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
    crate::profile::inc(&crate::profile::PARSE_PROGRAM_CALLS);
    let _parse_guard = crate::profile::Guard::start(&crate::profile::PARSE_PROGRAM_NS);
    let pointer_key = (source.as_ptr() as usize, source.len());
    if let Some((stored, program)) = pointer_cache.borrow().get(&pointer_key) {
        if stored.as_str() == source {
            crate::profile::inc(&crate::profile::PARSE_CACHE_HITS);
            return Ok(Rc::clone(program));
        }
    }
    if let Some(program) = cache.borrow().get(source) {
        crate::profile::inc(&crate::profile::PARSE_CACHE_HITS);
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
            pending_exception: None,
            yield_stack: Vec::new(),
            generator_runner: None,
            async_runner: None,
            promise_slot: None,
        }
    }
}

struct Interp<'a> {
    host: &'a mut dyn JsHost,
    cache: Rc<RefCell<FastMap<String, Program>>>,
    pointer_cache: Rc<RefCell<FastMap<(usize, usize), (String, Program)>>>,
    regex_cache: Rc<RefCell<FastMap<(String, String), Option<Rc<JsRegex>>>>>,
    closures: Rc<RefCell<FastMap<u64, Rc<Closure>>>>,
    next_closure_id: Rc<Cell<u64>>,
    deferred: Rc<RefCell<VecDeque<DeferredCall>>>,
    host_cache: FastMap<String, QmlValue>,
    scopes: Vec<Scope>,
    depth: usize,
    pending_exception: Option<QmlValue>,
    yield_stack: Vec<Vec<QmlValue>>,
    generator_runner: Option<u64>,
    async_runner: Option<u64>,
    promise_slot: Option<QmlValue>,
}

const MAX_LOOP_ITERATIONS: usize = 100_000;
const MAX_CALL_DEPTH: usize = 64;

impl<'a> Interp<'a> {
    fn exec_stmts(&mut self, statements: &[Stmt]) -> Result<JsFlow, JsError> {
        // JavaScript function declarations are hoisted to the top of their
        // enclosing block/function scope.
        for stmt in statements {
            if let Stmt::FunctionDecl {
                name,
                params,
                body,
                generator,
                is_async,
            } = stmt
            {
                let id = self.make_closure_full_gen(
                    params.clone(),
                    Rc::new(body.clone()),
                    false,
                    Some(name.clone()),
                    None,
                    *generator,
                    *is_async,
                );
                if let Some(scope) = self.scopes.last() {
                    scope.borrow_mut().insert(
                        name.clone(),
                        QmlValue::Function(FunctionRef::Local(id)),
                    );
                }
            }
        }
        let mut last = QmlValue::Undefined;
        for stmt in statements {
            // Function declarations were installed above (hoisted); executing
            // them again would create duplicate closures and overwrite the
            // hoisted binding.
            if matches!(stmt, Stmt::FunctionDecl { .. }) {
                continue;
            }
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
                for (pattern, init) in decls {
                    let value = match init {
                        Some(expr) => self.eval_expr(expr)?,
                        None => QmlValue::Undefined,
                    };
                    if let Some(scope) = self.scopes.last().cloned() {
                        self.bind_pattern_in_scope(pattern, value, &scope)?;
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
            Stmt::DoWhile { body, cond } => {
                let mut count = 0usize;
                loop {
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
                    if !self.eval_expr(cond)?.is_truthy() {
                        break;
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
            Stmt::Throw(expr) => {
                let value = self.eval_expr(expr)?;
                Err(self.throw_value(value))
            }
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
            Stmt::FunctionDecl {
                name,
                params,
                body,
                generator,
                is_async,
            } => {
                let id = self.make_closure_full_gen(
                    params.clone(),
                    Rc::new(body.clone()),
                    false,
                    Some(name.clone()),
                    None,
                    *generator,
                    *is_async,
                );
                let value = QmlValue::Function(FunctionRef::Local(id));
                if let Some(scope) = self.scopes.last() {
                    scope.borrow_mut().insert(name.clone(), value);
                }
                Ok(JsFlow::Normal(QmlValue::Undefined))
            }
            Stmt::ClassDecl {
                name,
                super_class,
                members,
            } => {
                let super_value = match super_class {
                    Some(expr) => Some(self.eval_expr(expr)?),
                    None => None,
                };
                let value = self.make_class(Some(name.clone()), super_value, members)?;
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
                if let Err(error) = result {
                    if let Some(handler) = handler {
                        let thrown = self.take_caught(&error);
                        self.scopes.push(Rc::new(RefCell::new(FastMap::default())));
                        let scope = self.scopes.last().cloned().expect("catch scope");
                        let catch_result = if let Some(pattern) = param {
                            match self.bind_pattern_in_scope(pattern, thrown, &scope) {
                                Ok(()) => self.exec_stmt(handler),
                                Err(err) => Err(err),
                            }
                        } else {
                            self.exec_stmt(handler)
                        };
                        self.scopes.pop();
                        result = catch_result;
                    } else {
                        result = Err(error);
                    }
                }
                if let Some(finalizer) = finalizer {
                    match self.exec_stmt(finalizer) {
                        Ok(JsFlow::Normal(_)) => {}
                        Ok(flow) => return Ok(flow),
                        Err(err) => return Err(err),
                    }
                }
                result
            }
            Stmt::ForIn {
                pattern,
                object,
                body,
                of,
            } => {
                let value = self.eval_expr(object)?;
                let mut items: Vec<QmlValue> = Vec::new();
                if *of {
                    match &value {
                        QmlValue::Array(values) => items = values.clone(),
                        QmlValue::String(text) => {
                            items = text
                                .chars()
                                .map(|ch| QmlValue::String(ch.to_string()))
                                .collect()
                        }
                        QmlValue::Map(map) if map.contains_key("__iterator") => {
                            let mut owned = map.clone();
                            if owned.contains_key("__gen_closure") {
                                self.run_generator_map(&mut owned)?;
                            }
                            let start = owned
                                .get("__iter_index")
                                .and_then(QmlValue::as_f64)
                                .unwrap_or(0.0)
                                .max(0.0) as usize;
                            if let Some(QmlValue::Array(values)) = owned.get("__iter_items") {
                                items = values.iter().skip(start).cloned().collect();
                            }
                        }
                        QmlValue::Map(map) if map.contains_key("__set") => {
                            if let Some(QmlValue::Array(values)) = map.get("__set") {
                                items = values.clone();
                            }
                        }
                        QmlValue::Map(map) if map.contains_key("__map") => {
                            if let Some(QmlValue::Array(entries)) = map.get("__map") {
                                items = entries.clone();
                            }
                        }
                        QmlValue::Map(map) => {
                            for (key, entry) in map {
                                if is_internal_key(key) {
                                    continue;
                                }
                                items.push(entry.clone());
                            }
                        }
                        _ => {}
                    }
                } else {
                    match &value {
                        QmlValue::Array(values) => {
                            for index in 0..values.len() {
                                items.push(QmlValue::String(index.to_string()));
                            }
                        }
                        QmlValue::Map(map) => {
                            for key in map.keys() {
                                if is_internal_key(key) {
                                    continue;
                                }
                                items.push(QmlValue::String(key.clone()));
                            }
                        }
                        _ => {}
                    }
                }
                self.scopes.push(Rc::new(RefCell::new(FastMap::default())));
                let scope = self.scopes.last().cloned().expect("for scope");
                let result = (|| -> Result<JsFlow, JsError> {
                    for item in items {
                        self.bind_pattern_in_scope(pattern, item, &scope)?;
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

    /// Fast read of a member from a local map/array without deep-cloning the
    /// whole container first. Returns `None` when the full member resolution
    /// path is needed (accessors, prototypes, methods).
    fn local_member_fast(&self, name: &str, property: &str) -> Option<QmlValue> {
        for scope in self.scopes.iter().rev() {
            let borrowed = scope.borrow();
            let Some(value) = borrowed.get(name) else {
                continue;
            };
            return match value {
                QmlValue::Map(map) => {
                    if is_internal_key(property) {
                        None
                    } else if let Some(value) = map.get(property) {
                        Some(value.clone())
                    } else if !matches!(
                        property,
                        "toString" | "valueOf" | "hasOwnProperty" | "propertyIsEnumerable"
                    ) && !map.keys().any(|key| is_internal_key(key))
                    {
                        Some(QmlValue::Undefined)
                    } else {
                        None
                    }
                }
                QmlValue::Array(values) => {
                    if property == "length" {
                        Some(QmlValue::Number(values.len() as f64))
                    } else {
                        parse_index(property).map(|index| {
                            values.get(index).cloned().unwrap_or(QmlValue::Undefined)
                        })
                    }
                }
                QmlValue::String(text) => {
                    if property == "length" {
                        Some(QmlValue::Number(text.chars().count() as f64))
                    } else if let Some(index) = parse_index(property) {
                        Some(
                            text.chars()
                                .nth(index)
                                .map(|ch| QmlValue::String(ch.to_string()))
                                .unwrap_or(QmlValue::Undefined),
                        )
                    } else {
                        None
                    }
                }
                _ => None,
            };
        }
        None
    }

    fn local_is_indexable(&self, name: &str) -> bool {
        for scope in self.scopes.iter().rev() {
            let borrowed = scope.borrow();
            let Some(value) = borrowed.get(name) else {
                continue;
            };
            return matches!(
                value,
                QmlValue::Array(_) | QmlValue::Map(_) | QmlValue::String(_)
            );
        }
        false
    }

    fn local_index_fast(&self, name: &str, index: &QmlValue) -> Option<QmlValue> {
        for scope in self.scopes.iter().rev() {
            let borrowed = scope.borrow();
            let Some(value) = borrowed.get(name) else {
                continue;
            };
            return match value {
                QmlValue::Array(values) => {
                    if let Some(index) = index_to_usize(index) {
                        Some(values.get(index).cloned().unwrap_or(QmlValue::Undefined))
                    } else if index.to_js_string() == "length" {
                        Some(QmlValue::Number(values.len() as f64))
                    } else {
                        Some(QmlValue::Undefined)
                    }
                }
                QmlValue::String(text) => {
                    let key = index.to_js_string();
                    if key == "length" {
                        Some(QmlValue::Number(text.chars().count() as f64))
                    } else if let Some(index) = index_to_usize(index) {
                        Some(
                            text.chars()
                                .nth(index)
                                .map(|ch| QmlValue::String(ch.to_string()))
                                .unwrap_or(QmlValue::Undefined),
                        )
                    } else {
                        Some(QmlValue::Undefined)
                    }
                }
                QmlValue::Map(map) => {
                    let key = index.to_js_string();
                    if is_internal_key(&key) {
                        None
                    } else if let Some(value) = map.get(&key) {
                        Some(value.clone())
                    } else if !matches!(
                        key.as_str(),
                        "toString" | "valueOf" | "hasOwnProperty" | "propertyIsEnumerable"
                    ) && !map.keys().any(|key| is_internal_key(key))
                    {
                        Some(QmlValue::Undefined)
                    } else {
                        None
                    }
                }
                _ => None,
            };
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

    fn make_closure_full(
        &mut self,
        params: Vec<Param>,
        body: Rc<Vec<Stmt>>,
        arrow: bool,
        name: Option<String>,
        class_info: Option<Rc<RefCell<ClassInfo>>>,
    ) -> u64 {
        self.make_closure_full_gen(params, body, arrow, name, class_info, false, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn make_closure_full_gen(
        &mut self,
        params: Vec<Param>,
        body: Rc<Vec<Stmt>>,
        arrow: bool,
        name: Option<String>,
        class_info: Option<Rc<RefCell<ClassInfo>>>,
        generator: bool,
        is_async: bool,
    ) -> u64 {
        let id = self.next_closure_id.get();
        self.next_closure_id.set(id + 1);
        let closure = Rc::new(Closure {
            params,
            body,
            env: self.scopes.clone(),
            arrow,
            name,
            props: Rc::new(RefCell::new(BTreeMap::new())),
            prototype: Rc::new(RefCell::new(BTreeMap::new())),
            class_info,
            bound: None,
            generator,
            is_async,
        });
        self.closures.borrow_mut().insert(id, closure);
        id
    }

    fn make_bound_closure(
        &mut self,
        target: QmlValue,
        this_arg: QmlValue,
        args: Vec<QmlValue>,
    ) -> u64 {
        let id = self.next_closure_id.get();
        self.next_closure_id.set(id + 1);
        let closure = Rc::new(Closure {
            params: Vec::new(),
            body: Rc::new(Vec::new()),
            env: Vec::new(),
            arrow: false,
            name: None,
            props: Rc::new(RefCell::new(BTreeMap::new())),
            prototype: Rc::new(RefCell::new(BTreeMap::new())),
            class_info: None,
            bound: Some(Box::new(BoundInfo {
                target,
                this_arg,
                args,
            })),
            generator: false,
            is_async: false,
        });
        self.closures.borrow_mut().insert(id, closure);
        id
    }

    fn throw_value(&mut self, value: QmlValue) -> JsError {
        let message = match &value {
            QmlValue::Map(map) if map.contains_key("__error_name") => {
                let name = map
                    .get("__error_name")
                    .map(QmlValue::to_js_string)
                    .unwrap_or_else(|| "Error".to_string());
                let msg = map
                    .get("message")
                    .map(QmlValue::to_js_string)
                    .unwrap_or_default();
                if msg.is_empty() {
                    name
                } else {
                    format!("{name}: {msg}")
                }
            }
            other => other.to_js_string(),
        };
        self.pending_exception = Some(value);
        JsError::new(message)
    }

    fn take_caught(&mut self, error: &JsError) -> QmlValue {
        self.pending_exception
            .take()
            .unwrap_or_else(|| make_error_value("Error", &error.message))
    }

    fn call_closure(&mut self, id: u64, args: Vec<QmlValue>) -> Result<QmlValue, JsError> {
        self.call_closure_with_this(id, args, None)
            .map(|(value, _)| value)
    }

    fn call_closure_with_this(
        &mut self,
        id: u64,
        args: Vec<QmlValue>,
        this_val: Option<QmlValue>,
    ) -> Result<(QmlValue, Option<QmlValue>), JsError> {
        let closure = match self.closures.borrow().get(&id) {
            Some(closure) => Rc::clone(closure),
            None => return Err(JsError::new("unknown closure")),
        };
        if let Some(bound) = &closure.bound {
            let mut combined = bound.args.clone();
            combined.extend(args);
            return self.invoke_callable_with_this(
                bound.target.clone(),
                combined,
                Some(bound.this_arg.clone()),
            );
        }
        if closure.generator && self.generator_runner != Some(id) {
            let mut map = BTreeMap::new();
            map.insert("__iterator".to_string(), QmlValue::Bool(true));
            map.insert("__iter_items".to_string(), QmlValue::Array(Vec::new()));
            map.insert("__iter_index".to_string(), QmlValue::Number(0.0));
            map.insert("__gen_closure".to_string(), QmlValue::Number(id as f64));
            map.insert("__gen_args".to_string(), QmlValue::Array(args));
            map.insert(
                "__gen_this".to_string(),
                this_val.unwrap_or(QmlValue::Undefined),
            );
            map.insert("__gen_started".to_string(), QmlValue::Bool(false));
            return Ok((QmlValue::Map(map), None));
        }
        if closure.is_async && self.async_runner != Some(id) {
            let old_runner = self.async_runner;
            self.async_runner = Some(id);
            let result = self.call_closure_with_this(id, args, this_val);
            self.async_runner = old_runner;
            return Ok((
                match result {
                    Ok((value, _)) => match value {
                        QmlValue::Map(map) if map.contains_key("__promise") => {
                            QmlValue::Map(map)
                        }
                        other => promise_fulfilled(other),
                    },
                    Err(err) => promise_rejected(self.take_caught(&err)),
                },
                None,
            ));
        }
        if self.depth >= MAX_CALL_DEPTH {
            return Err(JsError::new("maximum call depth exceeded"));
        }
        self.depth += 1;
        let saved_scopes = std::mem::replace(&mut self.scopes, closure.env.clone());
        let mut initial = FastMap::default();
        if !closure.arrow {
            if let Some(this_value) = this_val.clone() {
                initial.insert("this".to_string(), this_value);
            }
            if let Some(info) = &closure.class_info {
                if let Some(super_value @ QmlValue::Function(FunctionRef::Local(_))) =
                    info.borrow().super_class.clone()
                {
                    initial.insert("super".to_string(), super_value);
                }
            }
            initial.insert("arguments".to_string(), QmlValue::Array(args.clone()));
        }
        let slow_bind = closure
            .params
            .iter()
            .any(|param| param.rest || !matches!(param.pattern, Pattern::Ident(_)));
        if !slow_bind {
            for (index, param) in closure.params.iter().enumerate() {
                if let Pattern::Ident(name) = &param.pattern {
                    let value = args.get(index).cloned().unwrap_or(QmlValue::Undefined);
                    initial.insert(name.clone(), value);
                }
            }
        }
        let params_scope = Rc::new(RefCell::new(initial));
        self.scopes.push(Rc::clone(&params_scope));
        let result = if slow_bind {
            let bind_result = (|| -> Result<(), JsError> {
                for (index, param) in closure.params.iter().enumerate() {
                    if param.rest {
                        let rest: Vec<QmlValue> = args.iter().skip(index).cloned().collect();
                        self.bind_pattern_in_scope(
                            &param.pattern,
                            QmlValue::Array(rest),
                            &params_scope,
                        )?;
                        break;
                    }
                    let value = args.get(index).cloned().unwrap_or(QmlValue::Undefined);
                    self.bind_pattern_in_scope(&param.pattern, value, &params_scope)?;
                }
                Ok(())
            })();
            match bind_result {
                Ok(()) => self.exec_stmts(&closure.body),
                Err(error) => Err(error),
            }
        } else {
            self.exec_stmts(&closure.body)
        };
        let updated_this = if !closure.arrow && this_val.is_some() {
            params_scope.borrow().get("this").cloned()
        } else {
            None
        };
        self.scopes = saved_scopes;
        self.depth -= 1;
        let flow = result?;
        let value = match flow {
            JsFlow::Return(value) | JsFlow::Normal(value) => value,
            JsFlow::Break => return Err(JsError::new("'break' outside a loop")),
            JsFlow::Continue => return Err(JsError::new("'continue' outside a loop")),
        };
        Ok((value, updated_this))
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

    fn iterable_items(&mut self, value: &QmlValue) -> Result<Vec<QmlValue>, JsError> {
        match value {
            QmlValue::Array(values) => Ok(values.clone()),
            QmlValue::String(text) => Ok(text
                .chars()
                .map(|ch| QmlValue::String(ch.to_string()))
                .collect()),
            QmlValue::Map(map) if map.contains_key("__iterator") => {
                let mut owned = map.clone();
                if owned.contains_key("__gen_closure") {
                    self.run_generator_map(&mut owned)?;
                }
                let start = owned
                    .get("__iter_index")
                    .and_then(QmlValue::as_f64)
                    .unwrap_or(0.0)
                    .max(0.0) as usize;
                if let Some(QmlValue::Array(values)) = owned.get("__iter_items") {
                    Ok(values.iter().skip(start).cloned().collect())
                } else {
                    Ok(Vec::new())
                }
            }
            QmlValue::Map(map) if map.contains_key("__set") => {
                if let Some(QmlValue::Array(values)) = map.get("__set") {
                    Ok(values.clone())
                } else {
                    Ok(Vec::new())
                }
            }
            QmlValue::Map(map) if map.contains_key("__map") => {
                if let Some(QmlValue::Array(values)) = map.get("__map") {
                    Ok(values.clone())
                } else {
                    Ok(Vec::new())
                }
            }
            QmlValue::Map(map) => Ok(map
                .iter()
                .filter(|(key, _)| !is_internal_key(key))
                .map(|(_, value)| value.clone())
                .collect()),
            QmlValue::Undefined => Err(JsError::new("undefined is not iterable")),
            QmlValue::Null => Err(JsError::new("null is not iterable")),
            other => Err(JsError::new(format!(
                "{} is not iterable",
                other.type_of()
            ))),
        }
    }

    fn bind_pattern_in_scope(
        &mut self,
        pattern: &Pattern,
        value: QmlValue,
        scope: &Scope,
    ) -> Result<(), JsError> {
        match pattern {
            Pattern::Ident(name) => {
                scope.borrow_mut().insert(name.clone(), value);
                Ok(())
            }
            Pattern::Default {
                pattern,
                default,
            } => {
                let value = if matches!(value, QmlValue::Undefined) {
                    self.eval_expr(default)?
                } else {
                    value
                };
                self.bind_pattern_in_scope(pattern, value, scope)
            }
            Pattern::Array { elements, rest } => {
                let items = self.iterable_items(&value)?;
                for (index, element) in elements.iter().enumerate() {
                    if let Some(element) = element {
                        let item = items.get(index).cloned().unwrap_or(QmlValue::Undefined);
                        self.bind_pattern_in_scope(element, item, scope)?;
                    }
                }
                if let Some(rest_pattern) = rest {
                    let collected: Vec<QmlValue> =
                        items.into_iter().skip(elements.len()).collect();
                    self.bind_pattern_in_scope(
                        rest_pattern,
                        QmlValue::Array(collected),
                        scope,
                    )?;
                }
                Ok(())
            }
            Pattern::Object { props, rest } => {
                let mut used = Vec::new();
                for prop in props {
                    let key = match &prop.key {
                        PropKey::Static(key) => key.clone(),
                        PropKey::Computed(expr) => self.eval_expr(expr)?.to_js_string(),
                    };
                    used.push(key.clone());
                    let property_value = self.read_member(&value, &key)?;
                    self.bind_pattern_in_scope(&prop.pattern, property_value, scope)?;
                }
                if let Some(rest_pattern) = rest {
                    let mut map = BTreeMap::new();
                    match &value {
                        QmlValue::Map(source) => {
                            for (key, entry) in source {
                                if is_internal_key(key) || used.iter().any(|used| used == key) {
                                    continue;
                                }
                                map.insert(key.clone(), entry.clone());
                            }
                        }
                        QmlValue::Array(values) => {
                            for (index, entry) in values.iter().enumerate() {
                                let key = index.to_string();
                                if used.iter().any(|used| used == &key) {
                                    continue;
                                }
                                map.insert(key, entry.clone());
                            }
                        }
                        _ => {}
                    }
                    self.bind_pattern_in_scope(
                        rest_pattern,
                        QmlValue::Map(map),
                        scope,
                    )?;
                }
                Ok(())
            }
            Pattern::Target(_) => Err(JsError::new(
                "cannot bind a member expression in a declaration pattern",
            )),
        }
    }

    fn assign_pattern(&mut self, pattern: &Pattern, value: QmlValue) -> Result<(), JsError> {
        match pattern {
            Pattern::Ident(name) => {
                if !self.set_local(name, value.clone()) {
                    self.host.write_identifier(name, value)?;
                }
                Ok(())
            }
            Pattern::Default {
                pattern,
                default,
            } => {
                let value = if matches!(value, QmlValue::Undefined) {
                    self.eval_expr(default)?
                } else {
                    value
                };
                self.assign_pattern(pattern, value)
            }
            Pattern::Array { elements, rest } => {
                let items = self.iterable_items(&value)?;
                for (index, element) in elements.iter().enumerate() {
                    if let Some(element) = element {
                        let item = items.get(index).cloned().unwrap_or(QmlValue::Undefined);
                        self.assign_pattern(element, item)?;
                    }
                }
                if let Some(rest_pattern) = rest {
                    let collected: Vec<QmlValue> =
                        items.into_iter().skip(elements.len()).collect();
                    self.assign_pattern(rest_pattern, QmlValue::Array(collected))?;
                }
                Ok(())
            }
            Pattern::Object { props, rest } => {
                let mut used = Vec::new();
                for prop in props {
                    let key = match &prop.key {
                        PropKey::Static(key) => key.clone(),
                        PropKey::Computed(expr) => self.eval_expr(expr)?.to_js_string(),
                    };
                    used.push(key.clone());
                    let property_value = self.read_member(&value, &key)?;
                    self.assign_pattern(&prop.pattern, property_value)?;
                }
                if let Some(rest_pattern) = rest {
                    let mut map = BTreeMap::new();
                    if let QmlValue::Map(source) = &value {
                        for (key, entry) in source {
                            if is_internal_key(key) || used.iter().any(|used| used == key) {
                                continue;
                            }
                            map.insert(key.clone(), entry.clone());
                        }
                    }
                    self.assign_pattern(rest_pattern, QmlValue::Map(map))?;
                }
                Ok(())
            }
            Pattern::Target(target) => self.write_target(target, value),
        }
    }

    fn make_class(
        &mut self,
        name: Option<String>,
        super_value: Option<QmlValue>,
        members: &[ClassMember],
    ) -> Result<QmlValue, JsError> {
        let class_info = Rc::new(RefCell::new(ClassInfo {
            is_class: true,
            super_class: super_value,
            ..ClassInfo::default()
        }));
        let mut ctor_params = Vec::new();
        let mut ctor_body = Rc::new(Vec::new());
        let mut has_constructor = false;
        for member in members {
            if let ClassMember::Constructor(params, body) = member {
                ctor_params = params.clone();
                ctor_body = Rc::clone(body);
                has_constructor = true;
            }
        }
        class_info.borrow_mut().has_constructor = has_constructor;
        let ctor_id = self.make_closure_full(
            ctor_params,
            ctor_body,
            false,
            name.clone(),
            Some(Rc::clone(&class_info)),
        );
        let mut instance_fields = Vec::new();
        let mut static_fields: Vec<(String, Option<Expr>)> = Vec::new();
        for member in members {
            match member {
                ClassMember::Constructor(_, _) => {}
                ClassMember::Method {
                    key,
                    params,
                    body,
                    is_static,
                } => {
                    let key = self.eval_property_key_value(key)?;
                    let id = self.make_closure_full(
                        params.clone(),
                        Rc::clone(body),
                        false,
                        Some(key.clone()),
                        Some(Rc::clone(&class_info)),
                    );
                    if *is_static {
                        class_info.borrow_mut().static_methods.insert(key, id);
                    } else {
                        class_info.borrow_mut().methods.insert(key, id);
                    }
                }
                ClassMember::Getter {
                    key,
                    body,
                    is_static,
                } => {
                    let key = self.eval_property_key_value(key)?;
                    let id = self.make_closure_full(
                        Vec::new(),
                        Rc::clone(body),
                        false,
                        Some(key.clone()),
                        Some(Rc::clone(&class_info)),
                    );
                    if *is_static {
                        class_info.borrow_mut().static_getters.insert(key, id);
                    } else {
                        class_info.borrow_mut().getters.insert(key, id);
                    }
                }
                ClassMember::Setter {
                    key,
                    params,
                    body,
                    is_static,
                } => {
                    let key = self.eval_property_key_value(key)?;
                    let id = self.make_closure_full(
                        params.clone(),
                        Rc::clone(body),
                        false,
                        Some(key.clone()),
                        Some(Rc::clone(&class_info)),
                    );
                    if *is_static {
                        class_info.borrow_mut().static_setters.insert(key, id);
                    } else {
                        class_info.borrow_mut().setters.insert(key, id);
                    }
                }
                ClassMember::Field {
                    key,
                    value,
                    is_static,
                } => {
                    let key = self.eval_property_key_value(key)?;
                    if *is_static {
                        static_fields.push((key, value.clone()));
                    } else {
                        instance_fields.push((key, value.clone()));
                    }
                }
            }
        }
        class_info.borrow_mut().instance_fields = instance_fields;
        let class_value = QmlValue::Function(FunctionRef::Local(ctor_id));
        for (key, expr) in static_fields {
            let value = match expr {
                Some(expr) => self.eval_expr(&expr)?,
                None => QmlValue::Undefined,
            };
            if let Some(closure) = self.closures.borrow().get(&ctor_id) {
                closure.props.borrow_mut().insert(key, value);
            }
        }
        // Keep the class value strongly reachable through its constructor.
        let _ = class_value;
        Ok(QmlValue::Function(FunctionRef::Local(ctor_id)))
    }

    fn eval_property_key_value(&mut self, key: &PropKey) -> Result<String, JsError> {
        match key {
            PropKey::Static(key) => Ok(key.clone()),
            PropKey::Computed(expr) => Ok(self.eval_expr(expr)?.to_js_string()),
        }
    }

    fn closure_for(&self, id: u64) -> Option<Rc<Closure>> {
        self.closures.borrow().get(&id).cloned()
    }

    fn class_member_lookup(&self, class_info: &Rc<RefCell<ClassInfo>>, property: &str) -> Option<QmlValue> {
        let info = class_info.borrow();
        if let Some(id) = info.methods.get(property) {
            return Some(QmlValue::Function(FunctionRef::Local(*id)));
        }
        if let Some(expr_id) = info.getters.get(property) {
            return Some(QmlValue::Function(FunctionRef::Local(*expr_id)));
        }
        if let Some(super_value) = &info.super_class {
            if let QmlValue::Function(FunctionRef::Local(super_id)) = super_value {
                if let Some(super_closure) = self.closure_for(*super_id) {
                    if let Some(super_info) = &super_closure.class_info {
                        return self.class_member_lookup(super_info, property);
                    }
                    let proto = super_closure.prototype.borrow();
                    if let Some(value) = proto.get(property) {
                        return Some(value.clone());
                    }
                }
            } else if let QmlValue::Map(super_map) = super_value {
                if let Some(value) = super_map.get(property) {
                    return Some(value.clone());
                }
            }
        }
        None
    }

    fn class_setter_lookup(&self, class_id: u64, property: &str) -> Option<u64> {
        let closure = self.closure_for(class_id)?;
        let mut super_id = None;
        if let Some(info) = &closure.class_info {
            let borrowed = info.borrow();
            if let Some(id) = borrowed.setters.get(property) {
                return Some(*id);
            }
            if let Some(QmlValue::Function(FunctionRef::Local(id))) = &borrowed.super_class {
                super_id = Some(*id);
            }
        }
        if let Some(id) = super_id {
            return self.class_setter_lookup(id, property);
        }
        None
    }

    fn class_getter_lookup(&self, class_id: u64, property: &str) -> Option<u64> {
        let closure = self.closure_for(class_id)?;
        let mut super_id = None;
        if let Some(info) = &closure.class_info {
            let borrowed = info.borrow();
            if let Some(id) = borrowed.getters.get(property) {
                return Some(*id);
            }
            if let Some(QmlValue::Function(FunctionRef::Local(id))) = &borrowed.super_class {
                super_id = Some(*id);
            }
        }
        if let Some(id) = super_id {
            return self.class_getter_lookup(id, property);
        }
        None
    }

    fn object_property_value(
        &mut self,
        value: &QmlValue,
        key: &str,
    ) -> Result<QmlValue, JsError> {
        if let QmlValue::Map(map) = value {
            if let Some(getter) = map.get(&getter_key(key)).cloned() {
                if matches!(getter, QmlValue::Function(_)) {
                    let (result, _) = self.invoke_callable_with_this(
                        getter,
                        Vec::new(),
                        Some(value.clone()),
                    )?;
                    return Ok(result);
                }
            }
        }
        Ok(object_read_value(value, key))
    }

    fn object_static_entries(
        &mut self,
        property: &str,
        args: &[QmlValue],
    ) -> Result<QmlValue, JsError> {
        let Some(value) = args.first().cloned() else {
            return Ok(QmlValue::Array(Vec::new()));
        };
        let keys = object_own_keys(&value);
        let result = match property {
            "keys" => QmlValue::Array(
                keys.into_iter()
                    .map(QmlValue::String)
                    .collect(),
            ),
            "values" => {
                let mut values = Vec::with_capacity(keys.len());
                for key in keys {
                    values.push(self.object_property_value(&value, &key)?);
                }
                QmlValue::Array(values)
            }
            "entries" => {
                let mut entries = Vec::with_capacity(keys.len());
                for key in keys {
                    let entry = self.object_property_value(&value, &key)?;
                    entries.push(QmlValue::Array(vec![
                        QmlValue::String(key),
                        entry,
                    ]));
                }
                QmlValue::Array(entries)
            }
            _ => QmlValue::Undefined,
        };
        Ok(result)
    }

    fn json_materialize(&mut self, value: &QmlValue) -> Result<QmlValue, JsError> {
        match value {
            QmlValue::Array(values) => {
                let mut out = Vec::with_capacity(values.len());
                for item in values {
                    out.push(self.json_materialize(item)?);
                }
                Ok(QmlValue::Array(out))
            }
            QmlValue::Map(map) if !map.contains_key("__date_ms") && !map.contains_key("__regex") && !map.contains_key("__set") && !map.contains_key("__map") => {
                let keys = object_own_keys(value);
                let mut out = BTreeMap::new();
                for key in keys {
                    let item = self.object_property_value(value, &key)?;
                    out.insert(key, self.json_materialize(&item)?);
                }
                Ok(QmlValue::Map(out))
            }
            other => Ok(other.clone()),
        }
    }

    fn json_apply_replacer(
        &mut self,
        value: QmlValue,
        replacer: &QmlValue,
        key: &str,
    ) -> Result<QmlValue, JsError> {
        let (replaced, _) = self.invoke_callable_with_this(
            replacer.clone(),
            vec![
                QmlValue::String(key.to_string()),
                value.clone(),
            ],
            None,
        )?;
        match replaced {
            QmlValue::Array(values) => {
                let mut out = Vec::with_capacity(values.len());
                for (index, item) in values.into_iter().enumerate() {
                    out.push(self.json_apply_replacer(
                        item,
                        replacer,
                        &index.to_string(),
                    )?);
                }
                Ok(QmlValue::Array(out))
            }
            QmlValue::Map(map) => {
                let source = QmlValue::Map(map);
                let keys = object_own_keys(&source);
                let mut out = BTreeMap::new();
                for child_key in keys {
                    let child = self.object_property_value(&source, &child_key)?;
                    let replaced = self.json_apply_replacer(child, replacer, &child_key)?;
                    if !matches!(replaced, QmlValue::Undefined | QmlValue::Function(_)) {
                        out.insert(child_key, replaced);
                    }
                }
                Ok(QmlValue::Map(out))
            }
            other => Ok(other),
        }
    }

    fn json_filter_keys(
        value: QmlValue,
        keys: &[String],
    ) -> QmlValue {
        match value {
            QmlValue::Array(values) => QmlValue::Array(
                values
                    .into_iter()
                    .map(|item| Self::json_filter_keys(item, keys))
                    .collect(),
            ),
            QmlValue::Map(map) => {
                let mut out = BTreeMap::new();
                for key in keys {
                    if let Some(item) = map.get(key) {
                        out.insert(key.clone(), Self::json_filter_keys(item.clone(), keys));
                    }
                }
                QmlValue::Map(out)
            }
            other => other,
        }
    }

    fn json_revive(
        &mut self,
        value: QmlValue,
        reviver: &QmlValue,
        key: &str,
    ) -> Result<QmlValue, JsError> {
        let value = match value {
            QmlValue::Array(mut values) => {
                for index in 0..values.len() {
                    let revived = self.json_revive(
                        values[index].clone(),
                        reviver,
                        &index.to_string(),
                    )?;
                    values[index] = revived;
                }
                QmlValue::Array(values)
            }
            QmlValue::Map(map) => {
                let mut out = BTreeMap::new();
                for (child_key, child_value) in map {
                    let revived =
                        self.json_revive(child_value, reviver, &child_key)?;
                    if !matches!(revived, QmlValue::Undefined) {
                        out.insert(child_key, revived);
                    }
                }
                QmlValue::Map(out)
            }
            other => other,
        };
        let (result, _) = self.invoke_callable_with_this(
            reviver.clone(),
            vec![QmlValue::String(key.to_string()), value],
            None,
        )?;
        Ok(result)
    }

    fn json_stringify_call(&mut self, args: &[QmlValue]) -> Result<QmlValue, JsError> {
        let raw = args.first().cloned().unwrap_or(QmlValue::Undefined);
        let mut value = self.json_materialize(&raw)?;
        if let Some(replacer) = args.get(1) {
            match replacer {
                QmlValue::Function(_) => {
                    value = self.json_apply_replacer(value, replacer, "")?;
                }
                QmlValue::Array(keys) => {
                    let keys: Vec<String> = keys
                        .iter()
                        .map(QmlValue::to_js_string)
                        .collect();
                    value = Self::json_filter_keys(value, &keys);
                }
                _ => {}
            }
        }
        let pretty = args.get(2).and_then(|arg| match arg {
            QmlValue::Undefined => None,
            QmlValue::Number(number) => Some(QmlValue::Number(*number).to_js_string()),
            QmlValue::String(text) => Some(text.clone()),
            other => Some(other.to_js_string()),
        });
        json_stringify_value(&value, pretty.as_deref())
    }

    fn eval_in_operator(&mut self, key: &QmlValue, object: &QmlValue) -> Result<bool, JsError> {
        let key = key.to_js_string();
        let found = match object {
            QmlValue::Map(map) => {
                if map.contains_key(&key) {
                    true
                } else if let Some(QmlValue::Map(proto)) = map.get("__proto_obj") {
                    proto.contains_key(&key)
                } else {
                    false
                }
            }
            QmlValue::Array(values) => {
                key == "length"
                    || key
                        .parse::<usize>()
                        .is_ok_and(|index| index < values.len())
            }
            QmlValue::String(text) => {
                key == "length"
                    || key
                        .parse::<usize>()
                        .is_ok_and(|index| index < text.chars().count())
            }
            QmlValue::Object(id) => self.host.read_property(*id, &key).is_some(),
            QmlValue::Null | QmlValue::Undefined => {
                return Err(JsError::new(format!(
                    "cannot use 'in' operator on {}",
                    object.type_of()
                )))
            }
            _ => false,
        };
        Ok(found)
    }

    fn eval_instanceof(&mut self, left: &QmlValue, right: &QmlValue) -> Result<bool, JsError> {
        match right {
            QmlValue::Function(FunctionRef::Local(target_id)) => {
                let target_id = *target_id;
                let mut current = match left {
                    QmlValue::Map(map) => map.get("__ctor").cloned(),
                    _ => None,
                };
                let mut guard = 0usize;
                while let Some(QmlValue::Function(FunctionRef::Local(id))) = current {
                    if id == target_id {
                        return Ok(true);
                    }
                    guard += 1;
                    if guard > 128 {
                        break;
                    }
                    current = self.closure_for(id).and_then(|closure| {
                        closure.class_info.as_ref().and_then(|info| {
                            info.borrow().super_class.clone()
                        })
                    });
                }
                Ok(false)
            }
            QmlValue::Function(FunctionRef::Builtin(kind)) => Ok(match kind.as_str() {
                "Object" => matches!(
                    left,
                    QmlValue::Map(_) | QmlValue::Array(_) | QmlValue::Object(_)
                ),
                "Array" => matches!(left, QmlValue::Array(_)),
                "String" => matches!(left, QmlValue::String(_)),
                "Number" => matches!(left, QmlValue::Number(_)),
                "Boolean" => matches!(left, QmlValue::Bool(_)),
                "Function" => matches!(
                    left,
                    QmlValue::Function(_)
                ) || matches!(left, QmlValue::Map(map) if map.contains_key("__callable")),
                "Date" => matches!(left, QmlValue::Map(map) if map.contains_key("__date_ms")),
                "RegExp" => matches!(left, QmlValue::Map(map) if map.contains_key("__regex")),
                "Set" => matches!(left, QmlValue::Map(map) if map.contains_key("__set")),
                "Map" => matches!(left, QmlValue::Map(map) if map.contains_key("__map")),
                "Error" | "TypeError" | "RangeError" | "ReferenceError" | "SyntaxError"
                | "EvalError" | "URIError" => {
                    matches!(left, QmlValue::Map(map) if map.contains_key("__error_name"))
                }
                _ => false,
            }),
            _ => Ok(false),
        }
    }

    fn collect_class_fields(&self, class_id: u64, out: &mut Vec<(String, Option<Expr>)>) {
        let Some(closure) = self.closure_for(class_id) else { return };
        let super_id = if let Some(info) = &closure.class_info {
            let borrowed = info.borrow();
            match &borrowed.super_class {
                Some(QmlValue::Function(FunctionRef::Local(id))) => Some(*id),
                _ => None,
            }
        } else {
            None
        };
        if let Some(super_id) = super_id {
            self.collect_class_fields(super_id, out);
        }
        if let Some(info) = &closure.class_info {
            out.extend(info.borrow().instance_fields.clone());
        }
    }

    fn construct_value(
        &mut self,
        callee: QmlValue,
        args: Vec<QmlValue>,
    ) -> Result<QmlValue, JsError> {
        match callee {
            QmlValue::Function(FunctionRef::Local(id)) => {
                let closure = match self.closure_for(id) {
                    Some(closure) => closure,
                    None => return Err(JsError::new("unknown constructor")),
                };
                if let Some(bound) = &closure.bound {
                    let mut combined = bound.args.clone();
                    combined.extend(args);
                    return self.construct_value(bound.target.clone(), combined);
                }
                let mut instance = BTreeMap::new();
                instance.insert(
                    "__ctor".to_string(),
                    QmlValue::Function(FunctionRef::Local(id)),
                );
                let mut skip_own_constructor = false;
                if let Some(class_info) = &closure.class_info {
                    let info = class_info.borrow();
                    if !info.has_constructor {
                        if let Some(QmlValue::Function(FunctionRef::Local(super_id))) =
                            info.super_class.clone()
                        {
                            skip_own_constructor = true;
                            drop(info);
                            let (_, updated) = self.call_closure_with_this(
                                super_id,
                                args.clone(),
                                Some(QmlValue::Map(instance.clone())),
                            )?;
                            if let Some(QmlValue::Map(updated_map)) = updated {
                                instance = updated_map;
                                instance.insert(
                                    "__ctor".to_string(),
                                    QmlValue::Function(FunctionRef::Local(id)),
                                );
                            }
                        }
                    }
                }
                if closure.class_info.is_some() {
                    let mut fields = Vec::new();
                    self.collect_class_fields(id, &mut fields);
                    if !fields.is_empty() {
                        self.scopes.push(Rc::new(RefCell::new(FastMap::default())));
                        let scope = self.scopes.last().cloned().expect("class field scope");
                        scope
                            .borrow_mut()
                            .insert("this".to_string(), QmlValue::Map(instance.clone()));
                        let field_result = (|| -> Result<(), JsError> {
                            for (key, expr) in fields {
                                let value = match expr {
                                    Some(expr) => self.eval_expr(&expr)?,
                                    None => QmlValue::Undefined,
                                };
                                if let Some(QmlValue::Map(map)) = scope.borrow_mut().get_mut("this") {
                                    map.insert(key, value);
                                }
                            }
                            Ok(())
                        })();
                        let updated = scope.borrow().get("this").cloned();
                        self.scopes.pop();
                        field_result?;
                        if let Some(QmlValue::Map(map)) = updated {
                            instance = map;
                            instance.insert(
                                "__ctor".to_string(),
                                QmlValue::Function(FunctionRef::Local(id)),
                            );
                        }
                    }
                }
                if skip_own_constructor {
                    return Ok(QmlValue::Map(instance));
                }
                let (result, updated_this) = self.call_closure_with_this(
                    id,
                    args,
                    Some(QmlValue::Map(instance.clone())),
                )?;
                let final_instance = match updated_this {
                    Some(QmlValue::Map(mut map)) => {
                        map.insert(
                            "__ctor".to_string(),
                            QmlValue::Function(FunctionRef::Local(id)),
                        );
                        map
                    }
                    _ => instance,
                };
                if matches!(
                    result,
                    QmlValue::Map(_) | QmlValue::Object(_) | QmlValue::Array(_) | QmlValue::Function(_)
                ) {
                    Ok(result)
                } else {
                    Ok(QmlValue::Map(final_instance))
                }
            }
            QmlValue::Function(FunctionRef::Builtin(kind)) => {
                if kind == "Promise" {
                    let Some(executor) = args.first().cloned() else {
                        return Ok(promise_fulfilled(QmlValue::Undefined));
                    };
                    let mut resolver_map = BTreeMap::new();
                    resolver_map.insert(
                        "__promise_settle".to_string(),
                        QmlValue::String("resolve".to_string()),
                    );
                    let mut rejector_map = BTreeMap::new();
                    rejector_map.insert(
                        "__promise_settle".to_string(),
                        QmlValue::String("reject".to_string()),
                    );
                    self.promise_slot = None;
                    let call = self.invoke_callable_with_this(
                        executor,
                        vec![QmlValue::Map(resolver_map), QmlValue::Map(rejector_map)],
                        None,
                    );
                    if let Err(err) = call {
                        return Ok(promise_rejected(self.take_caught(&err)));
                    }
                    return Ok(self
                        .promise_slot
                        .take()
                        .unwrap_or_else(|| promise_fulfilled(QmlValue::Undefined)));
                }
                construct_builtin(&kind, &args, self.host.now_ms())
            }
            QmlValue::Function(FunctionRef::Qml { owner, name }) => {
                if let Some(info) = self.host.function_info(owner, &name) {
                    self.call_qml_function(&info, args)
                } else {
                    Err(JsError::new(format!("unknown function '{name}'")))
                }
            }
            other => Err(JsError::new(format!(
                "{} is not a constructor",
                other.type_of()
            ))),
        }
    }

    fn invoke_callable_with_this(
        &mut self,
        value: QmlValue,
        args: Vec<QmlValue>,
        this_arg: Option<QmlValue>,
    ) -> Result<(QmlValue, Option<QmlValue>), JsError> {
        match value {
            QmlValue::Function(FunctionRef::Qml { owner, name }) => {
                if let Some(info) = self.host.function_info(owner, &name) {
                    self.call_qml_function(&info, args).map(|value| (value, None))
                } else {
                    Err(JsError::new(format!("unknown function '{name}'")))
                }
            }
            QmlValue::Function(FunctionRef::Local(id)) => {
                self.call_closure_with_this(id, args, this_arg)
            }
            QmlValue::Function(FunctionRef::Signal { owner, signal }) => {
                self.host.emit_object_signal(owner, &signal, &args)?;
                Ok((QmlValue::Undefined, None))
            }
            QmlValue::Function(FunctionRef::Builtin(kind)) => {
                call_builtin_value(&kind, &args).map(|value| (value, None))
            }
            other => {
                // Callable objects encoded with a hidden `__callable` marker.
                if let QmlValue::Map(map) = &other {
                    if let Some(QmlValue::String(settle)) = map.get("__promise_settle") {
                        if self.promise_slot.is_none() {
                            let value = args.first().cloned().unwrap_or(QmlValue::Undefined);
                            self.promise_slot = Some(if settle == "reject" {
                                promise_rejected(value)
                            } else {
                                promise_fulfilled(value)
                            });
                        }
                        return Ok((QmlValue::Undefined, None));
                    }
                    if let Some(QmlValue::Function(func)) = map.get("__callable") {
                        return self.invoke_callable_with_this(
                            QmlValue::Function(func.clone()),
                            args,
                            this_arg,
                        );
                    }
                }
                Err(JsError::new("value is not callable"))
            }
        }
    }

    fn eval_expr(&mut self, expr: &Expr) -> Result<QmlValue, JsError> {
        crate::profile::inc(&crate::profile::INTERP_EVAL_EXPR_CALLS);
        match expr {
            Expr::Number(value) => Ok(QmlValue::Number(*value)),
            Expr::String(value) => Ok(QmlValue::String(value.clone())),
            Expr::Yield { delegate, value } => {
                let value = match value {
                    Some(expr) => self.eval_expr(expr)?,
                    None => QmlValue::Undefined,
                };
                if *delegate {
                    let items = self.iterable_items(&value)?;
                    if let Some(collector) = self.yield_stack.last_mut() {
                        collector.extend(items);
                    }
                } else if let Some(collector) = self.yield_stack.last_mut() {
                    collector.push(value);
                }
                Ok(QmlValue::Undefined)
            }
            Expr::Await(inner) => {
                let value = self.eval_expr(inner)?;
                if let QmlValue::Map(map) = &value {
                    if map.contains_key("__promise") {
                        let state = map
                            .get("__promise_state")
                            .map(QmlValue::to_js_string)
                            .unwrap_or_default();
                        let inner_value = map
                            .get("__promise_value")
                            .cloned()
                            .unwrap_or(QmlValue::Undefined);
                        if state == "rejected" {
                            return Err(self.throw_value(inner_value));
                        }
                        return Ok(inner_value);
                    }
                }
                Ok(value)
            }
            Expr::Template(parts) => {
                let mut out = String::new();
                for part in parts {
                    match part {
                        TemplatePart::Text(text) => out.push_str(text),
                        TemplatePart::Expr(expr) => {
                            let value = self.eval_expr(expr)?;
                            out.push_str(&value.to_js_string());
                        }
                    }
                }
                Ok(QmlValue::String(out))
            }
            Expr::TaggedTemplate {
                tag,
                strings,
                raw,
                exprs,
            } => {
                let mut strings_map = BTreeMap::new();
                for (index, text) in strings.iter().enumerate() {
                    strings_map.insert(index.to_string(), QmlValue::String(text.clone()));
                }
                strings_map.insert(
                    "length".to_string(),
                    QmlValue::Number(strings.len() as f64),
                );
                strings_map.insert(
                    "raw".to_string(),
                    QmlValue::Array(
                        raw.iter()
                            .map(|text| QmlValue::String(text.clone()))
                            .collect(),
                    ),
                );
                strings_map.insert("__template_strings".to_string(), QmlValue::Bool(true));
                let mut args = vec![QmlValue::Map(strings_map)];
                for expr in exprs {
                    args.push(self.eval_expr(expr)?);
                }
                let (tag_value, this_arg) = match tag.as_ref() {
                    Expr::Member { object, property } => {
                        let builtin_namespace = matches!(
                            object.as_ref(),
                            Expr::Ident(name)
                                if matches!(
                                    name.as_str(),
                                    "String" | "Math" | "JSON" | "Object" | "Array" | "Number"
                                        | "Date" | "RegExp" | "console"
                                )
                        );
                        if builtin_namespace {
                            (self.eval_expr(tag)?, None)
                        } else {
                            let receiver = self.eval_expr(object)?;
                            let function = self.read_member(&receiver, property)?;
                            (function, Some(receiver))
                        }
                    }
                    _ => (self.eval_expr(tag)?, None),
                };
                let (result, _) = self.invoke_callable_with_this(tag_value, args, this_arg)?;
                Ok(result)
            }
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
                    "Object"
                        | "Array"
                        | "Number"
                        | "String"
                        | "Boolean"
                        | "Date"
                        | "RegExp"
                        | "Error"
                        | "TypeError"
                        | "RangeError"
                        | "ReferenceError"
                        | "SyntaxError"
                        | "EvalError"
                        | "URIError"
                        | "Set"
                        | "Map"
                        | "Function"
                        | "Promise"
                        | "Symbol"
                        | "parseInt"
                        | "parseFloat"
                        | "isNaN"
                        | "isFinite"
                        | "decodeURIComponent"
                        | "encodeURIComponent"
                        | "decodeURI"
                        | "encodeURI"
                ) {
                    return Ok(QmlValue::Function(FunctionRef::Builtin(name.clone())));
                }
                if matches!(name.as_str(), "Math" | "console" | "JSON") {
                    return Ok(QmlValue::Map(BTreeMap::new()));
                }
                if name == "this" {
                    if let Some(value) = self.lookup_host_identifier("this") {
                        return Ok(value);
                    }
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
                    if let Expr::Spread(inner) = element {
                        let spread = self.eval_expr(inner)?;
                        let items = self.iterable_items(&spread)?;
                        values.extend(items);
                    } else {
                        values.push(self.eval_expr(element)?);
                    }
                }
                Ok(QmlValue::Array(values))
            }
            Expr::Spread(inner) => self.eval_expr(inner),
            Expr::Object(entries) => {
                let mut map = BTreeMap::new();
                for entry in entries {
                    match entry {
                        ObjectProp::Key(key, value_expr) => {
                            let key = self.eval_property_key_value(key)?;
                            let value = self.eval_expr(value_expr)?;
                            map.insert(key, value);
                        }
                        ObjectProp::Shorthand(name) => {
                            let value = if let Some(value) = self.lookup_local(name) {
                                value
                            } else if let Some(value) = self.lookup_host_identifier(name) {
                                value
                            } else {
                                QmlValue::Undefined
                            };
                            map.insert(name.clone(), value);
                        }
                        ObjectProp::Spread(expr) => {
                            let value = self.eval_expr(expr)?;
                            if matches!(value, QmlValue::Map(_)) {
                                for key in object_own_keys(&value) {
                                    let item = self.object_property_value(&value, &key)?;
                                    map.insert(key, item);
                                }
                            } else {
                                merge_spread_into_map(&mut map, &value);
                            }
                        }
                        ObjectProp::Getter(key, body) => {
                            let key = self.eval_property_key_value(key)?;
                            let id = self.make_closure_full(
                                Vec::new(),
                                Rc::clone(body),
                                false,
                                Some(key.clone()),
                                None,
                            );
                            map.insert(
                                getter_key(&key),
                                QmlValue::Function(FunctionRef::Local(id)),
                            );
                        }
                        ObjectProp::Setter(key, params, body) => {
                            let key = self.eval_property_key_value(key)?;
                            let id = self.make_closure_full(
                                params.clone(),
                                Rc::clone(body),
                                false,
                                Some(key.clone()),
                                None,
                            );
                            map.insert(
                                setter_key(&key),
                                QmlValue::Function(FunctionRef::Local(id)),
                            );
                        }
                        ObjectProp::Method(key, params, body) => {
                            let key = self.eval_property_key_value(key)?;
                            let id = self.make_closure_full(
                                params.clone(),
                                Rc::clone(body),
                                false,
                                Some(key.clone()),
                                None,
                            );
                            map.insert(
                                key,
                                QmlValue::Function(FunctionRef::Local(id)),
                            );
                        }
                    }
                }
                static NEXT_JS_OBJECT_ID: AtomicU64 = AtomicU64::new(1);
                map.insert(
                    "__js_id".to_string(),
                    QmlValue::Number(NEXT_JS_OBJECT_ID.fetch_add(1, Ordering::Relaxed) as f64),
                );
                Ok(QmlValue::Map(map))
            }
            Expr::Unary { op, expr } => match op {
                UnOp::Not => Ok(QmlValue::Bool(!self.eval_expr(expr)?.is_truthy())),
                UnOp::Neg => Ok(QmlValue::Number(-self.eval_expr(expr)?.to_number_js())),
                UnOp::Pos => Ok(QmlValue::Number(self.eval_expr(expr)?.to_number_js())),
                UnOp::BitNot => {
                    let value = self.eval_expr(expr)?.to_number_js();
                    Ok(QmlValue::Number(!js_to_int32(value) as f64))
                }
                UnOp::Delete => Ok(QmlValue::Bool(self.eval_delete(expr)?)),
                UnOp::Void => {
                    let _ = self.eval_expr(expr)?;
                    Ok(QmlValue::Undefined)
                }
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
                match op {
                    BinOp::In => Ok(QmlValue::Bool(self.eval_in_operator(&left, &right)?)),
                    BinOp::InstanceOf => {
                        Ok(QmlValue::Bool(self.eval_instanceof(&left, &right)?))
                    }
                    _ => Ok(eval_binary(*op, &left, &right)),
                }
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
                    if matches!(
                        name.as_str(),
                        "Object" | "Array" | "String" | "Number" | "Boolean"
                            | "Math" | "JSON" | "Date" | "RegExp" | "console" | "Promise"
                    ) && self.lookup_local(name).is_none()
                    {
                        if matches!(
                            name.as_str(),
                            "Object" | "Array" | "String" | "Number" | "Boolean"
                        ) && property == "prototype"
                        {
                            let mut map = BTreeMap::new();
                            map.insert("__proto".into(), QmlValue::String(name.clone()));
                            return Ok(QmlValue::Map(map));
                        }
                        if matches!(
                            name.as_str(),
                            "Math" | "JSON" | "Date" | "Object" | "Array" | "Number"
                                | "String" | "Boolean" | "RegExp" | "console" | "Promise"
                        ) {
                            if name == "Math" {
                                return Ok(match property.as_str() {
                                    "PI" => QmlValue::Number(std::f64::consts::PI),
                                    "E" => QmlValue::Number(std::f64::consts::E),
                                    "LN2" => QmlValue::Number(std::f64::consts::LN_2),
                                    "LN10" => QmlValue::Number(std::f64::consts::LN_10),
                                    "SQRT2" => QmlValue::Number(std::f64::consts::SQRT_2),
                                    "LOG2E" => QmlValue::Number(std::f64::consts::LOG2_E),
                                    "LOG10E" => QmlValue::Number(std::f64::consts::LOG10_E),
                                    "SQRT1_2" => QmlValue::Number(std::f64::consts::FRAC_1_SQRT_2),
                                    _ => QmlValue::Function(FunctionRef::Builtin(format!(
                                        "Math.{property}"
                                    ))),
                                });
                            }
                            if name == "console" {
                                return Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                                    "console.{property}"
                                ))));
                            }
                            if name == "Date" {
                                return Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                                    "Date.{property}"
                                ))));
                            }
                            if name == "JSON" {
                                return Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                                    "JSON.{property}"
                                ))));
                            }
                            if name == "Object" && property == "hasOwnProperty" {
                                return Ok(QmlValue::Function(FunctionRef::Builtin(
                                    "Object.hasOwnProperty".into(),
                                )));
                            }
                            if name == "Number" {
                                match property.as_str() {
                                    "MAX_SAFE_INTEGER" => {
                                        return Ok(QmlValue::Number(9_007_199_254_740_991.0))
                                    }
                                    "MIN_SAFE_INTEGER" => {
                                        return Ok(QmlValue::Number(-9_007_199_254_740_991.0))
                                    }
                                    "MAX_VALUE" => {
                                        return Ok(QmlValue::Number(f64::MAX))
                                    }
                                    "MIN_VALUE" => {
                                        return Ok(QmlValue::Number(5e-324))
                                    }
                                    "EPSILON" => {
                                        return Ok(QmlValue::Number(f64::EPSILON))
                                    }
                                    "NaN" => return Ok(QmlValue::Number(f64::NAN)),
                                    "POSITIVE_INFINITY" => {
                                        return Ok(QmlValue::Number(f64::INFINITY))
                                    }
                                    "NEGATIVE_INFINITY" => {
                                        return Ok(QmlValue::Number(f64::NEG_INFINITY))
                                    }
                                    _ => {}
                                }
                            }
                            return Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                                "{name}.{property}"
                            ))));
                        }
                    }
                }
                if let Expr::Ident(name) = object.as_ref() {
                    if let Some(value) = self.local_member_fast(name, property) {
                        return Ok(value);
                    }
                }
                let object_value = self.eval_expr(object)?;
                self.read_member(&object_value, property)
            }
            Expr::Index { object, index } => {
                if let Expr::Ident(name) = object.as_ref() {
                    if self.local_is_indexable(name) && expr_is_pure_index(index) {
                        let index_value = self.eval_expr(index)?;
                        if let Some(value) = self.local_index_fast(name, &index_value) {
                            return Ok(value);
                        }
                        if let Some(object_value) = self.lookup_local(name) {
                            return self.read_index(&object_value, &index_value);
                        }
                    }
                }
                if matches!(object.as_ref(), Expr::Member { .. }) {
                    let index_value = self.eval_expr(index)?;
                    let key = index_value.to_js_string();
                    if let Some(value) = self.try_read_nested_object_map(object, &key)? {
                        return Ok(value);
                    }
                }
                let object_value = self.eval_expr(object)?;
                let index_value = self.eval_expr(index)?;
                self.read_index(&object_value, &index_value)
            }
            Expr::Call { callee, args } => self.eval_call(callee, args),
            Expr::Regex(pattern, flags) => Ok(regex_to_qml(pattern, flags)),
            Expr::FunctionExpr {
                params,
                body,
                arrow,
                generator,
                is_async,
                name,
            } => {
                let id = self.make_closure_full_gen(
                    params.clone(),
                    Rc::clone(body),
                    *arrow,
                    name.clone(),
                    None,
                    *generator,
                    *is_async,
                );
                Ok(QmlValue::Function(FunctionRef::Local(id)))
            }
            Expr::ClassExpr {
                name,
                super_class,
                members,
            } => {
                let super_value = match super_class {
                    Some(expr) => Some(self.eval_expr(expr)?),
                    None => None,
                };
                self.make_class(name.clone(), super_value, members)
            }
            Expr::OptionalChain { base, steps } => self.eval_optional_chain(base, steps),
            Expr::New { callee, args } => {
                let values = self.eval_args(args)?;
                if let Expr::Ident(name) = callee.as_ref() {
                    if self.lookup_local(name).is_none() {
                        match name.as_str() {
                            "Date" => return Ok(make_date(&values, self.host.now_ms())),
                            "Array" => {
                                return Ok(construct_array(&values));
                            }
                            "RegExp" => return Ok(regex_from_constructor_args(&values)),
                            "Error" | "TypeError" | "RangeError" | "ReferenceError"
                            | "SyntaxError" | "EvalError" | "URIError" => {
                                let message = values
                                    .first()
                                    .map(QmlValue::to_js_string)
                                    .unwrap_or_default();
                                return Ok(make_error_value(name, &message));
                            }
                            "Set" => return Ok(construct_set(&values)),
                            "Map" => return Ok(construct_map_collection(&values)),
                            "String" => {
                                return Ok(QmlValue::String(
                                    values
                                        .first()
                                        .map(QmlValue::to_js_string)
                                        .unwrap_or_default(),
                                ))
                            }
                            "Number" => {
                                return Ok(QmlValue::Number(
                                    values.first().map(QmlValue::to_number_js).unwrap_or(0.0),
                                ))
                            }
                            "Boolean" => {
                                return Ok(QmlValue::Bool(
                                    values.first().is_some_and(QmlValue::is_truthy),
                                ))
                            }
                            "Object" => {
                                return Ok(values
                                    .first()
                                    .cloned()
                                    .unwrap_or_else(|| QmlValue::Map(BTreeMap::new())))
                            }
                            _ => {}
                        }
                    }
                }
                let callee_value = self.eval_expr(callee)?;
                self.construct_value(callee_value, values)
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
                if is_array_method(property) {
                    return Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                        "Array.{property}"
                    ))));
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
                if is_string_method(property) {
                    return Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                        "String.{property}"
                    ))));
                }
                Ok(QmlValue::Undefined)
            }
            QmlValue::Map(map) => {
                // Fast path for ordinary own data properties. Accessors live
                // under reserved `__get:p`/`__set:p` keys.
                if !is_internal_key(property) {
                    if let Some(value) = map.get(property) {
                        return Ok(value.clone());
                    }
                    if !map.keys().any(|key| is_internal_key(key)) {
                        return Ok(match property {
                            "toString" => QmlValue::Function(FunctionRef::Builtin(
                                "Object.toString".into(),
                            )),
                            "valueOf" => QmlValue::Function(FunctionRef::Builtin(
                                "Object.valueOf".into(),
                            )),
                            "hasOwnProperty" => QmlValue::Function(FunctionRef::Builtin(
                                "Object.hasOwnProperty".into(),
                            )),
                            "propertyIsEnumerable" => QmlValue::Function(FunctionRef::Builtin(
                                "Object.propertyIsEnumerable".into(),
                            )),
                            _ => QmlValue::Undefined,
                        });
                    }
                }
                if let Some(QmlValue::String(pattern)) = map.get("__regex") {
                    let flags = map
                        .get("__flags")
                        .map(QmlValue::to_js_string)
                        .unwrap_or_default();
                    let value = match property {
                        "source" => QmlValue::String(pattern.clone()),
                        "flags" => QmlValue::String(flags.clone()),
                        "global" => QmlValue::Bool(flags.contains('g')),
                        "ignoreCase" => QmlValue::Bool(flags.contains('i')),
                        "multiline" => QmlValue::Bool(flags.contains('m')),
                        "dotAll" => QmlValue::Bool(flags.contains('s')),
                        "sticky" => QmlValue::Bool(flags.contains('y')),
                        "unicode" => QmlValue::Bool(flags.contains('u')),
                        "lastIndex" => map
                            .get("__last_index")
                            .cloned()
                            .unwrap_or(QmlValue::Number(0.0)),
                        other if is_regex_method(other) => {
                            QmlValue::Function(FunctionRef::Builtin(format!("RegExp.{other}")))
                        }
                        _ => QmlValue::Undefined,
                    };
                    return Ok(value);
                }
                if map.contains_key("__date_ms") {
                    if let Some(value) = date_property_value(map, property) {
                        return Ok(value);
                    }
                    if is_date_method(property) {
                        return Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                            "Date.{property}"
                        ))));
                    }
                }
                if map.contains_key("__promise")
                    && matches!(property, "then" | "catch" | "finally")
                {
                    return Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                        "Promise.{property}"
                    ))));
                }
                if map.contains_key("__iterator") {
                    if matches!(property, "next" | "return" | "throw") {
                        return Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                            "Iterator.{property}"
                        ))));
                    }
                }
                if map.contains_key("__set") {
                    if property == "size" {
                        let len = match map.get("__set") {
                            Some(QmlValue::Array(values)) => values.len(),
                            _ => 0,
                        };
                        return Ok(QmlValue::Number(len as f64));
                    }
                    if is_set_method(property) {
                        return Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                            "Set.{property}"
                        ))));
                    }
                }
                if map.contains_key("__map") {
                    if property == "size" {
                        let len = match map.get("__map") {
                            Some(QmlValue::Array(values)) => values.len(),
                            _ => 0,
                        };
                        return Ok(QmlValue::Number(len as f64));
                    }
                    if is_map_method(property) {
                        return Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                            "Map.{property}"
                        ))));
                    }
                }
                if map.contains_key("__error_name") {
                    match property {
                        "toString" => {
                            return Ok(QmlValue::Function(FunctionRef::Builtin(
                                "Error.toString".into(),
                            )))
                        }
                        "stack" => return Ok(QmlValue::String(String::new())),
                        _ => {}
                    }
                }
                if let Some(getter) = map.get(&getter_key(property)).cloned() {
                    if matches!(getter, QmlValue::Function(_)) {
                        let (value, _) = self.invoke_callable_with_this(
                            getter,
                            Vec::new(),
                            Some(object.clone()),
                        )?;
                        return Ok(value);
                    }
                }
                if let Some(value) = map.get(property) {
                    if !is_internal_key(property) {
                        return Ok(value.clone());
                    }
                }
                if let Some(QmlValue::Map(proto)) = map.get("__proto_obj") {
                    let proto_value = QmlValue::Map(proto.clone());
                    let value = self.read_member(&proto_value, property)?;
                    if !matches!(value, QmlValue::Undefined) {
                        return Ok(value);
                    }
                }
                if let Some(QmlValue::String(proto)) = map.get("__proto") {
                    return Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                        "{proto}.{property}"
                    ))));
                }
                if let Some(QmlValue::Function(FunctionRef::Local(class_id))) =
                    map.get("__ctor")
                {
                    if property == "constructor" {
                        return Ok(QmlValue::Function(FunctionRef::Local(*class_id)));
                    }
                    if let Some(getter_id) = self.class_getter_lookup(*class_id, property) {
                        let (value, _) = self.call_closure_with_this(
                            getter_id,
                            Vec::new(),
                            Some(object.clone()),
                        )?;
                        return Ok(value);
                    }
                    if let Some(closure) = self.closure_for(*class_id) {
                        if let Some(info) = &closure.class_info {
                            if let Some(value) = self.class_member_lookup(info, property) {
                                return Ok(value);
                            }
                        }
                        if let Some(value) = closure.prototype.borrow().get(property) {
                            return Ok(value.clone());
                        }
                    }
                }
                let value = match property {
                    "toString" => QmlValue::Function(FunctionRef::Builtin(
                        "Object.toString".into(),
                    )),
                    "valueOf" => QmlValue::Function(FunctionRef::Builtin(
                        "Object.valueOf".into(),
                    )),
                    "hasOwnProperty" => QmlValue::Function(FunctionRef::Builtin(
                        "Object.hasOwnProperty".into(),
                    )),
                    "propertyIsEnumerable" => QmlValue::Function(FunctionRef::Builtin(
                        "Object.propertyIsEnumerable".into(),
                    )),
                    _ => QmlValue::Undefined,
                };
                Ok(value)
            }
            QmlValue::Function(FunctionRef::Local(id)) => {
                let Some(closure) = self.closure_for(*id) else {
                    return Ok(QmlValue::Undefined);
                };
                match property {
                    "prototype" => {
                        let mut map = closure.prototype.borrow().clone();
                        if let Some(info) = &closure.class_info {
                            let info = info.borrow();
                            for (key, method_id) in &info.methods {
                                map.insert(
                                    key.clone(),
                                    QmlValue::Function(FunctionRef::Local(*method_id)),
                                );
                            }
                            for (key, getter_id) in &info.getters {
                                map.insert(
                                    key.clone(),
                                    QmlValue::Function(FunctionRef::Local(*getter_id)),
                                );
                            }
                        }
                        map.insert(
                            "constructor".to_string(),
                            QmlValue::Function(FunctionRef::Local(*id)),
                        );
                        return Ok(QmlValue::Map(map));
                    }
                    "name" => {
                        return Ok(QmlValue::String(
                            closure.name.clone().unwrap_or_default(),
                        ))
                    }
                    "length" => return Ok(QmlValue::Number(closure.params.len() as f64)),
                    "call" | "apply" | "bind" => {
                        return Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                            "Function.{property}"
                        ))))
                    }
                    _ => {}
                }
                if let Some(info) = &closure.class_info {
                    let getter_id = info.borrow().static_getters.get(property).copied();
                    if let Some(getter_id) = getter_id {
                        let (value, _) = self.call_closure_with_this(
                            getter_id,
                            Vec::new(),
                            Some(QmlValue::Function(FunctionRef::Local(*id))),
                        )?;
                        return Ok(value);
                    }
                    let method_id = info.borrow().static_methods.get(property).copied();
                    if let Some(method_id) = method_id {
                        return Ok(QmlValue::Function(FunctionRef::Local(method_id)));
                    }
                }
                if let Some(value) = closure.props.borrow().get(property) {
                    return Ok(value.clone());
                }
                if let Some(value) = closure.prototype.borrow().get(property) {
                    return Ok(value.clone());
                }
                Ok(QmlValue::Undefined)
            }
            QmlValue::Function(FunctionRef::Builtin(_)) => Ok(QmlValue::Undefined),
            QmlValue::Function(FunctionRef::Qml { owner, name }) => Ok(self
                .host
                .read_property(*owner, property)
                .filter(|_| name.is_empty())
                .unwrap_or(QmlValue::Undefined)),
            QmlValue::Function(FunctionRef::Signal { owner, signal }) => match property {
                "connect" | "disconnect" | "call" | "apply" => Ok(QmlValue::Function(
                    FunctionRef::Builtin(format!("Signal.{property}")),
                )),
                _ => {
                    let _ = (owner, signal);
                    Ok(QmlValue::Undefined)
                }
            },
            QmlValue::Number(_) => {
                if is_number_method(property) {
                    Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                        "Number.{property}"
                    ))))
                } else {
                    Ok(QmlValue::Undefined)
                }
            }
            QmlValue::Bool(_) => {
                if matches!(property, "toString" | "valueOf") {
                    Ok(QmlValue::Function(FunctionRef::Builtin(format!(
                        "Boolean.{property}"
                    ))))
                } else {
                    Ok(QmlValue::Undefined)
                }
            }
            QmlValue::Null => Err(JsError::new(format!(
                "cannot read property '{property}' of null"
            ))),
            QmlValue::Undefined => Err(JsError::new(format!(
                "cannot read property '{property}' of undefined"
            ))),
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
                    let key = index.to_js_string();
                    if key == "length" {
                        return Ok(QmlValue::Number(values.len() as f64));
                    }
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
            QmlValue::Map(_) => {
                let key = index.to_js_string();
                self.read_member(object, &key)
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
                if let Expr::Ident(name) = object.as_ref() {
                    if let Some(value) = self.local_member_fast(name, property) {
                        return Ok(value);
                    }
                }
                let object_value = self.eval_expr(object)?;
                self.read_member(&object_value, property)
            }
            AssignTarget::Index { object, index } => {
                let object_value = self.eval_expr(object)?;
                let index_value = self.eval_expr(index)?;
                self.read_index(&object_value, &index_value)
            }
            AssignTarget::Pattern(_) => Err(JsError::new("cannot read destructuring target")),
        }
    }

    fn set_map_property(
        &mut self,
        mut map: BTreeMap<String, QmlValue>,
        property: &str,
        value: QmlValue,
    ) -> Result<BTreeMap<String, QmlValue>, JsError> {
        if !map.keys().any(|key| is_internal_key(key)) {
            map.insert(property.to_string(), value);
            return Ok(map);
        }
        let frozen = map.get("__frozen").is_some_and(QmlValue::is_truthy);
        let sealed = map.get("__sealed").is_some_and(QmlValue::is_truthy);
        let extensible = !map.get("__extensible").is_some_and(|v| !v.is_truthy())
            && !frozen
            && !sealed;
        let exists = map.contains_key(property)
            || map.contains_key(&getter_key(property))
            || map.contains_key(&setter_key(property));
        if frozen && exists {
            return Ok(map);
        }
        if !extensible && !exists {
            return Ok(map);
        }
        if frozen && !exists {
            return Ok(map);
        }
        if map.contains_key("__regex") && property == "lastIndex" {
            let index = value.to_number_js().max(0.0).trunc();
            map.insert("__last_index".to_string(), QmlValue::Number(index));
            return Ok(map);
        }
        if let Some(setter) = map.get(&setter_key(property)).cloned() {
            if matches!(setter, QmlValue::Function(_)) {
                let (_, updated) = self.invoke_callable_with_this(
                    setter,
                    vec![value],
                    Some(QmlValue::Map(map.clone())),
                )?;
                if let Some(QmlValue::Map(updated_map)) = updated {
                    return Ok(updated_map);
                }
                return Ok(map);
            }
        }
        if let Some(QmlValue::Function(FunctionRef::Local(class_id))) =
            map.get("__ctor").cloned()
        {
            if let Some(setter_id) = self.class_setter_lookup(class_id, property) {
                let (_, updated) = self.call_closure_with_this(
                    setter_id,
                    vec![value],
                    Some(QmlValue::Map(map.clone())),
                )?;
                if let Some(QmlValue::Map(updated_map)) = updated {
                    return Ok(updated_map);
                }
                return Ok(map);
            }
        }
        map.insert(property.to_string(), value);
        Ok(map)
    }

    /// Try an in-place `root.map[key] = value` mutation when `object_expr` is
    /// a member chain rooted at a QML object. Avoids cloning a growing map on
    /// every entry (icon/desktop index builds) and avoids spurious property
    /// change notifications.
    fn try_update_nested_object_map(
        &mut self,
        object_expr: &Expr,
        key: &str,
        value: QmlValue,
    ) -> Result<bool, JsError> {
        if let Expr::Member { object, property } = object_expr {
            let base = self.eval_expr(object)?;
            if let QmlValue::Object(id) = base {
                return self.host.update_object_map_property(id, property, key, value);
            }
        }
        Ok(false)
    }

    /// Fast `root.map[key]` read that avoids cloning the whole map.
    fn try_read_nested_object_map(
        &mut self,
        object_expr: &Expr,
        key: &str,
    ) -> Result<Option<QmlValue>, JsError> {
        if let Expr::Member { object, property } = object_expr {
            let base = self.eval_expr(object)?;
            if let QmlValue::Object(id) = base {
                return self.host.read_object_map_entry(id, property, key);
            }
        }
        Ok(None)
    }

    fn write_target(&mut self, target: &AssignTarget, value: QmlValue) -> Result<(), JsError> {
        match target {
            AssignTarget::Ident(name) => {
                if self.set_local(name, value.clone()) {
                    return Ok(());
                }
                self.host.write_identifier(name, value)
            }
            AssignTarget::Pattern(pattern) => self.assign_pattern(pattern, value),
            AssignTarget::Member { object, property } => {
                // Fast in-place mutation for plain JS objects and arrays held
                // in a local slot, avoiding a deep clone per assignment.
                if let Expr::Ident(name) = object.as_ref() {
                    if let Some(scope) = self.local_scope(name) {
                        let mut borrowed = scope.borrow_mut();
                        if let Some(slot) = borrowed.get_mut(name) {
                            match slot {
                                QmlValue::Map(map)
                                    if !map.keys().any(|key| is_internal_key(key)) =>
                                {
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
                // `Ctor.prototype.name = value` and `fn.name = value`.
                if let Expr::Member {
                    object: base_object,
                    property: prototype_property,
                } = object.as_ref()
                {
                    if prototype_property == "prototype" {
                        if let Expr::Ident(base_name) = base_object.as_ref() {
                            if let Some(QmlValue::Function(FunctionRef::Local(id))) =
                                self.lookup_local(base_name)
                            {
                                if let Some(closure) = self.closure_for(id) {
                                    closure
                                        .prototype
                                        .borrow_mut()
                                        .insert(property.clone(), value);
                                    return Ok(());
                                }
                            }
                        }
                    }
                }
                if let Expr::Ident(name) = object.as_ref() {
                    if let Some(current) = self.lookup_local(name) {
                        match current {
                            QmlValue::Map(map) => {
                                let updated = self.set_map_property(map, property, value)?;
                                if let Some(scope) = self.local_scope(name) {
                                    scope
                                        .borrow_mut()
                                        .insert(name.clone(), QmlValue::Map(updated));
                                }
                                return Ok(());
                            }
                            QmlValue::Array(mut values) => {
                                if property == "length" {
                                    let len = value.to_number_js().max(0.0) as usize;
                                    values.resize(len, QmlValue::Undefined);
                                } else if let Some(index) = parse_index(property) {
                                    if values.len() <= index {
                                        values.resize(index + 1, QmlValue::Undefined);
                                    }
                                    values[index] = value;
                                } else {
                                    return Ok(());
                                }
                                if let Some(scope) = self.local_scope(name) {
                                    scope.borrow_mut().insert(
                                        name.clone(),
                                        QmlValue::Array(values),
                                    );
                                }
                                return Ok(());
                            }
                            QmlValue::Function(FunctionRef::Local(id)) => {
                                if let Some(closure) = self.closure_for(id) {
                                    let static_setter = closure
                                        .class_info
                                        .as_ref()
                                        .and_then(|info| {
                                            info.borrow().static_setters.get(property).copied()
                                        });
                                    if let Some(setter_id) = static_setter {
                                        let _ = self.call_closure_with_this(
                                            setter_id,
                                            vec![value],
                                            Some(QmlValue::Function(FunctionRef::Local(id))),
                                        )?;
                                        return Ok(());
                                    }
                                    closure.props.borrow_mut().insert(property.clone(), value);
                                }
                                return Ok(());
                            }
                            _ => {}
                        }
                    }
                }
                if self.try_update_nested_object_map(object, property, value.clone())? {
                    return Ok(());
                }
                let object_value = self.eval_expr(object)?;
                match object_value {
                    QmlValue::Object(id) => self
                        .host
                        .write_property(id, property, value)
                        .map_err(|err| err),
                    QmlValue::Map(map) => {
                        let updated = self.set_map_property(map, property, value.clone())?;
                        if let Ok(target) = expr_to_target(*object.clone()) {
                            self.write_target(&target, QmlValue::Map(updated))?;
                            return Ok(());
                        }
                        if let Expr::Ident(identifier) = object.as_ref() {
                            let _ = self
                                .host
                                .update_map_property(identifier, property, value)?;
                        }
                        Ok(())
                    }
                    QmlValue::Array(mut values) => {
                        if property == "length" {
                            let len = value.to_number_js().max(0.0) as usize;
                            values.resize(len, QmlValue::Undefined);
                        } else if let Some(index) = parse_index(property) {
                            if values.len() <= index {
                                values.resize(index + 1, QmlValue::Undefined);
                            }
                            values[index] = value;
                        } else {
                            return Ok(());
                        }
                        if let Ok(target) = expr_to_target(*object.clone()) {
                            self.write_target(&target, QmlValue::Array(values))?;
                        }
                        Ok(())
                    }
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
                let key = index_value.to_js_string();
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
                                QmlValue::Map(map)
                                    if !map.keys().any(|key| is_internal_key(key)) =>
                                {
                                    map.insert(key, value);
                                    return Ok(());
                                }
                                _ => {}
                            }
                        }
                    }
                }
                if let Expr::Ident(name) = object.as_ref() {
                    if let Some(current) = self.lookup_local(name) {
                        match current {
                            QmlValue::Array(mut values) => {
                                if let Some(i) = index_to_usize(&index_value) {
                                    if values.len() <= i {
                                        values.resize(i + 1, QmlValue::Undefined);
                                    }
                                    values[i] = value;
                                    if let Some(scope) = self.local_scope(name) {
                                        scope.borrow_mut().insert(
                                            name.clone(),
                                            QmlValue::Array(values),
                                        );
                                    }
                                    return Ok(());
                                }
                            }
                            QmlValue::Map(map) => {
                                let updated = self.set_map_property(map, &key, value)?;
                                if let Some(scope) = self.local_scope(name) {
                                    scope
                                        .borrow_mut()
                                        .insert(name.clone(), QmlValue::Map(updated));
                                }
                                return Ok(());
                            }
                            _ => {}
                        }
                    }
                }
                if let Expr::Ident(identifier) = object.as_ref() {
                    if self
                        .host
                        .update_map_property(identifier, &key, value.clone())?
                    {
                        return Ok(());
                    }
                }
                if self.try_update_nested_object_map(object, &key, value.clone())? {
                    return Ok(());
                }
                let object_value = self.eval_expr(object)?;
                match object_value {
                    QmlValue::Object(id) => self.host.write_property(id, &key, value),
                    QmlValue::Map(map) => {
                        let updated = self.set_map_property(map, &key, value)?;
                        if let Ok(target) = expr_to_target(*object.clone()) {
                            self.write_target(&target, QmlValue::Map(updated))?;
                        }
                        Ok(())
                    }
                    QmlValue::Array(mut values) => {
                        if let Some(i) = index_to_usize(&index_value) {
                            if values.len() <= i {
                                values.resize(i + 1, QmlValue::Undefined);
                            }
                            values[i] = value;
                        }
                        if let Ok(target) = expr_to_target(*object.clone()) {
                            self.write_target(&target, QmlValue::Array(values))?;
                        }
                        Ok(())
                    }
                    QmlValue::Null => Err(JsError::new("cannot set property of null")),
                    QmlValue::Undefined => Err(JsError::new("cannot set property of undefined")),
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
            AssignOp::Pow => QmlValue::Number(
                current.to_number_js().powf(right.to_number_js()),
            ),
            AssignOp::BitXor => QmlValue::Number(
                (js_to_int32(current.to_number_js()) ^ js_to_int32(right.to_number_js())) as f64,
            ),
            AssignOp::BitAnd => QmlValue::Number(
                (js_to_int32(current.to_number_js()) & js_to_int32(right.to_number_js())) as f64,
            ),
            AssignOp::BitOr => QmlValue::Number(
                (js_to_int32(current.to_number_js()) | js_to_int32(right.to_number_js())) as f64,
            ),
            AssignOp::Shl => QmlValue::Number(
                (js_to_int32(current.to_number_js())
                    << (right.to_number_js() as u32 & 31)) as f64,
            ),
            AssignOp::Shr => QmlValue::Number(
                (js_to_int32(current.to_number_js())
                    >> (right.to_number_js() as u32 & 31)) as f64,
            ),
            AssignOp::UShr => QmlValue::Number(
                ((js_to_int32(current.to_number_js()) as u32)
                    >> (right.to_number_js() as u32 & 31)) as f64,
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
                if matches!(
                    namespace.as_str(),
                    "Math" | "console" | "Date" | "Qt" | "Array" | "Number" | "Object"
                        | "String" | "JSON" | "Promise"
                ) && self.lookup_local(namespace).is_none()
                {
                    match namespace.as_str() {
                        "Math" => {
                            let args = self.eval_args(args_expr)?;
                            return eval_math(property, &args);
                        }
                        "Promise" => {
                            let args = self.eval_args(args_expr)?;
                            return call_promise_static(property, &args);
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
                            let text = args
                                .first()
                                .map(QmlValue::to_js_string)
                                .unwrap_or_default();
                            return Ok(QmlValue::Number(
                                parse_iso_date_ms(&text).unwrap_or(f64::NAN),
                            ));
                        }
                        "Qt" if property == "callLater" => {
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
                        "Array" => {
                            let args = self.eval_args(args_expr)?;
                            match property.as_str() {
                                "isArray" => {
                                    return Ok(QmlValue::Bool(matches!(
                                        args.first(),
                                        Some(QmlValue::Array(_))
                                    )))
                                }
                                "of" => return Ok(QmlValue::Array(args)),
                                "from" => return self.array_from_call(&args),
                                _ => {}
                            }
                        }
                        "Number" => {
                            let args = self.eval_args(args_expr)?;
                            match property.as_str() {
                                "isFinite" => {
                                    return Ok(QmlValue::Bool(
                                        args.first()
                                            .and_then(QmlValue::as_f64)
                                            .is_some_and(f64::is_finite),
                                    ))
                                }
                                "isInteger" | "isSafeInteger" => {
                                    let safe = property == "isSafeInteger";
                                    return Ok(QmlValue::Bool(args
                                        .first()
                                        .and_then(QmlValue::as_f64)
                                        .is_some_and(|value| {
                                            value.is_finite()
                                                && value.fract() == 0.0
                                                && (!safe || value.abs() <= 9_007_199_254_740_991.0)
                                        })));
                                }
                                "isNaN" => {
                                    return Ok(QmlValue::Bool(matches!(
                                        args.first(),
                                        Some(QmlValue::Number(value)) if value.is_nan()
                                    )))
                                }
                                "parseInt" => {
                                    return Ok(QmlValue::Number(js_parse_int(&args)))
                                }
                                "parseFloat" => {
                                    return Ok(QmlValue::Number(js_parse_float(&args)))
                                }
                                _ => {}
                            }
                        }
                        "Object" => {
                            let args = self.eval_args(args_expr)?;
                            if matches!(property.as_str(), "keys" | "values" | "entries") {
                                return self.object_static_entries(property, &args);
                            }
                            if property == "assign" {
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
                                for source in args.iter().skip(1).cloned().collect::<Vec<_>>() {
                                    if let QmlValue::Map(_) = &source {
                                        for key in object_own_keys(&source) {
                                            let value = self.object_property_value(&source, &key)?;
                                            result.insert(key, value);
                                        }
                                    } else {
                                        merge_spread_into_map(&mut result, &source);
                                    }
                                }
                                if matches!(
                                    args_expr.first(),
                                    Some(Expr::Ident(_) | Expr::Member { .. } | Expr::Index { .. })
                                ) {
                                    if let Ok(target) = expr_to_target(args_expr[0].clone()) {
                                        let _ = self.write_target(
                                            &target,
                                            QmlValue::Map(result.clone()),
                                        );
                                    }
                                }
                                return Ok(QmlValue::Map(result));
                            }
                            if matches!(property.as_str(), "freeze" | "seal" | "preventExtensions") {
                                let result = call_object_static(property, &args)?;
                                if matches!(
                                    args_expr.first(),
                                    Some(Expr::Ident(_) | Expr::Member { .. } | Expr::Index { .. })
                                ) {
                                    if let Ok(target) = expr_to_target(args_expr[0].clone()) {
                                        let _ = self.write_target(&target, result.clone());
                                    }
                                }
                                return Ok(result);
                            }
                            if property == "defineProperty" {
                                let result = self.object_define_property(&args)?;
                                if matches!(
                                    args_expr.first(),
                                    Some(Expr::Ident(_) | Expr::Member { .. } | Expr::Index { .. })
                                ) {
                                    if let Ok(target) = expr_to_target(args_expr[0].clone()) {
                                        let _ = self.write_target(
                                            &target,
                                            QmlValue::Map(result.clone()),
                                        );
                                    }
                                }
                                return Ok(QmlValue::Map(result));
                            }
                            return call_object_static(property, &args);
                        }
                        "String" => {
                            let args = self.eval_args(args_expr)?;
                            match property.as_str() {
                                "fromCharCode" => {
                                    let text: String = args
                                        .iter()
                                        .map(QmlValue::to_number_js)
                                        .map(|code| {
                                            char::from_u32((code as i64 & 0xffff) as u32)
                                                .unwrap_or('\u{fffd}')
                                        })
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
                                "raw" => {
                                    let parts_opt = match args.first() {
                                        Some(QmlValue::Array(parts)) => Some(parts.clone()),
                                        Some(QmlValue::Map(map)) => {
                                            if let Some(QmlValue::Array(raw)) = map.get("raw") {
                                                Some(raw.clone())
                                            } else {
                                                let len = map
                                                    .get("length")
                                                    .and_then(QmlValue::as_f64)
                                                    .unwrap_or(0.0) as usize;
                                                Some(
                                                    (0..len)
                                                        .map(|i| {
                                                            map.get(&i.to_string())
                                                                .cloned()
                                                                .unwrap_or(QmlValue::Undefined)
                                                        })
                                                        .collect(),
                                                )
                                            }
                                        }
                                        _ => None,
                                    };
                                    if let Some(parts) = parts_opt {
                                        let mut out = String::new();
                                        if let Some(first) = parts.first() {
                                            out.push_str(&first.to_js_string());
                                        }
                                        for (index, part) in parts.iter().skip(1).enumerate() {
                                            if let Some(arg) = args.get(index + 1) {
                                                out.push_str(&arg.to_js_string());
                                            }
                                            out.push_str(&part.to_js_string());
                                        }
                                        return Ok(QmlValue::String(out));
                                    }
                                }
                                _ => {}
                            }
                        }
                        "JSON" => {
                            let args = self.eval_args(args_expr)?;
                            return match property.as_str() {
                                "stringify" => self.json_stringify_call(&args),
                                "parse" => {
                                    let text = args
                                        .first()
                                        .map(QmlValue::to_js_string)
                                        .unwrap_or_default();
                                    let parsed = json_parse(&text)?;
                                    if let Some(reviver @ QmlValue::Function(_)) = args.get(1) {
                                        self.json_revive(parsed, reviver, "")
                                    } else {
                                        Ok(parsed)
                                    }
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
        }

        if let Expr::FunctionExpr {
            params,
            body,
            arrow,
            generator,
            is_async,
            name,
        } = callee
        {
            let args = self.eval_args(args_expr)?;
            let id = self.make_closure_full_gen(
                params.clone(),
                Rc::clone(body),
                *arrow,
                name.clone(),
                None,
                *generator,
                *is_async,
            );
            return self.call_closure(id, args);
        }

        if let Expr::Ident(name) = callee {
            if matches!(name.as_str(), "Proxy" | "import") && self.lookup_local(name).is_none() {
                return Err(JsError::new(format!(
                    "{name} is not supported by MiniJs"
                )));
            }
            if name == "Function" && self.lookup_local(name).is_none() {
                let args = self.eval_args(args_expr)?;
                let (body_source, param_args) = match args.split_last() {
                    Some((last, rest)) => (last.to_js_string(), rest),
                    None => (String::new(), &[][..]),
                };
                let mut params = Vec::new();
                for arg in param_args {
                    for piece in arg.to_js_string().split(',') {
                        let piece = piece.trim();
                        if !piece.is_empty() {
                            params.push(Param {
                                pattern: Pattern::Ident(piece.to_string()),
                                rest: false,
                            });
                        }
                    }
                }
                let program = cached_program(&self.cache, &self.pointer_cache, &body_source)?;
                let id = self.make_closure_full(
                    params,
                    Rc::new((*program).clone()),
                    false,
                    Some("anonymous".to_string()),
                    None,
                );
                return Ok(QmlValue::Function(FunctionRef::Local(id)));
            }
            if name == "super" {
                if let Some(QmlValue::Function(FunctionRef::Local(super_id))) =
                    self.lookup_local("super")
                {
                    let args = self.eval_args(args_expr)?;
                    let this_value = self
                        .lookup_local("this")
                        .unwrap_or(QmlValue::Undefined);
                    let (result, updated) = self.call_closure_with_this(
                        super_id,
                        args,
                        Some(this_value),
                    )?;
                    if let Some(updated_this) = updated {
                        if let Some(scope) = self.local_scope("this") {
                            scope.borrow_mut().insert("this".to_string(), updated_this);
                        }
                    }
                    return Ok(result);
                }
            }
            if let Some(value) = self.lookup_local(name) {
                let args = self.eval_args(args_expr)?;
                if matches!(value, QmlValue::Function(FunctionRef::Local(id)) if {
                    self.closure_for(id).and_then(|c| c.class_info.clone()).is_some_and(|ci| ci.borrow().is_class)
                }) {
                    return Err(self.throw_value(make_error_value(
                        "TypeError",
                        &format!("Class constructor {name} cannot be invoked without 'new'"),
                    )));
                }
                return self.invoke_value(value, args);
            }
            let args_for_builtin = self.eval_args(args_expr)?;
            if let Some(result) = builtin_call(name, &args_for_builtin, self.host.now_ms()) {
                return Ok(result);
            }
            if let Some(result) = self.host.call_global_function(name, &args_for_builtin) {
                return result;
            }
            if self.host.call_signal(name, &args_for_builtin) {
                return Ok(QmlValue::Undefined);
            }
            if let Some(result) = self.host.call_scope_method(name, &args_for_builtin) {
                return result;
            }
            if let Some(info) = self.host.lookup_function(name) {
                return self.call_qml_function(&info, args_for_builtin);
            }
            if let Some(value) = self.lookup_host_identifier(name) {
                if matches!(value, QmlValue::Function(_)) {
                    return self.invoke_value(value, args_for_builtin);
                }
            }
            return Err(JsError::new(format!("unknown function '{name}'")));
        }

        if let Expr::Member { object, property } = callee {
            if let Expr::Ident(base_name) = object.as_ref() {
                if base_name == "super" {
                    if let Some(QmlValue::Function(FunctionRef::Local(super_id))) =
                        self.lookup_local("super")
                    {
                        let member = self.closure_for(super_id).and_then(|closure| {
                            if let Some(info) = &closure.class_info {
                                self.class_member_lookup(info, property)
                            } else {
                                closure.prototype.borrow().get(property).cloned()
                            }
                        });
                        if let Some(func) = member {
                            let args = self.eval_args(args_expr)?;
                            let this_value = self
                                .lookup_local("this")
                                .unwrap_or(QmlValue::Undefined);
                            let (result, updated) = self.invoke_callable_with_this(
                                func,
                                args,
                                Some(this_value),
                            )?;
                            if let Some(updated_this) = updated {
                                if let Some(scope) = self.local_scope("this") {
                                    scope
                                        .borrow_mut()
                                        .insert("this".to_string(), updated_this);
                                }
                            }
                            return Ok(result);
                        }
                    }
                }
            }
            if matches!(
                property.as_str(),
                "push" | "pop" | "shift" | "unshift" | "splice" | "reverse" | "fill" | "copyWithin"
            ) {
                if let Some(result) = self.try_mutate_array_method(object, property, args_expr)? {
                    return Ok(result);
                }
            }
            if property == "call" {
                let receiver = self.eval_expr(object)?;
                if let Some(result) = self.try_prototype_call_value(&receiver, args_expr)? {
                    return Ok(result);
                }
                let args = self.eval_args(args_expr)?;
                return self.finish_member_call(object, receiver, property, args);
            }
            let receiver = self.eval_expr(object)?;
            let args = self.eval_args(args_expr)?;
            self.finish_member_call(object, receiver, property, args)
        } else {
            let callee_value = self.eval_expr(callee)?;
            let args = self.eval_args(args_expr)?;
            self.invoke_value(callee_value, args)
        }
    }

    fn finish_member_call(
        &mut self,
        object: &Expr,
        mut receiver: QmlValue,
        property: &str,
        args: Vec<QmlValue>,
    ) -> Result<QmlValue, JsError> {
        let write_back = match &receiver {
            QmlValue::Array(_) => matches!(
                property,
                "push" | "pop" | "shift" | "unshift" | "splice" | "reverse" | "sort" | "fill" | "copyWithin"
            ),
            QmlValue::Map(map) => {
                map.contains_key("__date_ms")
                    || map.contains_key("__set")
                    || map.contains_key("__map")
                    || map.contains_key("__ctor")
                    || map.contains_key("__regex")
                    || map.contains_key("__iterator")
                    || matches!(map.get(property), Some(QmlValue::Function(_)))
            }
            _ => false,
        };
        let result = self.call_method_on_value_mut(&mut receiver, property, args)?;
        if write_back {
            if let Ok(target) = expr_to_target(object.clone()) {
                let _ = self.write_target(&target, receiver);
            }
        }
        Ok(result)
    }

    fn array_from_call(&mut self, args: &[QmlValue]) -> Result<QmlValue, JsError> {
        let source = args.first().cloned().unwrap_or(QmlValue::Undefined);
        let mut items = if let QmlValue::Map(map) = &source {
            if !map.contains_key("__set") && !map.contains_key("__map") {
                if let Some(QmlValue::Number(length)) = map.get("length") {
                    let mut out = Vec::new();
                    for index in 0..(length.max(0.0) as usize).min(100_000) {
                        out.push(
                            map.get(&index.to_string())
                                .cloned()
                                .unwrap_or(QmlValue::Undefined),
                        );
                    }
                    out
                } else {
                    self.iterable_items(&source).unwrap_or_default()
                }
            } else {
                self.iterable_items(&source).unwrap_or_default()
            }
        } else {
            self.iterable_items(&source).unwrap_or_default()
        };
        if let Some(callback) = args.get(1).cloned() {
            if matches!(callback, QmlValue::Function(_)) {
                let this_arg = args.get(2).cloned();
                let mut mapped = Vec::with_capacity(items.len());
                for (index, item) in items.into_iter().enumerate() {
                    let (value, _) = self.invoke_callable_with_this(
                        callback.clone(),
                        vec![item, QmlValue::Number(index as f64)],
                        this_arg.clone(),
                    )?;
                    mapped.push(value);
                }
                items = mapped;
            }
        }
        Ok(QmlValue::Array(items))
    }

    fn object_define_property(
        &mut self,
        args: &[QmlValue],
    ) -> Result<BTreeMap<String, QmlValue>, JsError> {
        let mut target = match args.first() {
            Some(QmlValue::Map(map)) => map.clone(),
            _ => BTreeMap::new(),
        };
        let key = args.get(1).map(QmlValue::to_js_string).unwrap_or_default();
        let descriptor = args.get(2).cloned().unwrap_or(QmlValue::Undefined);
        if let QmlValue::Map(descriptor) = descriptor {
            let enumerable = descriptor
                .get("enumerable")
                .is_some_and(QmlValue::is_truthy);
            if enumerable {
                target.remove(&non_enumerable_key(&key));
            } else {
                target.insert(non_enumerable_key(&key), QmlValue::Bool(true));
            }
            if let Some(getter) = descriptor.get("get").cloned() {
                target.insert(getter_key(&key), getter);
            }
            if let Some(setter) = descriptor.get("set").cloned() {
                target.insert(setter_key(&key), setter);
            }
            if let Some(value) = descriptor.get("value").cloned() {
                target.remove(&getter_key(&key));
                target.remove(&setter_key(&key));
                target.insert(key, value);
            }
        } else {
            target.insert(key, descriptor);
        }
        Ok(target)
    }

    fn invoke_value(&mut self, value: QmlValue, args: Vec<QmlValue>) -> Result<QmlValue, JsError> {
        if let QmlValue::Map(map) = &value {
            if let Some(QmlValue::Function(func)) = map.get("__callable") {
                let func = QmlValue::Function(func.clone());
                return self
                    .invoke_callable_with_this(func, args, None)
                    .map(|(value, _)| value);
            }
        }
        self.invoke_callable_with_this(value, args, None)
            .map(|(value, _)| value)
    }

    fn call_method_on_value_mut(
        &mut self,
        receiver: &mut QmlValue,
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
                    let this_arg = args.first().cloned().unwrap_or(QmlValue::Undefined);
                    let rest = if args.is_empty() { Vec::new() } else { args[1..].to_vec() };
                    let value = QmlValue::Function(FunctionRef::Signal {
                        owner: *owner,
                        signal: signal.clone(),
                    });
                    let _ = this_arg;
                    self.invoke_value(value, rest)
                }
                "apply" => {
                    let applied = args.get(1).cloned().unwrap_or(QmlValue::Undefined);
                    let rest = self.iterable_items(&applied).unwrap_or_default();
                    let value = QmlValue::Function(FunctionRef::Signal {
                        owner: *owner,
                        signal: signal.clone(),
                    });
                    self.invoke_value(value, rest)
                }
                _ => Err(JsError::new(format!(
                    "'{property}' is not a function on signal"
                ))),
            },
            QmlValue::Function(FunctionRef::Local(id)) => {
                let id = *id;
                let closure = self.closure_for(id);
                match property {
                    "call" => {
                        let this_arg = args.first().cloned().unwrap_or(QmlValue::Undefined);
                        let rest = if args.is_empty() { Vec::new() } else { args[1..].to_vec() };
                        let (value, _) = self.call_closure_with_this(id, rest, Some(this_arg))?;
                        return Ok(value);
                    }
                    "apply" => {
                        let this_arg = args.first().cloned().unwrap_or(QmlValue::Undefined);
                        let applied = args.get(1).cloned().unwrap_or(QmlValue::Undefined);
                        let rest = self.iterable_items(&applied).unwrap_or_default();
                        let (value, _) = self.call_closure_with_this(id, rest, Some(this_arg))?;
                        return Ok(value);
                    }
                    "bind" => {
                        let this_arg = args.first().cloned().unwrap_or(QmlValue::Undefined);
                        let bound_args = if args.is_empty() { Vec::new() } else { args[1..].to_vec() };
                        let bound_id = self.make_bound_closure(
                            QmlValue::Function(FunctionRef::Local(id)),
                            this_arg,
                            bound_args,
                        );
                        return Ok(QmlValue::Function(FunctionRef::Local(bound_id)));
                    }
                    _ => {}
                }
                if let Some(closure) = closure {
                    if let Some(info) = &closure.class_info {
                        let method_id = info.borrow().static_methods.get(property).copied();
                        if let Some(method_id) = method_id {
                            let (value, _) = self.call_closure_with_this(
                                method_id,
                                args,
                                Some(receiver.clone()),
                            )?;
                            return Ok(value);
                        }
                    }
                    if let Some(value) = closure.props.borrow().get(property).cloned() {
                        if matches!(value, QmlValue::Function(_)) {
                            let (value, _) = self.invoke_callable_with_this(
                                value,
                                args,
                                Some(receiver.clone()),
                            )?;
                            return Ok(value);
                        }
                    }
                }
                Err(JsError::new(format!(
                    "'{property}' is not a function on function"
                )))
            }
            QmlValue::Function(FunctionRef::Builtin(kind)) => {
                let kind = kind.clone();
                match property {
                    "call" => {
                        let this_arg = args.first().cloned().unwrap_or(QmlValue::Undefined);
                        let rest = if args.is_empty() { Vec::new() } else { args[1..].to_vec() };
                        if kind.contains('.') {
                            // Prototype/static builtins invoked through `.call` are handled
                            // by `try_prototype_call`; fall back to calling the builtin.
                        }
                        match &this_arg {
                            QmlValue::String(value)
                                if kind == "String.call" || kind.starts_with("String.") =>
                            {
                                let method = kind.split_once('.').map(|(_, m)| m).unwrap_or("");
                                if is_string_method(method) {
                                    return self.call_string_method_value(
                                        value.clone(),
                                        method,
                                        rest,
                                    );
                                }
                            }
                            _ => {}
                        }
                        if kind == "Function.call" || kind.is_empty() {
                            return Ok(QmlValue::Undefined);
                        }
                        return call_builtin_value(&kind, &rest);
                    }
                    "apply" => {
                        let applied = args.get(1).cloned().unwrap_or(QmlValue::Undefined);
                        let rest = self.iterable_items(&applied).unwrap_or_default();
                        if kind.starts_with("Math.") {
                            return eval_math(kind.trim_start_matches("Math."), &rest);
                        }
                        if kind.starts_with("String.") {
                            let this_arg = args.first().cloned().unwrap_or(QmlValue::Undefined);
                            if let QmlValue::String(text) = this_arg {
                                return self.call_string_method_value(
                                    text,
                                    kind.trim_start_matches("String."),
                                    rest,
                                );
                            }
                        }
                        if kind.starts_with("Array.") {
                            let this_arg = args.first().cloned().unwrap_or(QmlValue::Undefined);
                            if let QmlValue::Array(values) = this_arg {
                                return call_array_method(&values, kind.trim_start_matches("Array."), &rest);
                            }
                        }
                        return call_builtin_value(&kind, &rest);
                    }
                    "bind" => {
                        let this_arg = args.first().cloned().unwrap_or(QmlValue::Undefined);
                        let bound_args = if args.is_empty() { Vec::new() } else { args[1..].to_vec() };
                        let bound_id = self.make_bound_closure(
                            QmlValue::Function(FunctionRef::Builtin(kind)),
                            this_arg,
                            bound_args,
                        );
                        return Ok(QmlValue::Function(FunctionRef::Local(bound_id)));
                    }
                    _ => {}
                }
                call_builtin_value(&kind, &args)
            }
            QmlValue::String(value) => {
                let value = value.clone();
                self.call_string_method_value(value, property, args)
            }
            QmlValue::Array(values) => {
                if is_callback_method(property) {
                    if let Some(callback) = args.first().cloned() {
                        if matches!(callback, QmlValue::Function(_)) {
                            if property == "sort" {
                                let mut sorted = values.clone();
                                let mut swapped = true;
                                while swapped {
                                    swapped = false;
                                    for index in 0..sorted.len().saturating_sub(1) {
                                        let (cmp, _) = self.invoke_callable_with_this(
                                            callback.clone(),
                                            vec![
                                                sorted[index].clone(),
                                                sorted[index + 1].clone(),
                                            ],
                                            None,
                                        )?;
                                        if cmp.to_number_js() > 0.0 {
                                            sorted.swap(index, index + 1);
                                            swapped = true;
                                        }
                                    }
                                }
                                *values = sorted;
                                return Ok(QmlValue::Array(values.clone()));
                            }
                            return self.call_array_callback_values(values, property, &args);
                        }
                    }
                }
                if matches!(
                    property,
                    "push" | "pop" | "shift" | "unshift" | "splice" | "reverse" | "sort" | "fill" | "copyWithin"
                ) {
                    return mutate_array_in_place(values, property, &args);
                }
                call_array_method(values, property, &args)
            }
            QmlValue::Number(value) => call_number_method(*value, property, &args),
            QmlValue::Bool(value) => call_bool_method(*value, property, &args),
            QmlValue::Map(map) => {
                if map.contains_key("__promise") {
                    let promise_map = map.clone();
                    return self.call_promise_method(&promise_map, property, &args);
                }
                if map.contains_key("__regex_match") && property == "join" {
                    let len = map
                        .get("length")
                        .and_then(QmlValue::as_f64)
                        .unwrap_or(0.0) as usize;
                    let sep = args
                        .first()
                        .map(QmlValue::to_js_string)
                        .unwrap_or_else(|| ",".to_string());
                    let parts: Vec<String> = (0..len)
                        .map(|i| {
                            map.get(&i.to_string())
                                .map(|v| match v {
                                    QmlValue::Undefined | QmlValue::Null => String::new(),
                                    other => other.to_js_string(),
                                })
                                .unwrap_or_default()
                        })
                        .collect();
                    return Ok(QmlValue::String(parts.join(&sep)));
                }
                if map.contains_key("__template_strings") && property == "join" {
                    let len = map
                        .get("length")
                        .and_then(QmlValue::as_f64)
                        .unwrap_or(0.0) as usize;
                    let sep = args
                        .first()
                        .map(QmlValue::to_js_string)
                        .unwrap_or_else(|| ",".to_string());
                    let parts: Vec<String> = (0..len)
                        .map(|i| {
                            map.get(&i.to_string())
                                .map(QmlValue::to_js_string)
                                .unwrap_or_default()
                        })
                        .collect();
                    return Ok(QmlValue::String(parts.join(&sep)));
                }
                if map.contains_key("__iterator") {
                    return self.call_iterator_method(map, property, &args);
                }
                if map.contains_key("__regex") {
                    return call_regex_method_mut(map, property, &args, &self.regex_cache);
                }
                if map.contains_key("__date_ms") {
                    if let Some(new_ms) = date_set_ms(map, property, &args)? {
                        map.insert("__date_ms".into(), QmlValue::Number(new_ms));
                        return Ok(QmlValue::Number(new_ms));
                    }
                    return call_date_method(map, property, &args);
                }
                if map.contains_key("__set") {
                    return self.call_set_method(map, property, &args);
                }
                if map.contains_key("__map") {
                    return self.call_map_method(map, property, &args);
                }
                if map.contains_key("__error_name") {
                    match property {
                        "toString" => return Ok(QmlValue::String(QmlValue::Map(map.clone()).to_js_string())),
                        _ => {}
                    }
                }
                if let Some(value) = map.get(property).cloned() {
                    if matches!(value, QmlValue::Function(_)) {
                        let (result, updated) = self.invoke_callable_with_this(
                            value,
                            args,
                            Some(QmlValue::Map(map.clone())),
                        )?;
                        if let Some(QmlValue::Map(updated_map)) = updated {
                            *map = updated_map;
                        }
                        return Ok(result);
                    }
                }
                if let Some(QmlValue::Function(FunctionRef::Local(class_id))) =
                    map.get("__ctor").cloned()
                {
                    if let Some(closure) = self.closure_for(class_id) {
                        if let Some(info) = &closure.class_info {
                            let method_id = info.borrow().methods.get(property).copied();
                            if let Some(method_id) = method_id {
                                let (result, updated) = self.call_closure_with_this(
                                    method_id,
                                    args,
                                    Some(QmlValue::Map(map.clone())),
                                )?;
                                if let Some(QmlValue::Map(updated_map)) = updated {
                                    *map = updated_map;
                                }
                                return Ok(result);
                            }
                            // A getter that returns a function may be called.
                            let getter_id = info.borrow().getters.get(property).copied();
                            if let Some(getter_id) = getter_id {
                                let (value, _) = self.call_closure_with_this(
                                    getter_id,
                                    Vec::new(),
                                    Some(QmlValue::Map(map.clone())),
                                )?;
                                if matches!(value, QmlValue::Function(_)) {
                                    return self.invoke_value(value, args);
                                }
                            }
                        }
                        if let Some(value) = closure.prototype.borrow().get(property).cloned() {
                            if matches!(value, QmlValue::Function(_)) {
                                let (result, updated) = self.invoke_callable_with_this(
                                    value,
                                    args,
                                    Some(QmlValue::Map(map.clone())),
                                )?;
                                if let Some(QmlValue::Map(updated_map)) = updated {
                                    *map = updated_map;
                                }
                                return Ok(result);
                            }
                        }
                    }
                }
                match property {
                    "toString" => return Ok(QmlValue::String("[object Object]".into())),
                    "valueOf" => return Ok(QmlValue::Map(map.clone())),
                    "hasOwnProperty" => {
                        let key = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                        return Ok(QmlValue::Bool(map.contains_key(&key)));
                    }
                    "propertyIsEnumerable" => {
                        let key = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                        return Ok(QmlValue::Bool(
                            map.contains_key(&key) && !is_internal_key(&key),
                        ));
                    }
                    _ => {}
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

    fn call_promise_method(
        &mut self,
        map: &BTreeMap<String, QmlValue>,
        property: &str,
        args: &[QmlValue],
    ) -> Result<QmlValue, JsError> {
        let state = map
            .get("__promise_state")
            .map(QmlValue::to_js_string)
            .unwrap_or_else(|| "fulfilled".to_string());
        let value = map
            .get("__promise_value")
            .cloned()
            .unwrap_or(QmlValue::Undefined);
        let is_rejected = state == "rejected";
        match property {
            "then" => {
                let callback = if is_rejected {
                    args.get(1).cloned()
                } else {
                    args.first().cloned()
                };
                if let Some(cb) = callback {
                    if !matches!(cb, QmlValue::Undefined | QmlValue::Null) {
                        let result = self.invoke_callable_with_this(cb, vec![value], None);
                        return Ok(match result {
                            Ok((resolved, _)) => match resolved {
                                QmlValue::Map(m) if m.contains_key("__promise") => {
                                    QmlValue::Map(m)
                                }
                                other => promise_fulfilled(other),
                            },
                            Err(err) => promise_rejected(self.take_caught(&err)),
                        });
                    }
                }
                Ok(QmlValue::Map(map.clone()))
            }
            "catch" => {
                if is_rejected {
                    if let Some(cb) = args.first().cloned() {
                        if !matches!(cb, QmlValue::Undefined | QmlValue::Null) {
                            let result = self.invoke_callable_with_this(cb, vec![value], None);
                            return Ok(match result {
                                Ok((resolved, _)) => match resolved {
                                    QmlValue::Map(m) if m.contains_key("__promise") => {
                                        QmlValue::Map(m)
                                    }
                                    other => promise_fulfilled(other),
                                },
                                Err(err) => promise_rejected(self.take_caught(&err)),
                            });
                        }
                    }
                }
                Ok(QmlValue::Map(map.clone()))
            }
            "finally" => {
                if let Some(cb) = args.first().cloned() {
                    if !matches!(cb, QmlValue::Undefined | QmlValue::Null) {
                        let _ = self.invoke_callable_with_this(cb, Vec::new(), None);
                    }
                }
                Ok(QmlValue::Map(map.clone()))
            }
            other => Err(JsError::new(format!(
                "Promise.{other} is not supported by MiniJs"
            ))),
        }
    }

    fn run_generator_map(
        &mut self,
        map: &mut BTreeMap<String, QmlValue>,
    ) -> Result<(), JsError> {
        if map
            .get("__gen_started")
            .is_some_and(QmlValue::is_truthy)
        {
            return Ok(());
        }
        let Some(id) = map.get("__gen_closure").and_then(QmlValue::as_f64) else {
            return Ok(());
        };
        let id = id as u64;
        let args = match map.get("__gen_args") {
            Some(QmlValue::Array(values)) => values.clone(),
            _ => Vec::new(),
        };
        let this_val = match map.get("__gen_this") {
            Some(QmlValue::Undefined) | None => None,
            Some(value) => Some(value.clone()),
        };
        map.insert("__gen_started".to_string(), QmlValue::Bool(true));
        let old_runner = self.generator_runner;
        self.generator_runner = Some(id);
        self.yield_stack.push(Vec::new());
        let result = self.call_closure_with_this(id, args, this_val);
        let yields = self.yield_stack.pop().unwrap_or_default();
        self.generator_runner = old_runner;
        let (return_value, _) = result?;
        map.insert("__iter_items".to_string(), QmlValue::Array(yields));
        map.insert("__gen_return".to_string(), return_value);
        Ok(())
    }

    fn call_iterator_method(
        &mut self,
        map: &mut BTreeMap<String, QmlValue>,
        property: &str,
        args: &[QmlValue],
    ) -> Result<QmlValue, JsError> {
        if map.contains_key("__gen_closure") {
            self.run_generator_map(map)?;
        }
        let items = match map.get("__iter_items") {
            Some(QmlValue::Array(values)) => values.clone(),
            _ => Vec::new(),
        };
        let mut index = map
            .get("__iter_index")
            .and_then(QmlValue::as_f64)
            .unwrap_or(0.0)
            .max(0.0) as usize;
        let done_object = |value: QmlValue, done: bool| {
            let mut out = BTreeMap::new();
            out.insert("value".to_string(), value);
            out.insert("done".to_string(), QmlValue::Bool(done));
            QmlValue::Map(out)
        };
        match property {
            "next" => {
                if index < items.len() {
                    let value = items[index].clone();
                    index += 1;
                    map.insert("__iter_index".to_string(), QmlValue::Number(index as f64));
                    Ok(done_object(value, false))
                } else {
                    let return_value = if map.get("__gen_return").is_some()
                        && !map
                            .get("__gen_return_taken")
                            .is_some_and(QmlValue::is_truthy)
                    {
                        map.insert("__gen_return_taken".to_string(), QmlValue::Bool(true));
                        map.get("__gen_return").cloned().unwrap_or(QmlValue::Undefined)
                    } else {
                        QmlValue::Undefined
                    };
                    Ok(done_object(return_value, true))
                }
            }
            "return" => {
                map.insert(
                    "__iter_index".to_string(),
                    QmlValue::Number(items.len() as f64),
                );
                Ok(done_object(
                    args.first().cloned().unwrap_or(QmlValue::Undefined),
                    true,
                ))
            }
            "throw" => {
                map.insert(
                    "__iter_index".to_string(),
                    QmlValue::Number(items.len() as f64),
                );
                Err(JsError::new(
                    args.first()
                        .map(QmlValue::to_js_string)
                        .unwrap_or_else(|| "iterator throw".to_string()),
                ))
            }
            other => Err(JsError::new(format!(
                "Iterator.{other} is not supported by MiniJs"
            ))),
        }
    }

    fn call_set_method(
        &mut self,
        map: &mut BTreeMap<String, QmlValue>,
        property: &str,
        args: &[QmlValue],
    ) -> Result<QmlValue, JsError> {
        let mut items = match map.get("__set") {
            Some(QmlValue::Array(values)) => values.clone(),
            _ => Vec::new(),
        };
        let result = match property {
            "add" => {
                if let Some(value) = args.first().cloned() {
                    if !items.iter().any(|existing| same_value_zero(existing, &value)) {
                        items.push(value);
                    }
                }
                map.insert("__set".into(), QmlValue::Array(items));
                return Ok(QmlValue::Map(map.clone()));
            }
            "has" => {
                let probe = args.first().cloned().unwrap_or(QmlValue::Undefined);
                QmlValue::Bool(items.iter().any(|existing| same_value_zero(existing, &probe)))
            }
            "delete" => {
                let probe = args.first().cloned().unwrap_or(QmlValue::Undefined);
                let before = items.len();
                items.retain(|existing| !same_value_zero(existing, &probe));
                map.insert("__set".into(), QmlValue::Array(items));
                QmlValue::Bool(map.get("__set").and_then(QmlValue::as_array).map(|v| v.len()) != Some(before))
            }
            "clear" => {
                map.insert("__set".into(), QmlValue::Array(Vec::new()));
                QmlValue::Undefined
            }
            "values" | "keys" => make_js_iterator(items),
            "entries" => make_js_iterator(
                items
                    .into_iter()
                    .map(|item| QmlValue::Array(vec![item.clone(), item]))
                    .collect(),
            ),
            "forEach" => {
                if let Some(callback) = args.first().cloned() {
                    let set_self = QmlValue::Map(map.clone());
                    for item in items {
                        self.invoke_value(
                            callback.clone(),
                            vec![item.clone(), item, set_self.clone()],
                        )?;
                    }
                }
                QmlValue::Undefined
            }
            _ => {
                return Err(JsError::new(format!(
                    "Set.{property} is not supported by MiniJs"
                )))
            }
        };
        Ok(result)
    }

    fn call_map_method(
        &mut self,
        map: &mut BTreeMap<String, QmlValue>,
        property: &str,
        args: &[QmlValue],
    ) -> Result<QmlValue, JsError> {
        let mut entries = match map.get("__map") {
            Some(QmlValue::Array(values)) => values.clone(),
            _ => Vec::new(),
        };
        let find_entry = |entries: &[QmlValue], key: &QmlValue| -> Option<usize> {
            entries.iter().position(|entry| {
                matches!(entry, QmlValue::Array(items) if items.first().is_some_and(|k| same_value_zero(k, key)))
            })
        };
        let result = match property {
            "set" => {
                let key = args.first().cloned().unwrap_or(QmlValue::Undefined);
                let value = args.get(1).cloned().unwrap_or(QmlValue::Undefined);
                if let Some(index) = find_entry(&entries, &key) {
                    entries[index] = QmlValue::Array(vec![key, value]);
                } else {
                    entries.push(QmlValue::Array(vec![key, value]));
                }
                map.insert("__map".into(), QmlValue::Array(entries));
                return Ok(QmlValue::Map(map.clone()));
            }
            "get" => {
                let key = args.first().cloned().unwrap_or(QmlValue::Undefined);
                find_entry(&entries, &key)
                    .and_then(|index| match &entries[index] {
                        QmlValue::Array(items) => items.get(1).cloned(),
                        _ => None,
                    })
                    .unwrap_or(QmlValue::Undefined)
            }
            "has" => {
                let key = args.first().cloned().unwrap_or(QmlValue::Undefined);
                QmlValue::Bool(find_entry(&entries, &key).is_some())
            }
            "delete" => {
                let key = args.first().cloned().unwrap_or(QmlValue::Undefined);
                let before = entries.len();
                entries.retain(|entry| {
                    !matches!(entry, QmlValue::Array(items) if items.first().is_some_and(|k| same_value_zero(k, &key)))
                });
                let removed = entries.len() != before;
                map.insert("__map".into(), QmlValue::Array(entries));
                QmlValue::Bool(removed)
            }
            "clear" => {
                map.insert("__map".into(), QmlValue::Array(Vec::new()));
                QmlValue::Undefined
            }
            "keys" => make_js_iterator(
                entries
                    .into_iter()
                    .filter_map(|entry| match entry {
                        QmlValue::Array(items) => items.into_iter().next(),
                        _ => None,
                    })
                    .collect(),
            ),
            "values" => make_js_iterator(
                entries
                    .into_iter()
                    .filter_map(|entry| match entry {
                        QmlValue::Array(items) => items.into_iter().nth(1),
                        _ => None,
                    })
                    .collect(),
            ),
            "entries" => make_js_iterator(entries),
            "forEach" => {
                if let Some(callback) = args.first().cloned() {
                    for entry in entries {
                        if let QmlValue::Array(items) = entry {
                            if items.len() >= 2 {
                                self.invoke_value(
                                    callback.clone(),
                                    vec![items[1].clone(), items[0].clone(), QmlValue::Map(map.clone())],
                                )?;
                            }
                        }
                    }
                }
                QmlValue::Undefined
            }
            _ => {
                return Err(JsError::new(format!(
                    "Map.{property} is not supported by MiniJs"
                )))
            }
        };
        Ok(result)
    }

    fn eval_args(&mut self, args_expr: &[Expr]) -> Result<Vec<QmlValue>, JsError> {
        let mut args = Vec::with_capacity(args_expr.len());
        for arg in args_expr {
            if let Expr::Spread(inner) = arg {
                let spread = self.eval_expr(inner)?;
                let items = self.iterable_items(&spread)?;
                args.extend(items);
            } else {
                args.push(self.eval_expr(arg)?);
            }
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
                let matches = if global {
                    regex_all_hits(&regex, value, 0)
                } else {
                    regex.captures(value, 0, false).into_iter().collect()
                };
                let mut out = String::new();
                let mut last = 0usize;
                for hit in matches {
                    if hit.start_byte < last {
                        continue;
                    }
                    out.push_str(&value[last..hit.start_byte]);
                    let offset = value[..hit.start_byte].chars().count() as f64;
                    let mut call_args = Vec::with_capacity(hit.groups.len() + 3);
                    call_args.push(QmlValue::String(hit.whole.clone()));
                    for group in &hit.groups {
                        call_args.push(match group {
                            Some(text) => QmlValue::String(text.clone()),
                            None => QmlValue::Undefined,
                        });
                    }
                    call_args.push(QmlValue::Number(offset));
                    call_args.push(QmlValue::String(value.to_string()));
                    let replacement = self
                        .invoke_value(callback.clone(), call_args)?
                        .to_js_string();
                    out.push_str(&replacement);
                    last = hit.end_byte;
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
        let this_arg = if method == "reduce" || method == "reduceRight" {
            args.get(2).cloned()
        } else {
            args.get(1).cloned()
        };
        let snapshot = QmlValue::Array(values.to_vec());
        let result = match method {
            "map" | "flatMap" => {
                let mut out = Vec::with_capacity(values.len());
                for (index, value) in values.iter().enumerate() {
                    let (mapped, _) = self.invoke_callable_with_this(
                        callback.clone(),
                        vec![
                            value.clone(),
                            QmlValue::Number(index as f64),
                            snapshot.clone(),
                        ],
                        this_arg.clone(),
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
                    let (keep, _) = self.invoke_callable_with_this(
                        callback.clone(),
                        vec![
                            value.clone(),
                            QmlValue::Number(index as f64),
                            snapshot.clone(),
                        ],
                        this_arg.clone(),
                    )?;
                    if keep.is_truthy() {
                        out.push(value.clone());
                    }
                }
                QmlValue::Array(out)
            }
            "forEach" => {
                for (index, value) in values.iter().enumerate() {
                    self.invoke_callable_with_this(
                        callback.clone(),
                        vec![
                            value.clone(),
                            QmlValue::Number(index as f64),
                            snapshot.clone(),
                        ],
                        this_arg.clone(),
                    )?;
                }
                QmlValue::Undefined
            }
            "some" | "every" | "find" | "findIndex" | "findLast" | "findLastIndex" => {
                let mut outcome = if method == "every" {
                    QmlValue::Bool(true)
                } else if method == "find" || method == "findLast" {
                    QmlValue::Undefined
                } else if method == "findIndex" || method == "findLastIndex" {
                    QmlValue::Number(-1.0)
                } else {
                    QmlValue::Bool(false)
                };
                let reverse = method == "findLast" || method == "findLastIndex";
                let indices: Vec<usize> = if reverse {
                    (0..values.len()).rev().collect()
                } else {
                    (0..values.len()).collect()
                };
                for index in indices {
                    let value = &values[index];
                    let (keep, _) = self.invoke_callable_with_this(
                        callback.clone(),
                        vec![
                            value.clone(),
                            QmlValue::Number(index as f64),
                            snapshot.clone(),
                        ],
                        this_arg.clone(),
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
                        "find" | "findLast" => {
                            if truthy {
                                outcome = value.clone();
                                break;
                            }
                        }
                        "findIndex" | "findLastIndex" => {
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
            "reduce" | "reduceRight" => {
                let reverse = method == "reduceRight";
                let indices: Vec<usize> = if reverse {
                    (0..values.len()).rev().collect()
                } else {
                    (0..values.len()).collect()
                };
                let (mut acc, start_pos) = if args.len() >= 2 {
                    (args[1].clone(), 0usize)
                } else if let Some(first_index) = indices.first().copied() {
                    (values[first_index].clone(), 1usize)
                } else {
                    return Err(JsError::new("reduce of empty array with no initial value"));
                };
                for &index in indices.iter().skip(start_pos) {
                    let value = &values[index];
                    let (next, _) = self.invoke_callable_with_this(
                        callback.clone(),
                        vec![
                            acc,
                            value.clone(),
                            QmlValue::Number(index as f64),
                            snapshot.clone(),
                        ],
                        this_arg.clone(),
                    )?;
                    acc = next;
                }
                acc
            }
            "sort" => {
                let mut sorted = values.to_vec();
                let mut swapped = true;
                while swapped {
                    swapped = false;
                    for index in 0..sorted.len().saturating_sub(1) {
                        let (cmp, _) = self.invoke_callable_with_this(
                            callback.clone(),
                            vec![sorted[index].clone(), sorted[index + 1].clone()],
                            this_arg.clone(),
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
                                if map.get("__frozen").is_some_and(QmlValue::is_truthy)
                                    || map.get("__sealed").is_some_and(QmlValue::is_truthy)
                                {
                                    return Ok(false);
                                }
                                map.remove(property);
                                map.remove(&getter_key(property));
                                map.remove(&setter_key(property));
                                map.remove(&non_enumerable_key(property));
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
                                    if map.get("__frozen").is_some_and(QmlValue::is_truthy)
                                        || map.get("__sealed").is_some_and(QmlValue::is_truthy)
                                    {
                                        return Ok(false);
                                    }
                                    map.remove(&key);
                                    map.remove(&getter_key(&key));
                                    map.remove(&setter_key(&key));
                                    map.remove(&non_enumerable_key(&key));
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
                        if *call_optional {
                            let member = self.read_member(&current, property)?;
                            if member.is_nullish() {
                                return Ok(QmlValue::Undefined);
                            }
                        }
                        let evaluated = self.eval_args(args)?;
                        current = self.call_method_on_value_mut(&mut current, property, evaluated)?;
                        index += 2;
                        continue;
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
                        if *call_optional {
                            let member = self.read_index(&current, &key)?;
                            if member.is_nullish() {
                                return Ok(QmlValue::Undefined);
                            }
                        }
                        let evaluated = self.eval_args(args)?;
                        current = self.call_method_on_value_mut(
                            &mut current,
                            &key.to_js_string(),
                            evaluated,
                        )?;
                        index += 2;
                        continue;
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

    fn try_prototype_call_value(
        &mut self,
        receiver_value: &QmlValue,
        args_expr: &[Expr],
    ) -> Result<Option<QmlValue>, JsError> {
        let kind = match receiver_value {
            QmlValue::Function(FunctionRef::Builtin(kind)) => kind.clone(),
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
                        QmlValue::Map(map) => {
                            map.contains_key(&key) || map.contains_key(&getter_key(&key))
                        }
                        QmlValue::Array(values) => key
                            .parse::<usize>()
                            .is_ok_and(|index| index < values.len()),
                        QmlValue::String(text) => key == "length"
                            || key.parse::<usize>().is_ok_and(|i| i < text.chars().count()),
                        _ => false,
                    };
                    QmlValue::Bool(found)
                }
                "propertyIsEnumerable" => {
                    let key = rest.first().map(QmlValue::to_js_string).unwrap_or_default();
                    let found = match &receiver {
                        QmlValue::Map(map) => {
                            !is_internal_key(&key)
                                && (map.contains_key(&key)
                                    || map.contains_key(&getter_key(&key)))
                        }
                        QmlValue::Array(values) => key
                            .parse::<usize>()
                            .is_ok_and(|index| index < values.len()),
                        _ => false,
                    };
                    QmlValue::Bool(found)
                }
                "valueOf" => receiver.clone(),
                "toString" => QmlValue::String(object_to_string_tag(&receiver)),
                "isPrototypeOf" => {
                    let found = match (&receiver, rest.first()) {
                        (QmlValue::Map(proto), Some(QmlValue::Map(child))) => child
                            .get("__proto_obj")
                            .is_some_and(|p| p.strict_eq(&QmlValue::Map(proto.clone()))),
                        _ => false,
                    };
                    QmlValue::Bool(found)
                }
                _ => QmlValue::Undefined,
            },
            "Array" => match &receiver {
                QmlValue::Array(values) => call_array_method(values, method, rest)?,
                QmlValue::String(text) => {
                    let values: Vec<QmlValue> = text
                        .chars()
                        .map(|ch| QmlValue::String(ch.to_string()))
                        .collect();
                    call_array_method(&values, method, rest)?
                }
                QmlValue::Map(map) => {
                    let mut values = Vec::new();
                    if let Some(QmlValue::Number(length)) = map.get("length") {
                        for index in 0..(length.max(0.0) as usize).min(100_000) {
                            values.push(
                                map.get(&index.to_string())
                                    .cloned()
                                    .unwrap_or(QmlValue::Undefined),
                            );
                        }
                    } else if let Some(QmlValue::Array(entries)) = map.get("__map") {
                        values = entries.clone();
                    } else if let Some(QmlValue::Array(items)) = map.get("__set") {
                        values = items.clone();
                    }
                    call_array_method(&values, method, rest)?
                }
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

    fn try_mutate_array_method(
        &mut self,
        object: &Expr,
        method: &str,
        args_expr: &[Expr],
    ) -> Result<Option<QmlValue>, JsError> {
        // Fast path for local array slots: mutate in place without cloning the
        // receiver first. Other receivers continue through the generic path
        // (which evaluates the receiver and arguments exactly once).
        let Expr::Ident(name) = object else {
            return Ok(None);
        };
        let is_local_array = matches!(self.lookup_local(name), Some(QmlValue::Array(_)));
        if !is_local_array {
            return Ok(None);
        }
        let args = self.eval_args(args_expr)?;
        if let Some(scope) = self.local_scope(name) {
            let mut borrowed = scope.borrow_mut();
            if let Some(QmlValue::Array(values)) = borrowed.get_mut(name) {
                let result = mutate_array_in_place(values, method, &args)?;
                return Ok(Some(result));
            }
        }
        Ok(None)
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
    // Fast path for the overwhelmingly common number/number case: skip the
    // generic ``to_number_js`` coercion dispatch entirely.
    if let (QmlValue::Number(a), QmlValue::Number(b)) = (left, right) {
        let (a, b) = (*a, *b);
        return match op {
            BinOp::Add => QmlValue::Number(a + b),
            BinOp::Sub => QmlValue::Number(a - b),
            BinOp::Mul => QmlValue::Number(a * b),
            BinOp::Div => QmlValue::Number(a / b),
            BinOp::Mod => QmlValue::Number(a % b),
            BinOp::Pow => QmlValue::Number(a.powf(b)),
            _ => eval_binary_slow(op, left, right),
        };
    }
    eval_binary_slow(op, left, right)
}

fn eval_binary_slow(op: BinOp, left: &QmlValue, right: &QmlValue) -> QmlValue {
    match op {
        BinOp::Add => left.add(right),
        BinOp::Sub => QmlValue::Number(left.to_number_js() - right.to_number_js()),
        BinOp::Mul => QmlValue::Number(left.to_number_js() * right.to_number_js()),
        BinOp::Div => QmlValue::Number(left.to_number_js() / right.to_number_js()),
        BinOp::Mod => QmlValue::Number(left.to_number_js() % right.to_number_js()),
        BinOp::Pow => QmlValue::Number(left.to_number_js().powf(right.to_number_js())),
        BinOp::In | BinOp::InstanceOf => QmlValue::Bool(false),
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

fn expr_is_pure_index(expr: &Expr) -> bool {
    match expr {
        Expr::Number(_) | Expr::String(_) | Expr::Bool(_) | Expr::Null | Expr::Undefined
        | Expr::Ident(_) => true,
        Expr::Unary { op, expr }
            if matches!(op, UnOp::Not | UnOp::Neg | UnOp::Pos | UnOp::BitNot) =>
        {
            expr_is_pure_index(expr)
        }
        Expr::Binary { left, right, .. } => {
            expr_is_pure_index(left) && expr_is_pure_index(right)
        }
        _ => false,
    }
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

#[allow(dead_code)]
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

fn is_array_method(method: &str) -> bool {
    matches!(
        method,
        "push" | "pop" | "shift" | "unshift" | "splice" | "reverse" | "sort" | "fill" | "copyWithin" | "join"
            | "indexOf" | "lastIndexOf" | "includes" | "slice" | "concat" | "at" | "toString"
            | "toLocaleString" | "flat" | "flatMap" | "map" | "filter"
            | "forEach" | "some" | "every" | "find" | "findIndex" | "findLast" | "findLastIndex"
            | "reduce" | "reduceRight" | "keys" | "values" | "entries"
    )
}

fn is_string_method(method: &str) -> bool {
    matches!(
        method,
        "trim" | "trimStart" | "trimEnd" | "trimLeft" | "trimRight" | "toLowerCase"
            | "toUpperCase" | "toLocaleLowerCase" | "toLocaleUpperCase" | "includes"
            | "startsWith" | "endsWith" | "indexOf" | "lastIndexOf" | "slice" | "substring"
            | "substr" | "split" | "charAt" | "charCodeAt" | "codePointAt" | "toString"
            | "valueOf" | "concat" | "repeat" | "replace" | "replaceAll" | "match" | "matchAll"
            | "search" | "padStart" | "padEnd" | "localeCompare" | "at" | "normalize" | "raw"
    )
}

fn is_number_method(method: &str) -> bool {
    matches!(
        method,
        "toString" | "toFixed" | "toExponential" | "toPrecision" | "valueOf"
            | "toLocaleString"
    )
}

fn is_regex_method(method: &str) -> bool {
    matches!(method, "test" | "exec" | "toString" | "compile")
}

fn is_date_method(method: &str) -> bool {
    matches!(
        method,
        "getTime" | "valueOf" | "getFullYear" | "getUTCFullYear" | "getMonth" | "getUTCMonth"
            | "getDate" | "getUTCDate" | "getDay" | "getUTCDay" | "getHours" | "getUTCHours"
            | "getMinutes" | "getUTCMinutes" | "getSeconds" | "getUTCSeconds"
            | "getMilliseconds" | "getUTCMilliseconds" | "getTimezoneOffset" | "toString"
            | "toISOString" | "toJSON" | "toDateString" | "toTimeString" | "toUTCString"
            | "toLocaleDateString" | "toLocaleTimeString" | "setTime" | "setDate"
            | "setUTCDate" | "setHours" | "setUTCHours" | "setMinutes" | "setUTCMinutes"
            | "setSeconds" | "setUTCSeconds" | "setMilliseconds" | "setUTCMilliseconds"
            | "setMonth" | "setUTCMonth" | "setFullYear" | "setUTCFullYear"
    )
}

fn is_set_method(method: &str) -> bool {
    matches!(method, "add" | "has" | "delete" | "clear" | "forEach" | "values" | "keys" | "entries")
}

fn is_map_method(method: &str) -> bool {
    matches!(method, "set" | "get" | "has" | "delete" | "clear" | "forEach" | "values" | "keys" | "entries")
}

fn date_property_value(map: &BTreeMap<String, QmlValue>, property: &str) -> Option<QmlValue> {
    match property {
        "getTime" | "valueOf" => map.get("__date_ms").cloned(),
        _ => None,
    }
}

fn js_parse_int(args: &[QmlValue]) -> f64 {
    let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        return f64::NAN;
    }
    let mut chars = trimmed.chars().peekable();
    let mut sign = 1.0;
    if let Some(ch) = chars.peek().copied() {
        if ch == '+' || ch == '-' {
            if ch == '-' {
                sign = -1.0;
            }
            chars.next();
        }
    }
    let rest: String = chars.collect();
    let mut radix = args
        .get(1)
        .map(QmlValue::to_number_js)
        .filter(|value| value.is_finite())
        .map(|value| value.trunc() as i64)
        .unwrap_or(0);
    let mut digits = rest.as_str();
    if radix == 0 {
        if digits.starts_with("0x") || digits.starts_with("0X") {
            radix = 16;
            digits = &digits[2..];
        } else {
            radix = 10;
        }
    } else if radix == 16 && (digits.starts_with("0x") || digits.starts_with("0X")) {
        digits = &digits[2..];
    }
    if !(2..=36).contains(&radix) {
        return f64::NAN;
    }
    let radix = radix as u32;
    let mut value = 0.0f64;
    let mut count = 0usize;
    for ch in digits.chars() {
        let Some(digit) = ch.to_digit(radix) else { break };
        value = value * radix as f64 + digit as f64;
        count += 1;
    }
    if count == 0 {
        f64::NAN
    } else {
        sign * value
    }
}

fn js_parse_float(args: &[QmlValue]) -> f64 {
    let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        return f64::NAN;
    }
    if trimmed.starts_with("Infinity") || trimmed.starts_with("+Infinity") {
        return f64::INFINITY;
    }
    if trimmed.starts_with("-Infinity") {
        return f64::NEG_INFINITY;
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let mut i = 0usize;
    if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
        i += 1;
    }
    let mut seen_digit = false;
    while i < chars.len() && chars[i].is_ascii_digit() {
        seen_digit = true;
        i += 1;
    }
    if i < chars.len() && chars[i] == '.' {
        i += 1;
        while i < chars.len() && chars[i].is_ascii_digit() {
            seen_digit = true;
            i += 1;
        }
    }
    if !seen_digit {
        return f64::NAN;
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
    let slice: String = chars[..i].iter().collect();
    slice.parse::<f64>().unwrap_or(f64::NAN)
}

fn builtin_call(name: &str, args: &[QmlValue], now_ms: f64) -> Option<QmlValue> {
    let value = match name {
        "Number" => QmlValue::Number(
            args.first().map(QmlValue::to_number_js).unwrap_or(0.0),
        ),
        "String" => QmlValue::String(
            args.first().map(QmlValue::to_js_string).unwrap_or_default(),
        ),
        "Boolean" => QmlValue::Bool(args.first().is_some_and(QmlValue::is_truthy)),
        "Array" => construct_array(args),
        "Object" => args
            .first()
            .cloned()
            .unwrap_or_else(|| QmlValue::Map(BTreeMap::new())),
        "RegExp" => regex_from_constructor_args(args),
        "Error" | "TypeError" | "RangeError" | "ReferenceError" | "SyntaxError"
        | "EvalError" | "URIError" => {
            let message = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            make_error_value(name, &message)
        }
        "Set" => construct_set(args),
        "Map" => construct_map_collection(args),
        "Promise" => promise_fulfilled(QmlValue::Undefined),
        "Date" => QmlValue::String(make_date(args, now_ms).to_js_string()),
        "parseInt" => QmlValue::Number(js_parse_int(args)),
        "parseFloat" => QmlValue::Number(js_parse_float(args)),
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
        "decodeURIComponent" | "decodeURI" => {
            let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            QmlValue::String(percent_decode(&text))
        }
        "encodeURIComponent" | "encodeURI" => {
            let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            QmlValue::String(percent_encode(&text))
        }
        _ => return None,
    };
    Some(value)
}

fn is_callback_method(method: &str) -> bool {
    matches!(
        method,
        "map" | "filter" | "forEach" | "some" | "every" | "find" | "findIndex"
            | "findLast" | "findLastIndex" | "reduce" | "reduceRight" | "sort" | "flatMap"
    )
}

fn non_enumerable_key(key: &str) -> String {
    format!("__nonenum:{key}")
}

fn is_internal_key(key: &str) -> bool {
    key.starts_with("__")
}

/// JavaScript SameValueZero comparison, used by Map keys and Set values.
/// Plain object literals carry a hidden `__js_id`, so distinct object keys
/// have identity semantics even though QmlValue clones by value.
fn same_value_zero(a: &QmlValue, b: &QmlValue) -> bool {
    match (a, b) {
        (QmlValue::Number(x), QmlValue::Number(y)) => {
            x == y || (x.is_nan() && y.is_nan())
        }
        (QmlValue::Map(ma), QmlValue::Map(mb)) => {
            match (
                ma.get("__js_id").and_then(QmlValue::as_f64),
                mb.get("__js_id").and_then(QmlValue::as_f64),
            ) {
                (Some(x), Some(y)) => x == y,
                _ => QmlValue::Map(ma.clone()).strict_eq(&QmlValue::Map(mb.clone())),
            }
        }
        _ => a.strict_eq(b),
    }
}

fn make_js_iterator(items: Vec<QmlValue>) -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert("__iterator".to_string(), QmlValue::Bool(true));
    map.insert("__iter_items".to_string(), QmlValue::Array(items));
    map.insert("__iter_index".to_string(), QmlValue::Number(0.0));
    QmlValue::Map(map)
}

fn getter_key(key: &str) -> String {
    format!("__get:{key}")
}

fn setter_key(key: &str) -> String {
    format!("__set:{key}")
}

fn merge_spread_into_map(map: &mut BTreeMap<String, QmlValue>, value: &QmlValue) {
    match value {
        QmlValue::Map(source) => {
            for (key, value) in source {
                if is_internal_key(key) {
                    continue;
                }
                map.insert(key.clone(), value.clone());
            }
        }
        QmlValue::Array(values) => {
            for (index, value) in values.iter().enumerate() {
                map.insert(index.to_string(), value.clone());
            }
        }
        QmlValue::String(text) => {
            for (index, ch) in text.chars().enumerate() {
                map.insert(index.to_string(), QmlValue::String(ch.to_string()));
            }
        }
        _ => {}
    }
}

fn object_to_string_tag(value: &QmlValue) -> String {
    match value {
        QmlValue::Undefined => "[object Undefined]".to_string(),
        QmlValue::Null => "[object Null]".to_string(),
        QmlValue::Bool(_) => "[object Boolean]".to_string(),
        QmlValue::Number(_) => "[object Number]".to_string(),
        QmlValue::String(_) => "[object String]".to_string(),
        QmlValue::Array(_) => "[object Array]".to_string(),
        QmlValue::Function(_) => "[object Function]".to_string(),
        QmlValue::Object(_) => "[object Object]".to_string(),
        QmlValue::Map(map) => {
            if map.contains_key("__date_ms") {
                "[object Date]".to_string()
            } else if map.contains_key("__regex") {
                "[object RegExp]".to_string()
            } else if map.contains_key("__error_name") {
                "[object Error]".to_string()
            } else if map.contains_key("__set") {
                "[object Set]".to_string()
            } else if map.contains_key("__map") {
                "[object Map]".to_string()
            } else {
                "[object Object]".to_string()
            }
        }
    }
}

fn make_error_value(name: &str, message: &str) -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert(
        "__error_name".to_string(),
        QmlValue::String(name.to_string()),
    );
    map.insert(
        "message".to_string(),
        QmlValue::String(message.to_string()),
    );
    map.insert("name".to_string(), QmlValue::String(name.to_string()));
    QmlValue::Map(map)
}

fn regex_pattern_arg(value: &QmlValue) -> String {
    if let QmlValue::Map(map) = value {
        if let Some(QmlValue::String(pattern)) = map.get("__regex") {
            return pattern.clone();
        }
    }
    value.to_js_string()
}

fn regex_from_constructor_args(args: &[QmlValue]) -> QmlValue {
    if let Some(QmlValue::Map(map)) = args.first() {
        if map.contains_key("__regex") {
            let pattern = map
                .get("__regex")
                .map(QmlValue::to_js_string)
                .unwrap_or_default();
            let flags = match args.get(1) {
                Some(QmlValue::Undefined) | None => map
                    .get("__flags")
                    .map(QmlValue::to_js_string)
                    .unwrap_or_default(),
                Some(value) => value.to_js_string(),
            };
            return regex_to_qml(&pattern, &flags);
        }
    }
    let pattern = args.first().map(regex_pattern_arg).unwrap_or_default();
    let flags = args
        .get(1)
        .filter(|value| !matches!(value, QmlValue::Undefined))
        .map(QmlValue::to_js_string)
        .unwrap_or_default();
    regex_to_qml(&pattern, &flags)
}

fn construct_array(values: &[QmlValue]) -> QmlValue {
    if values.len() == 1 {
        if let Some(length) = values[0].as_f64() {
            if length.is_finite() && length >= 0.0 {
                let len = length.trunc() as usize;
                return QmlValue::Array(vec![QmlValue::Undefined; len.min(100_000)]);
            }
        }
    }
    QmlValue::Array(values.to_vec())
}

fn construct_set(values: &[QmlValue]) -> QmlValue {
    let mut items: Vec<QmlValue> = Vec::new();
    if let Some(first) = values.first() {
        if let QmlValue::Array(source) = first {
            for item in source {
                if !items.iter().any(|existing| existing.strict_eq(item)) {
                    items.push(item.clone());
                }
            }
        } else if let QmlValue::String(text) = first {
            for ch in text.chars() {
                let item = QmlValue::String(ch.to_string());
                if !items.iter().any(|existing| existing.strict_eq(&item)) {
                    items.push(item);
                }
            }
        } else if let QmlValue::Map(map) = first {
            if let Some(QmlValue::Array(source)) = map.get("__set") {
                items = source.clone();
            }
        }
    }
    let mut map = BTreeMap::new();
    map.insert("__set".to_string(), QmlValue::Array(items));
    QmlValue::Map(map)
}

fn construct_map_collection(values: &[QmlValue]) -> QmlValue {
    let mut entries: Vec<QmlValue> = Vec::new();
    if let Some(first) = values.first() {
        match first {
            QmlValue::Array(pairs) => {
                for pair in pairs {
                    if let QmlValue::Array(items) = pair {
                        if items.len() >= 2 {
                            entries.push(QmlValue::Array(vec![
                                items[0].clone(),
                                items[1].clone(),
                            ]));
                        }
                    }
                }
            }
            QmlValue::Map(map) => {
                if let Some(QmlValue::Array(source)) = map.get("__map") {
                    entries = source.clone();
                } else {
                    for (key, value) in map {
                        if is_internal_key(key) {
                            continue;
                        }
                        entries.push(QmlValue::Array(vec![
                            QmlValue::String(key.clone()),
                            value.clone(),
                        ]));
                    }
                }
            }
            _ => {}
        }
    }
    let mut map = BTreeMap::new();
    map.insert("__map".to_string(), QmlValue::Array(entries));
    QmlValue::Map(map)
}

fn construct_builtin(kind: &str, args: &[QmlValue], now_ms: f64) -> Result<QmlValue, JsError> {
    match kind {
        "Date" => Ok(make_date(args, now_ms)),
        "Array" => Ok(construct_array(args)),
        "RegExp" => Ok(regex_from_constructor_args(args)),
        "Error" | "TypeError" | "RangeError" | "ReferenceError" | "SyntaxError"
        | "EvalError" | "URIError" => {
            let message = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            Ok(make_error_value(kind, &message))
        }
        "Set" => Ok(construct_set(args)),
        "Map" => Ok(construct_map_collection(args)),
        "String" => Ok(QmlValue::String(
            args.first().map(QmlValue::to_js_string).unwrap_or_default(),
        )),
        "Number" => Ok(QmlValue::Number(
            args.first().map(QmlValue::to_number_js).unwrap_or(0.0),
        )),
        "Boolean" => Ok(QmlValue::Bool(
            args.first().is_some_and(QmlValue::is_truthy),
        )),
        "Object" => Ok(args
            .first()
            .cloned()
            .unwrap_or_else(|| QmlValue::Map(BTreeMap::new()))),
        _ => Err(JsError::new(format!("{kind} is not a constructor"))),
    }
}

enum JsRegex {
    Native(RustRegex),
    Custom(CustomRegex),
}

struct RegexHit {
    start_byte: usize,
    end_byte: usize,
    whole: String,
    groups: Vec<Option<String>>,
    named: Vec<(String, Option<String>)>,
}

fn js_regex_needs_custom(pattern: &str) -> bool {
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0usize;
    let mut in_class = false;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' {
            if i + 1 < chars.len() {
                let next = chars[i + 1];
                if !in_class && matches!(next, '1'..='9') {
                    return true;
                }
                if !in_class && next == 'k' && chars.get(i + 2) == Some(&'<') {
                    return true;
                }
                i += 2;
                continue;
            }
            break;
        }
        if in_class {
            if ch == ']' {
                in_class = false;
            }
            i += 1;
            continue;
        }
        if ch == '[' {
            in_class = true;
            i += 1;
            continue;
        }
        if ch == '(' && chars.get(i + 1) == Some(&'?') {
            match chars.get(i + 2) {
                Some('=') | Some('!') => return true,
                Some('<') => {
                    if matches!(chars.get(i + 3), Some('=') | Some('!')) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    false
}

fn build_js_regex(pattern: &str, flags: &str) -> Option<JsRegex> {
    let mut pattern = pattern.to_string();
    if pattern.starts_with('/') && pattern.ends_with('/') && pattern.len() >= 2 {
        pattern = pattern[1..pattern.len() - 1].to_string();
    }
    if js_regex_needs_custom(&pattern) {
        CustomRegex::new(
            &pattern,
            flags.contains('i'),
            flags.contains('m'),
            flags.contains('s'),
        )
        .ok()
        .map(JsRegex::Custom)
    } else {
        build_rust_regex(&pattern, flags).map(JsRegex::Native)
    }
}

impl JsRegex {
    fn captures(&self, text: &str, start_char: usize, sticky: bool) -> Option<RegexHit> {
        match self {
            JsRegex::Native(regex) => {
                let start_byte = char_to_byte(text, start_char);
                let slice = &text[start_byte..];
                let caps = regex.captures(slice)?;
                let whole = caps.get(0)?;
                if sticky && whole.start() != 0 {
                    return None;
                }
                let start_byte_abs = start_byte + whole.start();
                let end_byte_abs = start_byte + whole.end();
                let groups = (1..caps.len())
                    .map(|index| caps.get(index).map(|cap| cap.as_str().to_string()))
                    .collect();
                let named = regex
                    .capture_names()
                    .enumerate()
                    .filter_map(|(index, name)| {
                        name.map(|n| {
                            (
                                n.to_string(),
                                caps.get(index).map(|cap| cap.as_str().to_string()),
                            )
                        })
                    })
                    .collect();
                Some(RegexHit {
                    start_byte: start_byte_abs,
                    end_byte: end_byte_abs,
                    whole: whole.as_str().to_string(),
                    groups,
                    named,
                })
            }
            JsRegex::Custom(regex) => {
                let chars: Vec<char> = text.chars().collect();
                let m = regex.find(&chars, start_char, sticky)?;
                let start_byte = char_to_byte(text, m.start);
                let end_byte = char_to_byte(text, m.end);
                let group_text = |span: Option<(usize, usize)>| -> Option<String> {
                    let (s, e) = span?;
                    let sb = char_to_byte(text, s);
                    let eb = char_to_byte(text, e);
                    Some(text[sb..eb].to_string())
                };
                let groups = m.groups.iter().map(|span| group_text(*span)).collect();
                let named = m
                    .names
                    .iter()
                    .map(|(name, index)| {
                        (
                            name.clone(),
                            m.groups
                                .get(index.saturating_sub(1))
                                .copied()
                                .flatten()
                                .and_then(|span| group_text(Some(span))),
                        )
                    })
                    .collect();
                Some(RegexHit {
                    start_byte,
                    end_byte,
                    whole: text[start_byte..end_byte].to_string(),
                    groups,
                    named,
                })
            }
        }
    }
}

fn regex_all_hits(regex: &JsRegex, text: &str, start_char: usize) -> Vec<RegexHit> {
    let total_chars = text.chars().count();
    let mut hits = Vec::new();
    let mut search = start_char;
    let mut guard = 0usize;
    while search <= total_chars && guard < 100_000 {
        guard += 1;
        let Some(hit) = regex.captures(text, search, false) else {
            break;
        };
        let start = byte_to_char(text, hit.start_byte);
        let end = byte_to_char(text, hit.end_byte);
        hits.push(hit);
        if end == start {
            search = end + 1;
        } else {
            search = end;
        }
    }
    hits
}

fn regex_to_qml(pattern: &str, flags: &str) -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert("__regex".into(), QmlValue::String(pattern.to_string()));
    map.insert("__flags".into(), QmlValue::String(flags.to_string()));
    QmlValue::Map(map)
}

fn convert_js_regex_pattern(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if next == 'u' {
                if i + 2 < chars.len() && chars[i + 2] == '{' {
                    let mut j = i + 3;
                    let mut hex = String::new();
                    while j < chars.len() && chars[j] != '}' {
                        hex.push(chars[j]);
                        j += 1;
                    }
                    if j < chars.len() {
                        out.push_str(&format!("\\x{{{hex}}}"));
                        i = j + 1;
                        continue;
                    }
                } else if i + 5 < chars.len() {
                    let hex: String = chars[i + 2..i + 6].iter().collect();
                    if u32::from_str_radix(&hex, 16).is_ok() {
                        out.push_str(&format!("\\x{{{hex}}}"));
                        i += 6;
                        continue;
                    }
                }
            }
            out.push('\\');
            out.push(next);
            i += 2;
            continue;
        }
        if chars[i] == '(' && chars.get(i + 1) == Some(&'?') && chars.get(i + 2) == Some(&'<') {
            let after = chars.get(i + 3).copied();
            if after != Some('=') && after != Some('!') {
                out.push_str("(?P<");
                i += 3;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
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
    let pattern = convert_js_regex_pattern(&pattern);
    if prefix.is_empty() {
        RustRegex::new(&pattern).ok()
    } else {
        RustRegex::new(&format!("(?{prefix}){pattern}"))
            .ok()
            .or_else(|| RustRegex::new(&pattern).ok())
    }
}

fn regex_from_qml(
    map: &BTreeMap<String, QmlValue>,
    cache: &Rc<RefCell<FastMap<(String, String), Option<Rc<JsRegex>>>>>,
) -> Option<Rc<JsRegex>> {
    let pattern = map.get("__regex")?.to_js_string();
    let flags = map
        .get("__flags")
        .map(QmlValue::to_js_string)
        .unwrap_or_default();
    let key = (pattern.clone(), flags.clone());
    if let Some(cached) = cache.borrow().get(&key) {
        return cached.clone();
    }
    let built = build_js_regex(&pattern, &flags).map(Rc::new);
    cache.borrow_mut().insert(key, built.clone());
    built
}

fn expand_replacement(template: &str, hit: &RegexHit) -> String {
    let mut out = String::new();
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '$' {
            match chars.peek().copied() {
                Some('&') => {
                    chars.next();
                    out.push_str(&hit.whole);
                }
                Some('$') => {
                    chars.next();
                    out.push('$');
                }
                Some('`') => {
                    chars.next();
                }
                Some('\'') => {
                    chars.next();
                }
                Some('<') => {
                    chars.next();
                    let mut name = String::new();
                    while let Some(c) = chars.peek().copied() {
                        chars.next();
                        if c == '>' {
                            break;
                        }
                        name.push(c);
                    }
                    if let Some((_, value)) = hit.named.iter().find(|(n, _)| *n == name) {
                        if let Some(v) = value {
                            out.push_str(v);
                        }
                    }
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
                        if index == 0 {
                            out.push_str(&hit.whole);
                        } else if let Some(Some(value)) = hit.groups.get(index - 1) {
                            out.push_str(value);
                        }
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

fn char_to_byte(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map(|(byte_index, _)| byte_index)
        .unwrap_or(text.len())
}

fn byte_to_char(text: &str, byte_index: usize) -> usize {
    text[..byte_index.min(text.len())].chars().count()
}

fn regex_exec_from_full(
    regex: &JsRegex,
    text: &str,
    start_char: usize,
    sticky: bool,
) -> Option<(usize, usize, Vec<Option<String>>, Vec<(String, Option<String>)>)> {
    let hit = regex.captures(text, start_char, sticky)?;
    let start = byte_to_char(text, hit.start_byte);
    let end = byte_to_char(text, hit.end_byte);
    Some((start, end, hit.groups, hit.named))
}

fn regex_exec_from(
    regex: &JsRegex,
    text: &str,
    start_char: usize,
    sticky: bool,
) -> Option<(usize, usize, Vec<Option<String>>)> {
    regex_exec_from_full(regex, text, start_char, sticky)
        .map(|(start, end, groups, _)| (start, end, groups))
}

fn regex_match_values_named(
    text: &str,
    start: usize,
    end: usize,
    groups: &[Option<String>],
    named: &[(String, Option<String>)],
) -> QmlValue {
    if named.is_empty() {
        return regex_match_values_chars(text, start, end, groups);
    }
    let mut map = BTreeMap::new();
    let start_byte = char_to_byte(text, start);
    let end_byte = char_to_byte(text, end);
    map.insert(
        "0".to_string(),
        QmlValue::String(text[start_byte..end_byte].to_string()),
    );
    for (index, group) in groups.iter().enumerate() {
        map.insert(
            (index + 1).to_string(),
            match group {
                Some(value) => QmlValue::String(value.clone()),
                None => QmlValue::Undefined,
            },
        );
    }
    map.insert(
        "length".to_string(),
        QmlValue::Number((groups.len() + 1) as f64),
    );
    map.insert(
        "__regex_match".to_string(),
        QmlValue::Bool(true),
    );
    map.insert("index".to_string(), QmlValue::Number(start as f64));
    map.insert("input".to_string(), QmlValue::String(text.to_string()));
    let mut groups_map = BTreeMap::new();
    for (name, value) in named {
        groups_map.insert(
            name.clone(),
            match value {
                Some(value) => QmlValue::String(value.clone()),
                None => QmlValue::Undefined,
            },
        );
    }
    map.insert("groups".to_string(), QmlValue::Map(groups_map));
    QmlValue::Map(map)
}

fn regex_match_values(text: &str, start_byte: usize, end_byte: usize, groups: &[Option<String>]) -> QmlValue {
    let mut values = Vec::with_capacity(groups.len() + 1);
    values.push(QmlValue::String(text[start_byte..end_byte].to_string()));
    for group in groups {
        values.push(match group {
            Some(text) => QmlValue::String(text.clone()),
            None => QmlValue::Undefined,
        });
    }
    QmlValue::Array(values)
}

fn regex_match_values_chars(
    text: &str,
    start: usize,
    end: usize,
    groups: &[Option<String>],
) -> QmlValue {
    let start_byte = char_to_byte(text, start);
    let end_byte = char_to_byte(text, end);
    regex_match_values(text, start_byte, end_byte, groups)
}

fn call_regex_method_mut(
    map: &mut BTreeMap<String, QmlValue>,
    property: &str,
    args: &[QmlValue],
    cache: &Rc<RefCell<FastMap<(String, String), Option<Rc<JsRegex>>>>>,
) -> Result<QmlValue, JsError> {
    let Some(regex) = regex_from_qml(map, cache) else {
        return Ok(match property {
            "test" => QmlValue::Bool(false),
            "exec" => QmlValue::Null,
            _ => QmlValue::Undefined,
        });
    };
    let pattern = map.get("__regex").map(QmlValue::to_js_string).unwrap_or_default();
    let flags = map.get("__flags").map(QmlValue::to_js_string).unwrap_or_default();
    let global = flags.contains('g');
    let sticky = flags.contains('y');
    let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
    match property {
        "test" | "exec" => {
            let last_index = map
                .get("__last_index")
                .and_then(QmlValue::as_f64)
                .map(|value| value.max(0.0).trunc() as usize)
                .unwrap_or(0);
            let start_char = if global || sticky { last_index } else { 0 };
            let found = regex_exec_from_full(&regex, &text, start_char, sticky);
            if global || sticky {
                let next_index = match &found {
                    Some((start, end, _, _)) => {
                        if end == start {
                            end + 1
                        } else {
                            *end
                        }
                    }
                    None => 0,
                };
                map.insert(
                    "__last_index".to_string(),
                    QmlValue::Number(next_index as f64),
                );
            }
            if property == "test" {
                Ok(QmlValue::Bool(found.is_some()))
            } else {
                match found {
                    Some((start, end, groups, named)) => Ok(regex_match_values_named(
                        &text, start, end, &groups, &named,
                    )),
                    None => Ok(QmlValue::Null),
                }
            }
        }
        "toString" => Ok(QmlValue::String(format!("/{pattern}/{flags}"))),
        "compile" => {
            if let Some(QmlValue::String(new_pattern)) = args.first() {
                map.insert("__regex".to_string(), QmlValue::String(new_pattern.clone()));
            }
            if let Some(new_flags) = args.get(1) {
                map.insert(
                    "__flags".to_string(),
                    QmlValue::String(new_flags.to_js_string()),
                );
            }
            map.insert("__last_index".to_string(), QmlValue::Number(0.0));
            Ok(QmlValue::Map(map.clone()))
        }
        other => Err(JsError::new(format!(
            "RegExp.{other} is not supported by MiniJs"
        ))),
    }
}

#[allow(dead_code)]
fn call_regex_method(
    map: &BTreeMap<String, QmlValue>,
    property: &str,
    args: &[QmlValue],
    cache: &Rc<RefCell<FastMap<(String, String), Option<Rc<JsRegex>>>>>,
) -> Result<QmlValue, JsError> {
    let mut copy = map.clone();
    call_regex_method_mut(&mut copy, property, args, cache)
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

fn read_be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_be_i32(bytes: &[u8], offset: usize) -> Option<i32> {
    read_be_u32(bytes, offset).map(|v| v as i32)
}

fn parse_tzif_offset(bytes: &[u8], utc_seconds: i64) -> Option<i64> {
    if bytes.len() < 44 || &bytes[0..4] != b"TZif" {
        return None;
    }
    let version = bytes[4];
    let counts = |base: usize| -> Option<(usize, usize, usize, usize, usize)> {
        // leap, time, type, char, std, gmt counts
        let leap = read_be_u32(bytes, base + 28)? as usize;
        let timecnt = read_be_u32(bytes, base + 32)? as usize;
        let typecnt = read_be_u32(bytes, base + 36)? as usize;
        let charcnt = read_be_u32(bytes, base + 40)? as usize;
        let stdcnt = read_be_u32(bytes, base + 24)? as usize;
        let gmtcnt = read_be_u32(bytes, base + 20)? as usize;
        Some((leap, timecnt, typecnt, charcnt, stdcnt + gmtcnt))
    };
    let (leap1, time1, type1, char1, stdgmt1) = counts(0)?;
    let (_leap, timecnt, typecnt, _charcnt, _stdgmt, time_size, data_base) =
        if version == b'2' || version == b'3' {
            let skip = time1
                .checked_mul(4)?
                .checked_add(time1)?
                .checked_add(type1.checked_mul(6)?)?
                .checked_add(char1)?
                .checked_add(leap1.checked_mul(8)?)?
                .checked_add(stdgmt1)?;
            let second_header = 44usize.checked_add(skip)?;
            if bytes.get(second_header..second_header + 4)? != b"TZif" {
                return None;
            }
            let (leap, timecnt, typecnt, charcnt, stdgmt) = counts(second_header)?;
            (leap, timecnt, typecnt, charcnt, stdgmt, 8usize, second_header + 44)
        } else {
            (leap1, time1, type1, char1, stdgmt1, 4usize, 44)
        };
    let times_len = timecnt.checked_mul(time_size)?;
    let times_end = data_base.checked_add(times_len)?;
    let indices_end = times_end.checked_add(timecnt)?;
    let ttinfo_end = indices_end.checked_add(typecnt.checked_mul(6)?)?;
    if ttinfo_end > bytes.len() {
        return None;
    }
    let mut offsets: Vec<i64> = Vec::with_capacity(typecnt);
    let mut is_dst: Vec<bool> = Vec::with_capacity(typecnt);
    for i in 0..typecnt {
        let off = read_be_i32(bytes, indices_end + i * 6)? as i64;
        offsets.push(off);
        is_dst.push(*bytes.get(indices_end + i * 6 + 4)? != 0);
    }
    if offsets.is_empty() {
        return None;
    }
    if timecnt == 0 {
        let idx = is_dst.iter().position(|d| !*d).unwrap_or(0);
        return offsets.get(idx).copied();
    }
    let mut low = 0usize;
    let mut high = timecnt;
    while low < high {
        let mid = (low + high) / 2;
        let t = if time_size == 8 {
            let slice = bytes.get(data_base + mid * 8..data_base + mid * 8 + 8)?;
            i64::from_be_bytes([
                slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
            ])
        } else {
            read_be_i32(bytes, data_base + mid * 4)? as i64
        };
        if t <= utc_seconds {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    let chosen_type = if low > 0 {
        *bytes.get(times_end + low - 1)? as usize
    } else {
        is_dst.iter().position(|d| !*d).unwrap_or(0)
    };
    offsets
        .get(chosen_type)
        .copied()
        .or_else(|| offsets.first().copied())
}

fn parse_posix_tz_offset_ms(tz: &str) -> Option<f64> {
    let trimmed = tz.trim().trim_start_matches(':');
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("UTC")
        || trimmed.eq_ignore_ascii_case("GMT")
        || trimmed.eq_ignore_ascii_case("Z")
    {
        return Some(0.0);
    }
    let bytes = trimmed.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'<') {
        if bytes[i] == b'<' {
            while i < bytes.len() && bytes[i] != b'>' {
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    if i >= bytes.len() {
        return Some(0.0);
    }
    let sign = match bytes[i] {
        b'+' => -1.0,
        b'-' => 1.0,
        _ => return None,
    };
    i += 1;
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let hours: f64 = trimmed[start..i].parse().ok()?;
    let mut minutes = 0.0;
    let mut seconds = 0.0;
    if i < bytes.len() && bytes[i] == b':' {
        i += 1;
        let s = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        minutes = trimmed[s..i].parse().unwrap_or(0.0);
        if i < bytes.len() && bytes[i] == b':' {
            i += 1;
            let s = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            seconds = trimmed[s..i].parse().unwrap_or(0.0);
        }
    }
    Some(sign * (hours * 3600.0 + minutes * 60.0 + seconds) * 1000.0)
}

fn local_offset_ms_at(utc_ms: f64) -> f64 {
    if !utc_ms.is_finite() {
        return 0.0;
    }
    let tz = std::env::var("TZ").ok();
    let (file_path, posix) = match tz.as_deref() {
        Some(value) => {
            let trimmed = value.trim().trim_start_matches(':');
            if trimmed.is_empty() {
                (None, Some("UTC".to_string()))
            } else {
                let path = if trimmed.starts_with('/') {
                    std::path::PathBuf::from(trimmed)
                } else {
                    std::path::PathBuf::from("/usr/share/zoneinfo").join(trimmed)
                };
                (Some(path), Some(trimmed.to_string()))
            }
        }
        None => {
            // Keep the default deterministic (UTC) when TZ is unset so QML
            // tests and headless shells do not depend on the host zone.
            return 0.0;
        }
    };
    if let Some(path) = file_path {
        if let Ok(bytes) = std::fs::read(&path) {
            let utc_seconds = (utc_ms / 1000.0).floor() as i64;
            if let Some(off_seconds) = parse_tzif_offset(&bytes, utc_seconds) {
                return off_seconds as f64 * 1000.0;
            }
        }
    }
    if let Some(posix) = posix {
        if let Some(offset) = parse_posix_tz_offset_ms(&posix) {
            return offset;
        }
    }
    0.0
}

fn date_decompose_local(ms: f64) -> (i64, i64, i64, i64, i64, i64, i64) {
    date_decompose(ms + local_offset_ms_at(ms))
}

fn local_datetime_to_utc_ms(local_ms: f64) -> f64 {
    if !local_ms.is_finite() {
        return f64::NAN;
    }
    let approx_utc = local_ms - local_offset_ms_at(local_ms);
    let offset = local_offset_ms_at(approx_utc);
    local_ms - offset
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
    let mut has_time = false;
    let mut offset_ms: Option<f64> = None;
    if bytes.len() > 10 && (bytes[10] == b'T' || bytes[10] == b't' || bytes[10] == b' ') {
        has_time = true;
        let mut time_part = &text[11..];
        if let Some(stripped) = time_part
            .strip_suffix('Z')
            .or_else(|| time_part.strip_suffix('z'))
        {
            offset_ms = Some(0.0);
            time_part = stripped;
        } else if let Some(pos) = time_part.rfind(['+', '-']) {
            let zone = &time_part[pos..];
            let sign = if zone.starts_with('-') { -1.0 } else { 1.0 };
            let digits: String = zone[1..].chars().filter(|c| c.is_ascii_digit()).collect();
            let (zh, zm) = if digits.len() >= 4 {
                (
                    digits[0..2].parse::<f64>().ok()?,
                    digits[2..4].parse::<f64>().ok()?,
                )
            } else if digits.len() >= 2 {
                (digits[0..2].parse::<f64>().ok()?, 0.0)
            } else {
                (0.0, 0.0)
            };
            offset_ms = Some(sign * (zh * 3600.0 + zm * 60.0) * 1000.0);
            time_part = &time_part[..pos];
        }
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
    let naive = date_parts_to_ms(year, month - 1, day as f64, hours, minutes, seconds, millis);
    if let Some(offset) = offset_ms {
        Some(naive - offset)
    } else if has_time {
        Some(local_datetime_to_utc_ms(naive))
    } else {
        Some(naive)
    }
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
            local_datetime_to_utc_ms(date_parts_to_ms(
                year as i64,
                month as i64,
                day,
                hours,
                minutes,
                seconds,
                millis,
            ))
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
    let is_utc = property.starts_with("setUTC");
    let (year, month, day, hours, minutes, seconds, millis) = if is_utc {
        date_decompose(ms)
    } else {
        date_decompose_local(ms)
    };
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
    let values = [new_day, new_hours, new_minutes, new_seconds, new_millis];
    if values.iter().any(|value| !value.is_finite())
        || args.first().is_some_and(|v| !v.to_number_js().is_finite())
    {
        return Ok(Some(f64::NAN));
    }
    let naive = date_parts_to_ms(
        new_year,
        new_month,
        new_day,
        new_hours,
        new_minutes,
        new_seconds,
        new_millis,
    );
    Ok(Some(if is_utc {
        naive
    } else {
        local_datetime_to_utc_ms(naive)
    }))
}

fn format_tz_offset(offset_ms: f64) -> String {
    let total_minutes = (-offset_ms / 60000.0).round() as i64;
    let sign = if total_minutes >= 0 { '+' } else { '-' };
    let abs = total_minutes.abs();
    format!("GMT{}{:02}:{:02}", sign, abs / 60, abs % 60)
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
    if !ms.is_finite() && !matches!(property, "getTime" | "valueOf") {
        return Ok(match property {
            "getTimezoneOffset" => QmlValue::Number(f64::NAN),
            "toString" | "toISOString" | "toJSON" | "toUTCString" | "toDateString"
            | "toTimeString" | "toLocaleString" | "toLocaleDateString"
            | "toLocaleTimeString" => QmlValue::String("Invalid Date".to_string()),
            _ => QmlValue::Number(f64::NAN),
        });
    }
    let utc = date_decompose(ms);
    let offset_ms = local_offset_ms_at(ms);
    let local = date_decompose_local(ms);
    let weekday_of = |parts: (i64, i64, i64, i64, i64, i64, i64)| -> f64 {
        // Compute weekday from the serial day of the local/UTC timestamp.
        let base = date_parts_to_ms(parts.0, parts.1 - 1, parts.2 as f64, 0.0, 0.0, 0.0, 0.0);
        let days = (base / 86_400_000.0).floor() as i64;
        ((days + 4).rem_euclid(7)) as f64
    };
    let local_weekday = weekday_of(local);
    let utc_weekday = weekday_of(utc);
    let iso = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        utc.0, utc.1, utc.2, utc.3, utc.4, utc.5, utc.6
    );
    let weekday_names = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let month_names = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let value = match property {
        "getTime" | "valueOf" => QmlValue::Number(ms),
        "getFullYear" => QmlValue::Number(local.0 as f64),
        "getUTCFullYear" => QmlValue::Number(utc.0 as f64),
        "getMonth" => QmlValue::Number((local.1 - 1) as f64),
        "getUTCMonth" => QmlValue::Number((utc.1 - 1) as f64),
        "getDate" => QmlValue::Number(local.2 as f64),
        "getUTCDate" => QmlValue::Number(utc.2 as f64),
        "getDay" => QmlValue::Number(local_weekday),
        "getUTCDay" => QmlValue::Number(utc_weekday),
        "getHours" => QmlValue::Number(local.3 as f64),
        "getUTCHours" => QmlValue::Number(utc.3 as f64),
        "getMinutes" => QmlValue::Number(local.4 as f64),
        "getUTCMinutes" => QmlValue::Number(utc.4 as f64),
        "getSeconds" => QmlValue::Number(local.5 as f64),
        "getUTCSeconds" => QmlValue::Number(utc.5 as f64),
        "getMilliseconds" => QmlValue::Number(local.6 as f64),
        "getUTCMilliseconds" => QmlValue::Number(utc.6 as f64),
        "getTimezoneOffset" => QmlValue::Number(-offset_ms / 60000.0),
        "toString" | "toISOString" | "toJSON" => QmlValue::String(iso),
        "toUTCString" => QmlValue::String(format!(
            "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
            weekday_names[(utc_weekday as usize) % 7],
            utc.2,
            month_names[((utc.1 - 1).rem_euclid(12)) as usize],
            utc.0,
            utc.3,
            utc.4,
            utc.5
        )),
        "toDateString" => QmlValue::String(format!(
            "{} {} {:02} {:04}",
            weekday_names[(local_weekday as usize) % 7],
            month_names[((local.1 - 1).rem_euclid(12)) as usize],
            local.2,
            local.0
        )),
        "toTimeString" | "toLocaleTimeString" => QmlValue::String(format!(
            "{:02}:{:02}:{:02} {}",
            local.3,
            local.4,
            local.5,
            format_tz_offset(offset_ms)
        )),
        "toLocaleString" | "toLocaleDateString" => QmlValue::String(format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            local.0, local.1, local.2, local.3, local.4, local.5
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

fn object_own_keys(value: &QmlValue) -> Vec<String> {
    match value {
        QmlValue::Map(map) => {
            let mut keys: Vec<String> = map
                .keys()
                .filter(|key| {
                    !is_internal_key(key) && !map.contains_key(&non_enumerable_key(key))
                })
                .cloned()
                .collect();
            for key in map.keys() {
                if let Some(name) = key.strip_prefix("__get:") {
                    if map.contains_key(&non_enumerable_key(name)) {
                        continue;
                    }
                    if !keys.iter().any(|existing| existing == name) {
                        keys.push(name.to_string());
                    }
                }
            }
            keys.sort();
            keys
        }
        QmlValue::Array(values) => (0..values.len()).map(|index| index.to_string()).collect(),
        QmlValue::String(text) => (0..text.chars().count())
            .map(|index| index.to_string())
            .collect(),
        _ => Vec::new(),
    }
}

fn object_read_value(value: &QmlValue, key: &str) -> QmlValue {
    match value {
        QmlValue::Map(map) => map
            .get(&getter_key(key))
            .map(|_| QmlValue::Undefined)
            .or_else(|| map.get(key).cloned())
            .unwrap_or(QmlValue::Undefined),
        QmlValue::Array(values) => key
            .parse::<usize>()
            .ok()
            .and_then(|index| values.get(index).cloned())
            .unwrap_or(QmlValue::Undefined),
        QmlValue::String(text) => key
            .parse::<usize>()
            .ok()
            .and_then(|index| text.chars().nth(index))
            .map(|ch| QmlValue::String(ch.to_string()))
            .unwrap_or(QmlValue::Undefined),
        _ => QmlValue::Undefined,
    }
}

fn call_object_static(
    property: &str,
    args: &[QmlValue],
) -> Result<QmlValue, JsError> {
    let value = match property {
        "keys" | "getOwnPropertyNames" => {
            let keys = args
                .first()
                .map(object_own_keys)
                .unwrap_or_default()
                .into_iter()
                .map(QmlValue::String)
                .collect();
            QmlValue::Array(keys)
        }
        "values" => {
            let values = match args.first() {
                Some(value) => object_own_keys(value)
                    .into_iter()
                    .map(|key| object_read_value(value, &key))
                    .collect(),
                None => Vec::new(),
            };
            QmlValue::Array(values)
        }
        "entries" => {
            let entries = match args.first() {
                Some(value) => object_own_keys(value)
                    .into_iter()
                    .map(|key| {
                        let entry = object_read_value(value, &key);
                        QmlValue::Array(vec![QmlValue::String(key), entry])
                    })
                    .collect(),
                None => Vec::new(),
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
                    } else if let QmlValue::Map(pair) = entry {
                        if let (Some(key), Some(value)) =
                            (pair.get("0"), pair.get("1"))
                        {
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
                match source {
                    QmlValue::Map(map) => {
                        for (key, value) in map {
                            if !is_internal_key(key) {
                                result.insert(key.clone(), value.clone());
                            }
                        }
                        for key in map.keys() {
                            if let Some(name) = key.strip_prefix("__get:") {
                                if let Some(getter) = map.get(key) {
                                    result.insert(getter_key(name), getter.clone());
                                }
                            }
                        }
                    }
                    other => merge_spread_into_map(&mut result, other),
                }
            }
            QmlValue::Map(result)
        }
        "freeze" | "seal" | "preventExtensions" => {
            let mut value = args.first().cloned().unwrap_or(QmlValue::Undefined);
            if let QmlValue::Map(map) = &mut value {
                match property {
                    "freeze" => {
                        map.insert("__frozen".to_string(), QmlValue::Bool(true));
                        map.insert("__sealed".to_string(), QmlValue::Bool(true));
                        map.insert("__extensible".to_string(), QmlValue::Bool(false));
                    }
                    "seal" => {
                        map.insert("__sealed".to_string(), QmlValue::Bool(true));
                        map.insert("__extensible".to_string(), QmlValue::Bool(false));
                    }
                    _ => {
                        map.insert("__extensible".to_string(), QmlValue::Bool(false));
                    }
                }
            }
            value
        }
        "isFrozen" => QmlValue::Bool(match args.first() {
            Some(QmlValue::Map(map)) => {
                map.get("__frozen").is_some_and(QmlValue::is_truthy)
                    || (map.get("__extensible").is_some_and(|v| !v.is_truthy())
                        && object_own_keys(&QmlValue::Map(map.clone())).is_empty())
            }
            _ => false,
        }),
        "isSealed" => QmlValue::Bool(match args.first() {
            Some(QmlValue::Map(map)) => {
                map.get("__sealed").is_some_and(QmlValue::is_truthy)
                    || map.get("__frozen").is_some_and(QmlValue::is_truthy)
                    || (map.get("__extensible").is_some_and(|v| !v.is_truthy())
                        && object_own_keys(&QmlValue::Map(map.clone())).is_empty())
            }
            _ => false,
        }),
        "isExtensible" => QmlValue::Bool(match args.first() {
            Some(QmlValue::Map(map)) => {
                !map.get("__extensible").is_some_and(|v| !v.is_truthy())
                    && !map.get("__frozen").is_some_and(QmlValue::is_truthy)
                    && !map.get("__sealed").is_some_and(QmlValue::is_truthy)
            }
            Some(QmlValue::Array(_)) | Some(QmlValue::Object(_)) | Some(QmlValue::Function(_)) => {
                true
            }
            _ => false,
        }),
        "create" => {
            let mut map = BTreeMap::new();
            if let Some(QmlValue::Map(proto)) = args.first() {
                let proto_value = QmlValue::Map(proto.clone());
                if !matches!(proto_value, QmlValue::Map(_) if proto.is_empty()) || !proto.is_empty() {
                    map.insert("__proto_obj".to_string(), proto_value);
                }
            }
            if let Some(QmlValue::Map(properties)) = args.get(1) {
                for (key, descriptor) in properties {
                    if let QmlValue::Map(descriptor) = descriptor {
                        if let Some(getter) = descriptor.get("get").cloned() {
                            map.insert(getter_key(key), getter);
                            continue;
                        }
                        if let Some(setter) = descriptor.get("set").cloned() {
                            map.insert(setter_key(key), setter);
                            continue;
                        }
                        if let Some(value) = descriptor.get("value").cloned() {
                            map.insert(key.clone(), value);
                        }
                    } else {
                        map.insert(key.clone(), descriptor.clone());
                    }
                }
            }
            QmlValue::Map(map)
        }
        "getPrototypeOf" => match args.first() {
            Some(QmlValue::Map(map)) => map
                .get("__proto_obj")
                .cloned()
                .unwrap_or(QmlValue::Null),
            _ => QmlValue::Null,
        },
        "setPrototypeOf" => {
            let mut target = match args.first() {
                Some(QmlValue::Map(map)) => map.clone(),
                other => {
                    return Ok(other.cloned().unwrap_or(QmlValue::Undefined))
                }
            };
            target.remove("__proto_obj");
            if let Some(proto @ QmlValue::Map(_)) = args.get(1) {
                target.insert("__proto_obj".to_string(), proto.clone());
            }
            QmlValue::Map(target)
        }
        "getOwnPropertyDescriptor" => {
            let object = args.first().cloned().unwrap_or(QmlValue::Undefined);
            let key = args.get(1).map(QmlValue::to_js_string).unwrap_or_default();
            match object {
                QmlValue::Map(map) => {
                    if let Some(getter) = map.get(&getter_key(&key)) {
                        let mut descriptor = BTreeMap::new();
                        descriptor.insert("get".to_string(), getter.clone());
                        if let Some(setter) = map.get(&setter_key(&key)) {
                            descriptor.insert("set".to_string(), setter.clone());
                        }
                        descriptor.insert("enumerable".to_string(), QmlValue::Bool(true));
                        descriptor.insert("configurable".to_string(), QmlValue::Bool(true));
                        QmlValue::Map(descriptor)
                    } else if let Some(value) = map.get(&key) {
                        let mut descriptor = BTreeMap::new();
                        descriptor.insert("value".to_string(), value.clone());
                        descriptor.insert("writable".to_string(), QmlValue::Bool(true));
                        descriptor.insert("enumerable".to_string(), QmlValue::Bool(true));
                        descriptor.insert("configurable".to_string(), QmlValue::Bool(true));
                        QmlValue::Map(descriptor)
                    } else {
                        QmlValue::Undefined
                    }
                }
                QmlValue::Array(values) => key
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| values.get(index))
                    .map(|value| {
                        let mut descriptor = BTreeMap::new();
                        descriptor.insert("value".to_string(), value.clone());
                        descriptor.insert("writable".to_string(), QmlValue::Bool(true));
                        descriptor.insert("enumerable".to_string(), QmlValue::Bool(true));
                        descriptor.insert("configurable".to_string(), QmlValue::Bool(true));
                        QmlValue::Map(descriptor)
                    })
                    .unwrap_or(QmlValue::Undefined),
                _ => QmlValue::Undefined,
            }
        }
        "defineProperty" | "defineProperties" => {
            let mut target = match args.first() {
                Some(QmlValue::Map(map)) => map.clone(),
                _ => BTreeMap::new(),
            };
            let key = args.get(1).map(QmlValue::to_js_string).unwrap_or_default();
            let descriptor = args.get(2).cloned().unwrap_or(QmlValue::Undefined);
            if let QmlValue::Map(descriptor) = descriptor {
                let enumerable = descriptor
                    .get("enumerable")
                    .is_some_and(QmlValue::is_truthy);
                if enumerable {
                    target.remove(&non_enumerable_key(&key));
                } else {
                    target.insert(non_enumerable_key(&key), QmlValue::Bool(true));
                }
                if let Some(getter) = descriptor.get("get").cloned() {
                    target.insert(getter_key(&key), getter);
                }
                if let Some(setter) = descriptor.get("set").cloned() {
                    target.insert(setter_key(&key), setter);
                }
                if let Some(value) = descriptor.get("value").cloned() {
                    target.insert(key, value);
                }
            } else {
                target.insert(key, descriptor);
            }
            QmlValue::Map(target)
        }
        "is" => {
            let left = args.first().cloned().unwrap_or(QmlValue::Undefined);
            let right = args.get(1).cloned().unwrap_or(QmlValue::Undefined);
            let both_nan = matches!(
                (&left, &right),
                (QmlValue::Number(a), QmlValue::Number(b)) if a.is_nan() && b.is_nan()
            );
            let opposite_zero = matches!(
                (&left, &right),
                (QmlValue::Number(a), QmlValue::Number(b))
                    if *a == 0.0 && *b == 0.0 && a.is_sign_negative() != b.is_sign_negative()
            );
            QmlValue::Bool(both_nan || (!opposite_zero && left.strict_eq(&right)))
        }
        "hasOwn" => {
            let object = args.first().cloned().unwrap_or(QmlValue::Undefined);
            let key = args.get(1).map(QmlValue::to_js_string).unwrap_or_default();
            let found = match object {
                QmlValue::Map(map) => {
                    map.contains_key(&key) || map.contains_key(&getter_key(&key))
                }
                QmlValue::Array(values) => key
                    .parse::<usize>()
                    .is_ok_and(|index| index < values.len()),
                QmlValue::String(text) => key == "length"
                    || key.parse::<usize>().is_ok_and(|index| index < text.chars().count()),
                _ => false,
            };
            QmlValue::Bool(found)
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
                Some(QmlValue::Map(map)) => {
                    if let Some(QmlValue::Array(values)) = map.get("__iter_items") {
                        values.clone()
                    } else if let Some(QmlValue::Array(values)) = map.get("__set") {
                        values.clone()
                    } else if let Some(QmlValue::Array(values)) = map.get("__map") {
                        values.clone()
                    } else {
                        map.values().cloned().collect()
                    }
                }
                _ => Vec::new(),
            };
            Some(QmlValue::Array(values))
        }
        "of" => Some(QmlValue::Array(args.to_vec())),
        _ => None,
    }
}

fn promise_value_or_self(value: QmlValue) -> QmlValue {
    match value {
        QmlValue::Map(map) if map.contains_key("__promise") => QmlValue::Map(map),
        other => promise_fulfilled(other),
    }
}

fn call_promise_static(property: &str, args: &[QmlValue]) -> Result<QmlValue, JsError> {
    match property {
        "resolve" => Ok(promise_value_or_self(
            args.first().cloned().unwrap_or(QmlValue::Undefined),
        )),
        "reject" => Ok(promise_rejected(
            args.first().cloned().unwrap_or(QmlValue::Undefined),
        )),
        "all" => {
            let items = match args.first() {
                Some(QmlValue::Array(values)) => values.clone(),
                Some(other) => vec![other.clone()],
                None => Vec::new(),
            };
            let mut out = Vec::new();
            for item in items {
                if let QmlValue::Map(map) = &item {
                    if map.contains_key("__promise") {
                        if map
                            .get("__promise_state")
                            .map(QmlValue::to_js_string)
                            .as_deref()
                            == Some("rejected")
                        {
                            return Ok(promise_rejected(
                                map.get("__promise_value")
                                    .cloned()
                                    .unwrap_or(QmlValue::Undefined),
                            ));
                        }
                        out.push(
                            map.get("__promise_value")
                                .cloned()
                                .unwrap_or(QmlValue::Undefined),
                        );
                        continue;
                    }
                }
                out.push(item);
            }
            Ok(promise_fulfilled(QmlValue::Array(out)))
        }
        "race" => {
            let items = match args.first() {
                Some(QmlValue::Array(values)) => values.clone(),
                Some(other) => vec![other.clone()],
                None => Vec::new(),
            };
            if let Some(first) = items.into_iter().next() {
                Ok(promise_value_or_self(first))
            } else {
                Ok(promise_fulfilled(QmlValue::Undefined))
            }
        }
        other => Err(JsError::new(format!(
            "Promise.{other} is not supported by MiniJs"
        ))),
    }
}

fn promise_fulfilled(value: QmlValue) -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert("__promise".to_string(), QmlValue::Bool(true));
    map.insert(
        "__promise_state".to_string(),
        QmlValue::String("fulfilled".to_string()),
    );
    map.insert("__promise_value".to_string(), value);
    QmlValue::Map(map)
}

fn promise_rejected(value: QmlValue) -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert("__promise".to_string(), QmlValue::Bool(true));
    map.insert(
        "__promise_state".to_string(),
        QmlValue::String("rejected".to_string()),
    );
    map.insert("__promise_value".to_string(), value);
    QmlValue::Map(map)
}

fn call_builtin_value(kind: &str, args: &[QmlValue]) -> Result<QmlValue, JsError> {
    if let Some(method) = kind.strip_prefix("Math.") {
        return eval_math(method, args);
    }
    if let Some(method) = kind.strip_prefix("Object.") {
        if matches!(method, "hasOwnProperty" | "toString" | "valueOf" | "propertyIsEnumerable") {
            return Err(JsError::new(format!(
                "Object.prototype.{method} must be called with a receiver"
            )));
        }
        return call_object_static(method, args);
    }
    if let Some(method) = kind.strip_prefix("Array.") {
        if let Some(value) = call_array_static(method, args) {
            return Ok(value);
        }
        return Err(JsError::new(format!(
            "Array.{method} is not supported by MiniJs"
        )));
    }
    if let Some(method) = kind.strip_prefix("Number.") {
        return match method {
            "isFinite" => Ok(QmlValue::Bool(
                args.first()
                    .and_then(QmlValue::as_f64)
                    .is_some_and(f64::is_finite),
            )),
            "isInteger" => Ok(QmlValue::Bool(
                args.first()
                    .and_then(QmlValue::as_f64)
                    .is_some_and(|value| value.is_finite() && value.fract() == 0.0),
            )),
            "isSafeInteger" => Ok(QmlValue::Bool(
                args.first()
                    .and_then(QmlValue::as_f64)
                    .is_some_and(|value| {
                        value.is_finite()
                            && value.fract() == 0.0
                            && value.abs() <= 9_007_199_254_740_991.0
                    }),
            )),
            "isNaN" => Ok(QmlValue::Bool(matches!(
                args.first(),
                Some(QmlValue::Number(value)) if value.is_nan()
            ))),
            "parseInt" => Ok(QmlValue::Number(js_parse_int(args))),
            "parseFloat" => Ok(QmlValue::Number(js_parse_float(args))),
            other => Err(JsError::new(format!(
                "Number.{other} is not supported by MiniJs"
            ))),
        };
    }
    if let Some(method) = kind.strip_prefix("String.") {
        return match method {
            "fromCharCode" => Ok(QmlValue::String(
                args.iter()
                    .map(QmlValue::to_number_js)
                    .map(|code| {
                        char::from_u32((code as i64 & 0xffff) as u32).unwrap_or('\u{fffd}')
                    })
                    .collect(),
            )),
            "fromCodePoint" => Ok(QmlValue::String(
                args.iter()
                    .filter_map(|arg| arg.as_f64())
                    .filter_map(|code| char::from_u32(code as u32))
                    .collect(),
            )),
            "raw" => {
                let parts_opt = match args.first() {
                    Some(QmlValue::Array(parts)) => Some(parts.clone()),
                    Some(QmlValue::Map(map)) => {
                        if let Some(QmlValue::Array(raw)) = map.get("raw") {
                            Some(raw.clone())
                        } else {
                            let len = map
                                .get("length")
                                .and_then(QmlValue::as_f64)
                                .unwrap_or(0.0) as usize;
                            Some(
                                (0..len)
                                    .map(|i| {
                                        map.get(&i.to_string())
                                            .cloned()
                                            .unwrap_or(QmlValue::Undefined)
                                    })
                                    .collect(),
                            )
                        }
                    }
                    _ => None,
                };
                if let Some(parts) = parts_opt {
                    let mut out = String::new();
                    if let Some(first) = parts.first() {
                        out.push_str(&first.to_js_string());
                    }
                    for (index, part) in parts.iter().skip(1).enumerate() {
                        if let Some(arg) = args.get(index + 1) {
                            out.push_str(&arg.to_js_string());
                        }
                        out.push_str(&part.to_js_string());
                    }
                    Ok(QmlValue::String(out))
                } else {
                    Ok(QmlValue::String(String::new()))
                }
            }
            other => Err(JsError::new(format!(
                "String.{other} is not supported by MiniJs"
            ))),
        };
    }
    if let Some(method) = kind.strip_prefix("Promise.") {
        return call_promise_static(method, args);
    }
    if let Some(method) = kind.strip_prefix("JSON.") {
        return match method {
            "stringify" => {
                let value = args.first().cloned().unwrap_or(QmlValue::Undefined);
                json_stringify_value(&value, args.get(2).map(QmlValue::to_js_string).as_deref())
            }
            "parse" => json_parse(&args.first().map(QmlValue::to_js_string).unwrap_or_default()),
            other => Err(JsError::new(format!(
                "JSON.{other} is not supported by MiniJs"
            ))),
        };
    }
    if let Some(method) = kind.strip_prefix("Date.") {
        return match method {
            "UTC" => Ok(QmlValue::Number(date_utc_from_args(args))),
            "parse" => Ok(QmlValue::Number(
                parse_iso_date_ms(&args.first().map(QmlValue::to_js_string).unwrap_or_default())
                    .unwrap_or(f64::NAN),
            )),
            other => Err(JsError::new(format!(
                "Date.{other} is not supported by MiniJs"
            ))),
        };
    }
    if kind.starts_with("console.") {
        return Ok(QmlValue::Undefined);
    }
    match kind {
        "hasOwnProperty" => {
            let key = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            Ok(QmlValue::Bool(key == "length"))
        }
        "toString" => Ok(QmlValue::String("[object Object]".into())),
        "valueOf" => Ok(QmlValue::Map(BTreeMap::new())),
        "function" | "noop" => Ok(QmlValue::Undefined),
        "Error.toString" => Ok(QmlValue::String("[object Error]".into())),
        "Symbol" | "Proxy" => Err(JsError::new(format!(
            "{kind} is not supported by MiniJs"
        ))),
        other => {
            if let Some(value) = builtin_call(other, args, 0.0) {
                return Ok(value);
            }
            Err(JsError::new(format!(
                "built-in function {other} is not callable in this context"
            )))
        }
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

fn js_normalize_string(value: &str, form: &str) -> String {
    if !matches!(form, "NFD" | "NFKD") {
        return value.to_string();
    }
    let mut out = String::new();
    for ch in value.chars() {
        match ch {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => { out.push('a'); out.push('\u{0301}'); }
            'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' => { out.push('A'); out.push('\u{0301}'); }
            'é' | 'è' | 'ê' | 'ë' => { out.push('e'); out.push('\u{0301}'); }
            'É' | 'È' | 'Ê' | 'Ë' => { out.push('E'); out.push('\u{0301}'); }
            'í' | 'ì' | 'î' | 'ï' => { out.push('i'); out.push('\u{0301}'); }
            'Í' | 'Ì' | 'Î' | 'Ï' => { out.push('I'); out.push('\u{0301}'); }
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => { out.push('o'); out.push('\u{0301}'); }
            'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' => { out.push('O'); out.push('\u{0301}'); }
            'ú' | 'ù' | 'û' | 'ü' => { out.push('u'); out.push('\u{0301}'); }
            'Ú' | 'Ù' | 'Û' | 'Ü' => { out.push('U'); out.push('\u{0301}'); }
            'ñ' => { out.push('n'); out.push('\u{0303}'); }
            'Ñ' => { out.push('N'); out.push('\u{0303}'); }
            'ç' => { out.push('c'); out.push('\u{0327}'); }
            'Ç' => { out.push('C'); out.push('\u{0327}'); }
            other => out.push(other),
        }
    }
    out
}

fn expand_string_replacement(template: &str, matched: &str, offset: usize, original: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = template.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '$' && i + 1 < chars.len() {
            match chars[i + 1] {
                '$' => { out.push('$'); i += 2; continue; }
                '&' => { out.push_str(matched); i += 2; continue; }
                '`' => {
                    let end = char_to_byte(original, offset);
                    out.push_str(&original[..end]);
                    i += 2;
                    continue;
                }
                '\'' => {
                    let start = char_to_byte(original, offset + matched.chars().count());
                    out.push_str(&original[start..]);
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn call_string_method(
    value: &str,
    method: &str,
    args: &[QmlValue],
    cache: &Rc<RefCell<FastMap<(String, String), Option<Rc<JsRegex>>>>>,
) -> Result<QmlValue, JsError> {
    let chars = || value.chars().collect::<Vec<char>>();
    let arg_amount = |index: usize, default: f64| -> f64 {
        args.get(index)
            .filter(|arg| !matches!(arg, QmlValue::Undefined))
            .map(QmlValue::to_number_js)
            .filter(|number| !number.is_nan())
            .unwrap_or(default)
    };
    let arg_str = |index: usize| -> std::borrow::Cow<'_, str> {
        match args.get(index) {
            Some(QmlValue::String(text)) => std::borrow::Cow::Borrowed(text.as_str()),
            Some(value) => std::borrow::Cow::Owned(value.to_js_string()),
            None => std::borrow::Cow::Borrowed("undefined"),
        }
    };
    let limit_of = || -> Option<usize> {
        args.last()
            .filter(|_| args.len() >= 2 || method == "split")
            .and_then(|arg| match arg {
                QmlValue::Undefined => None,
                other => {
                    let number = other.to_number_js();
                    if number.is_nan() {
                        Some(0)
                    } else if number <= 0.0 {
                        Some(0)
                    } else if number.is_infinite() {
                        None
                    } else {
                        Some(number.trunc() as usize)
                    }
                }
            })
    };
    // `split` has its own limit at index 1; other methods do not.
    let split_limit = if method == "split" {
        args.get(1).and_then(|arg| match arg {
            QmlValue::Undefined => None,
            other => {
                let number = other.to_number_js();
                if number.is_nan() || number <= 0.0 {
                    Some(0)
                } else if number.is_infinite() {
                    None
                } else {
                    Some(number.trunc() as usize)
                }
            }
        })
    } else {
        None
    };
    let _ = limit_of;
    let result = match method {
        "trim" => QmlValue::String(value.trim().to_string()),
        "trimStart" | "trimLeft" => QmlValue::String(value.trim_start().to_string()),
        "trimEnd" | "trimRight" => QmlValue::String(value.trim_end().to_string()),
        "toLowerCase" | "toLocaleLowerCase" => QmlValue::String(value.to_lowercase()),
        "toUpperCase" | "toLocaleUpperCase" => QmlValue::String(value.to_uppercase()),
        "includes" => {
            let needle = arg_str(0).into_owned();
            let from = arg_amount(1, 0.0).max(0.0).trunc() as usize;
            let all = chars();
            let hay: String = all.iter().skip(from.min(all.len())).collect();
            QmlValue::Bool(hay.contains(needle.as_str()))
        }
        "startsWith" => {
            let needle = arg_str(0).into_owned();
            let from = arg_amount(1, 0.0).max(0.0).trunc() as usize;
            let all = chars();
            let hay: String = all.iter().skip(from.min(all.len())).collect();
            QmlValue::Bool(hay.starts_with(needle.as_str()))
        }
        "endsWith" => {
            let needle = arg_str(0).into_owned();
            let all = chars();
            let end = match args.get(1) {
                Some(QmlValue::Undefined) | None => all.len(),
                Some(other) => other.to_number_js().max(0.0).min(all.len() as f64) as usize,
            };
            let hay: String = all.iter().take(end).collect();
            QmlValue::Bool(hay.ends_with(needle.as_str()))
        }
        "indexOf" => {
            let needle = arg_str(0).into_owned();
            let all = chars();
            let from = arg_amount(1, 0.0);
            let from = if from < 0.0 { 0 } else { from.trunc() as usize };
            if from >= all.len() && !needle.is_empty() {
                QmlValue::Number(-1.0)
            } else {
                let start_byte = char_to_byte(value, from);
                match value[start_byte..].find(needle.as_str()) {
                    Some(byte_index) => QmlValue::Number(
                        (from + value[start_byte..start_byte + byte_index].chars().count()) as f64
                    ),
                    None => QmlValue::Number(-1.0),
                }
            }
        }
        "lastIndexOf" => {
            let needle = arg_str(0).into_owned();
            let all = chars();
            let max_from = match args.get(1) {
                Some(QmlValue::Undefined) | None => all.len(),
                Some(other) => {
                    let value = other.to_number_js();
                    if value.is_nan() { 0 } else if value < 0.0 { 0 } else if value.is_infinite() { all.len() } else { (value.trunc() as usize).min(all.len()) }
                }
            };
            let mut found = -1.0;
            for index in 0..=all.len() {
                if index > max_from {
                    break;
                }
                let byte_index = char_to_byte(value, index);
                if value[byte_index..].starts_with(needle.as_str()) {
                    found = index as f64;
                }
            }
            QmlValue::Number(found)
        }
        "slice" | "substring" | "substr" => {
            let all = chars();
            let len = all.len() as i64;
            let start_raw = args
                .first()
                .filter(|arg| !matches!(arg, QmlValue::Undefined))
                .map(QmlValue::to_number_js)
                .unwrap_or(0.0);
            let start_raw = if start_raw.is_nan() { 0 } else { start_raw.trunc() as i64 };
            if method == "substr" {
                let mut start = start_raw;
                if start < 0 {
                    start = (len + start).max(0);
                }
                start = start.clamp(0, len);
                let count = match args.get(1) {
                    Some(QmlValue::Undefined) | None => len - start,
                    Some(other) => {
                        let value = other.to_number_js();
                        if value.is_nan() { 0 } else { value.trunc().max(0.0) as i64 }
                    }
                };
                let end = (start + count).min(len);
                QmlValue::String(all[start as usize..end as usize].iter().collect())
            } else {
                let normalize = |raw: i64, allow_negative: bool| -> usize {
                    let mut index = raw;
                    if allow_negative && index < 0 {
                        index = (len + index).max(0);
                    }
                    index.clamp(0, len) as usize
                };
                let end_raw = match args.get(1) {
                    Some(QmlValue::Undefined) | None => len,
                    Some(other) => {
                        let value = other.to_number_js();
                        if value.is_nan() { 0 } else { value.trunc() as i64 }
                    }
                };
                let allow_negative = method == "slice";
                let start = normalize(start_raw, allow_negative);
                let end = normalize(end_raw, allow_negative);
                let (start, end) = if method == "substring" && start > end {
                    (end, start)
                } else {
                    (start, end)
                };
                let text: String = if start < end {
                    all[start..end].iter().collect()
                } else {
                    String::new()
                };
                QmlValue::String(text)
            }
        }
        "split" => {
            let limit = split_limit.unwrap_or(usize::MAX);
            if limit == 0 {
                QmlValue::Array(Vec::new())
            } else if let Some(QmlValue::Map(map)) = args.first() {
                if map.contains_key("__regex") {
                    if let Some(regex) = regex_from_qml(map, cache) {
                        let mut parts: Vec<QmlValue> = Vec::new();
                        let mut last_char = 0usize;
                        let mut search_char = 0usize;
                        let total_chars = value.chars().count();
                        while search_char <= total_chars && parts.len() < limit {
                            let Some((start, end, groups)) = regex_exec_from(&regex, value, search_char, false) else { break };
                            if start == end && start == last_char && search_char > 0 {
                                if search_char >= total_chars { break; }
                                search_char += 1;
                                continue;
                            }
                            let start_byte = char_to_byte(value, start);
                            let last_byte = char_to_byte(value, last_char);
                            parts.push(QmlValue::String(value[last_byte..start_byte].to_string()));
                            for group in groups {
                                if parts.len() >= limit { break; }
                                parts.push(match group {
                                    Some(text) => QmlValue::String(text),
                                    None => QmlValue::Undefined,
                                });
                            }
                            last_char = end;
                            search_char = if end == start { start + 1 } else { end };
                        }
                        if parts.len() < limit {
                            let last_byte = char_to_byte(value, last_char);
                            parts.push(QmlValue::String(value[last_byte..].to_string()));
                        }
                        QmlValue::Array(parts)
                    } else {
                        QmlValue::Array(vec![QmlValue::String(value.to_string())])
                    }
                } else {
                    let needle = arg_str(0).into_owned();
                    let mut out: Vec<QmlValue> = value
                        .split(needle.as_str())
                        .take(limit)
                        .map(|part| QmlValue::String(part.to_string()))
                        .collect();
                    if out.is_empty() && limit > 0 {
                        out.push(QmlValue::String(value.to_string()));
                    }
                    QmlValue::Array(out)
                }
            } else if args.is_empty() || matches!(args.first(), Some(QmlValue::Undefined)) {
                QmlValue::Array(vec![QmlValue::String(value.to_string())])
            } else {
                let separator = arg_str(0).into_owned();
                if separator.is_empty() {
                    QmlValue::Array(
                        value
                            .chars()
                            .take(limit)
                            .map(|ch| QmlValue::String(ch.to_string()))
                            .collect(),
                    )
                } else {
                    QmlValue::Array(
                        value
                            .split(separator.as_ref() as &str)
                            .take(limit)
                            .map(|part| QmlValue::String(part.to_string()))
                            .collect(),
                    )
                }
            }
        }
        "charAt" => {
            let all = chars();
            let index = arg_amount(0, 0.0).trunc() as i64;
            let text = if index >= 0 {
                all.get(index as usize).map(|ch| ch.to_string()).unwrap_or_default()
            } else {
                String::new()
            };
            QmlValue::String(text)
        }
        "charCodeAt" => {
            let all = chars();
            let index = arg_amount(0, 0.0).trunc() as i64;
            let code = if index >= 0 {
                all.get(index as usize).map(|ch| *ch as u32 as f64).unwrap_or(f64::NAN)
            } else {
                f64::NAN
            };
            QmlValue::Number(code)
        }
        "codePointAt" => {
            let all = chars();
            let index = arg_amount(0, 0.0).trunc() as i64;
            let code = if index >= 0 {
                all.get(index as usize).map(|ch| *ch as u32 as f64)
            } else {
                None
            };
            match code {
                Some(code) => QmlValue::Number(code),
                None => QmlValue::Undefined,
            }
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
            let count = arg_amount(0, 0.0).max(0.0).trunc() as usize;
            QmlValue::String(value.repeat(count.min(10_000)))
        }
        "replace" | "replaceAll" => {
            let replacement = args.get(1).map(QmlValue::to_js_string).unwrap_or_else(|| "undefined".to_string());
            if let Some(QmlValue::Map(map)) = args.first() {
                if map.contains_key("__regex") {
                    if let Some(regex) = regex_from_qml(map, cache) {
                        let global = method == "replaceAll"
                            || map
                                .get("__flags")
                                .map(|flags| flags.to_js_string().contains('g'))
                                .unwrap_or(false);
                        let hits = if global {
                            regex_all_hits(&regex, value, 0)
                        } else {
                            regex.captures(value, 0, false).into_iter().collect()
                        };
                        let mut out = String::new();
                        let mut last = 0usize;
                        for hit in hits {
                            out.push_str(&value[last..hit.start_byte]);
                            out.push_str(&expand_replacement(&replacement, &hit));
                            last = hit.end_byte;
                        }
                        out.push_str(&value[last..]);
                        return Ok(QmlValue::String(out));
                    }
                }
            }
            let search = arg_str(0).into_owned();
            if method == "replaceAll" {
                let mut out = String::new();
                let mut rest = value;
                let mut offset = 0usize;
                if search.is_empty() {
                    for (idx, ch) in value.char_indices() {
                        out.push_str(&expand_string_replacement(&replacement, "", offset, value));
                        out.push(ch);
                        offset += 1;
                        let _ = idx;
                    }
                    out.push_str(&expand_string_replacement(&replacement, "", offset, value));
                } else {
                    while let Some(index) = rest.find(search.as_str()) {
                        out.push_str(&rest[..index]);
                        out.push_str(&expand_string_replacement(&replacement, search.as_str(), offset, value));
                        rest = &rest[index + search.len()..];
                        offset += rest[..0].chars().count();
                        offset += search.chars().count();
                    }
                    out.push_str(rest);
                }
                QmlValue::String(out)
            } else if let Some(index) = value.find(search.as_str()) {
                let offset = value[..index].chars().count();
                let mut out = String::new();
                out.push_str(&value[..index]);
                out.push_str(&expand_string_replacement(&replacement, search.as_str(), offset, value));
                out.push_str(&value[index + search.len()..]);
                QmlValue::String(out)
            } else {
                QmlValue::String(value.to_string())
            }
        }
        "match" => {
            if let Some(QmlValue::Map(map)) = args.first() {
                if map.contains_key("__regex") {
                    if let Some(regex) = regex_from_qml(map, cache) {
                        let global = map
                            .get("__flags")
                            .map(|flags| flags.to_js_string().contains('g'))
                            .unwrap_or(false);
                        if global {
                            let mut matches = Vec::new();
                            let mut search_char = 0usize;
                            let total_chars = value.chars().count();
                            while search_char <= total_chars {
                                let Some((start, end, _)) = regex_exec_from(&regex, value, search_char, false) else { break };
                                let start_byte = char_to_byte(value, start);
                                let end_byte = char_to_byte(value, end);
                                matches.push(QmlValue::String(value[start_byte..end_byte].to_string()));
                                search_char = if end == start { end + 1 } else { end };
                                if end == start && end >= total_chars { break; }
                            }
                            if matches.is_empty() {
                                QmlValue::Null
                            } else {
                                QmlValue::Array(matches)
                            }
                        } else {
                            match regex_exec_from_full(&regex, value, 0, false) {
                                Some((start, end, groups, named)) => {
                                    regex_match_values_named(
                                        value, start, end, &groups, &named,
                                    )
                                }
                                None => QmlValue::Null,
                            }
                        }
                    } else {
                        QmlValue::Null
                    }
                } else {
                    QmlValue::Null
                }
            } else {
                let needle = arg_str(0).into_owned();
                if let Some(index) = value.find(&needle) {
                    if needle.is_empty() {
                        QmlValue::Array(vec![QmlValue::String(String::new())])
                    } else {
                        let _ = index;
                        QmlValue::Array(vec![QmlValue::String(needle)])
                    }
                } else {
                    QmlValue::Null
                }
            }
        }
        "matchAll" => {
            if let Some(QmlValue::Map(map)) = args.first() {
                if map.contains_key("__regex") {
                    if let Some(regex) = regex_from_qml(map, cache) {
                        let mut out = Vec::new();
                        let mut search_char = map
                            .get("__last_index")
                            .and_then(QmlValue::as_f64)
                            .map(|value| value.max(0.0).trunc() as usize)
                            .unwrap_or(0);
                        let total_chars = value.chars().count();
                        loop {
                            let Some((start, end, groups, named)) = regex_exec_from_full(&regex, value, search_char, false) else { break };
                            out.push(regex_match_values_named(value, start, end, &groups, &named));
                            search_char = if end == start { end + 1 } else { end };
                            if end == start && end >= total_chars { break; }
                            if search_char > total_chars { break; }
                        }
                        QmlValue::Array(out)
                    } else {
                        QmlValue::Array(Vec::new())
                    }
                } else {
                    QmlValue::Array(Vec::new())
                }
            } else {
                let needle = arg_str(0).into_owned();
                let mut out = Vec::new();
                let mut cursor = 0usize;
                while let Some(relative) = value[cursor..].find(&needle) {
                    let start = cursor + relative;
                    out.push(QmlValue::Array(vec![QmlValue::String(needle.clone())]));
                    cursor = if needle.is_empty() { start + 1 } else { start + needle.len() };
                    if cursor > value.len() { break; }
                }
                QmlValue::Array(out)
            }
        }
        "search" => {
            if let Some(QmlValue::Map(map)) = args.first() {
                if let Some(regex) = regex_from_qml(map, cache) {
                    match regex_exec_from(&regex, value, 0, false) {
                        Some((start, _, _)) => QmlValue::Number(start as f64),
                        None => QmlValue::Number(-1.0),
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
            let width = arg_amount(0, 0.0).max(0.0) as usize;
            let fill = if args.len() > 1 {
                args[1].to_js_string()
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
        "at" => {
            let all = chars();
            let len = all.len() as i64;
            let index = arg_amount(0, 0.0).trunc() as i64;
            let index = if index < 0 { len + index } else { index };
            if index >= 0 && index < len {
                QmlValue::String(all[index as usize].to_string())
            } else {
                QmlValue::Undefined
            }
        }
        "normalize" => {
            let form = arg_str(0).into_owned();
            QmlValue::String(js_normalize_string(value, &form))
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
                .filter(|value| !matches!(value, QmlValue::Undefined))
                .map(QmlValue::to_number_js)
                .map(|v| if v.is_nan() { 0 } else { v.trunc() as i64 })
                .unwrap_or(0);
            let start = if start_raw < 0 {
                (len + start_raw).max(0) as usize
            } else {
                start_raw.min(len).max(0) as usize
            };
            let delete_count = if args.len() >= 2 {
                args.get(1)
                    .filter(|value| !matches!(value, QmlValue::Undefined))
                    .map(QmlValue::to_number_js)
                    .map(|v| if v.is_nan() { 0 } else { v.trunc().max(0.0) as usize })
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
            if let Some(callback) = args.first().cloned() {
                if matches!(callback, QmlValue::Function(_)) {
                    return Err(JsError::new("sort callback requires interpreter"));
                }
            }
            values.sort_by(|a, b| {
                let a = match a {
                    QmlValue::Null | QmlValue::Undefined => String::new(),
                    other => other.to_js_string(),
                };
                let b = match b {
                    QmlValue::Null | QmlValue::Undefined => String::new(),
                    other => other.to_js_string(),
                };
                a.cmp(&b)
            });
            Ok(QmlValue::Array(values.clone()))
        }
        "fill" => {
            let fill = args.first().cloned().unwrap_or(QmlValue::Undefined);
            let len = values.len() as i64;
            let start = match args.get(1) {
                Some(QmlValue::Undefined) | None => 0usize,
                Some(other) => {
                    let mut i = other.to_number_js().trunc() as i64;
                    if i < 0 { i = (len + i).max(0); }
                    i.clamp(0, len) as usize
                }
            };
            let end = match args.get(2) {
                Some(QmlValue::Undefined) | None => values.len(),
                Some(other) => {
                    let mut i = other.to_number_js().trunc() as i64;
                    if i < 0 { i = (len + i).max(0); }
                    i.clamp(0, len) as usize
                }
            };
            for index in start..end.min(values.len()) {
                values[index] = fill.clone();
            }
            Ok(QmlValue::Array(values.clone()))
        }
        "copyWithin" => {
            let len = values.len() as i64;
            let normalize = |raw: f64| -> usize {
                let mut i = if raw.is_nan() { 0 } else { raw.trunc() as i64 };
                if i < 0 { i = (len + i).max(0); }
                i.clamp(0, len) as usize
            };
            let target = normalize(args.first().map(QmlValue::to_number_js).unwrap_or(0.0));
            let start = normalize(args.get(1).map(QmlValue::to_number_js).unwrap_or(0.0));
            let end = normalize(args.get(2).map(QmlValue::to_number_js).unwrap_or(len as f64));
            let copied: Vec<QmlValue> = values[start..end.min(values.len())].to_vec();
            let max = values.len().saturating_sub(target);
            let count = copied.len().min(max);
            for (offset, item) in copied.into_iter().take(count).enumerate() {
                values[target + offset] = item;
            }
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
            let len = values.len() as i64;
            let from = match args.get(1) {
                Some(QmlValue::Undefined) | None => 0i64,
                Some(other) => {
                    let value = other.to_number_js();
                    if value.is_nan() { 0 } else if value < 0.0 { (len + value.trunc() as i64).max(0) } else { (value.trunc() as i64).min(len) }
                }
            };
            let position = if from >= len {
                -1.0
            } else {
                values[from as usize..]
                    .iter()
                    .position(|value| value.strict_eq(&needle))
                    .map(|index| (from as usize + index) as f64)
                    .unwrap_or(-1.0)
            };
            QmlValue::Number(position)
        }
        "lastIndexOf" => {
            let needle = args.first().cloned().unwrap_or(QmlValue::Undefined);
            let len = values.len() as i64;
            let from = match args.get(1) {
                Some(QmlValue::Undefined) | None => len - 1,
                Some(other) => {
                    let value = other.to_number_js();
                    if value.is_nan() { 0 } else if value < 0.0 { len + value.trunc() as i64 } else { (value.trunc() as i64).min(len - 1) }
                }
            };
            let mut found = -1.0;
            let mut index = from.min(len - 1);
            while index >= 0 {
                if values[index as usize].strict_eq(&needle) {
                    found = index as f64;
                    break;
                }
                index -= 1;
            }
            QmlValue::Number(found)
        }
        "includes" => {
            let needle = args.first().cloned().unwrap_or(QmlValue::Undefined);
            let len = values.len() as i64;
            let from = match args.get(1) {
                Some(QmlValue::Undefined) | None => 0i64,
                Some(other) => {
                    let value = other.to_number_js();
                    if value.is_nan() { 0 } else if value < 0.0 { (len + value.trunc() as i64).max(0) } else { value.trunc() as i64 }
                }
            };
            let same = |a: &QmlValue, b: &QmlValue| -> bool {
                if let (QmlValue::Number(x), QmlValue::Number(y)) = (a, b) {
                    x == y || (x.is_nan() && y.is_nan())
                } else {
                    a.strict_eq(b)
                }
            };
            let found = if from < 0 || from >= len {
                false
            } else {
                values[from as usize..].iter().any(|value| same(value, &needle))
            };
            QmlValue::Bool(found)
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
                    .filter(|arg| !matches!(arg, QmlValue::Undefined))
                    .map(QmlValue::to_number_js)
                    .map(|v| if v.is_nan() { 0 } else { v.trunc() as i64 })
                    .unwrap_or(0),
            );
            let end = normalize(
                args.get(1)
                    .filter(|arg| !matches!(arg, QmlValue::Undefined))
                    .map(QmlValue::to_number_js)
                    .map(|v| if v.is_nan() { 0 } else { v.trunc() as i64 })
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
                .filter(|arg| !matches!(arg, QmlValue::Undefined))
                .map(QmlValue::to_number_js)
                .map(|v| if v.is_nan() { 0 } else { v.trunc() as i64 })
                .unwrap_or(0);
            let index = if index < 0 { len + index } else { index };
            if index >= 0 && index < len {
                values[index as usize].clone()
            } else {
                QmlValue::Undefined
            }
        }
        "toString" | "toLocaleString" => QmlValue::String(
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
                .filter(|arg| !matches!(arg, QmlValue::Undefined))
                .and_then(QmlValue::as_f64)
                .map(|v| {
                    let mut i = v.trunc() as i64;
                    if i < 0 { i = (len + i).max(0); }
                    i.clamp(0, len) as usize
                })
                .unwrap_or(0);
            let end = args
                .get(2)
                .filter(|arg| !matches!(arg, QmlValue::Undefined))
                .and_then(QmlValue::as_f64)
                .map(|v| {
                    let mut i = v.trunc() as i64;
                    if i < 0 { i = (len + i).max(0); }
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
            let depth = match args.first() {
                Some(QmlValue::Number(value)) if value.is_infinite() => 1000,
                Some(QmlValue::Undefined) | None => 1,
                Some(value) => {
                    let number = value.to_number_js();
                    if number.is_nan() { 0 } else { number.max(0.0).trunc() as usize }
                }
            };
            QmlValue::Array(flatten_array(values, depth.min(1000)))
        }
        "copyWithin" => {
            let mut out = values.to_vec();
            mutate_array_in_place(&mut out, "copyWithin", args)?;
            QmlValue::Array(out)
        }
        "reverse" => {
            let mut out = values.to_vec();
            out.reverse();
            QmlValue::Array(out)
        }
        "sort" => {
            let mut out = values.to_vec();
            out.sort_by(|a, b| {
                let a = match a {
                    QmlValue::Null | QmlValue::Undefined => String::new(),
                    other => other.to_js_string(),
                };
                let b = match b {
                    QmlValue::Null | QmlValue::Undefined => String::new(),
                    other => other.to_js_string(),
                };
                a.cmp(&b)
            });
            QmlValue::Array(out)
        }
        "keys" => QmlValue::Array(
            (0..values.len())
                .map(|index| QmlValue::Number(index as f64))
                .collect(),
        ),
        "values" => QmlValue::Array(values.to_vec()),
        "entries" => QmlValue::Array(
            values
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    QmlValue::Array(vec![QmlValue::Number(index as f64), value.clone()])
                })
                .collect(),
        ),
        other => {
            return Err(JsError::new(format!(
                "Array.{other} is not supported by MiniJs"
            )));
        }
    };
    Ok(result)
}

fn format_radix_integer(mut value: u64, radix: u32) -> String {
    if value == 0 {
        return "0".to_string();
    }
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    while value > 0 {
        out.push(digits[(value % radix as u64) as usize] as char);
        value /= radix as u64;
    }
    out.iter().rev().collect()
}

fn js_number_to_radix(value: f64, radix: u32) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-Infinity".to_string()
        } else {
            "Infinity".to_string()
        };
    }
    if value == 0.0 {
        return "0".to_string();
    }
    let negative = value < 0.0;
    let abs = value.abs();
    let integer = abs.trunc() as u64;
    let fraction = abs - abs.trunc();
    let mut out = format_radix_integer(integer, radix);
    if fraction > 0.0 {
        let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
        out.push('.');
        let mut frac = fraction;
        for _ in 0..16 {
            frac *= radix as f64;
            let digit = frac.floor() as usize;
            out.push(digits[digit.min(radix as usize - 1)] as char);
            frac -= digit as f64;
            if frac <= 1e-12 {
                break;
            }
        }
    }
    if negative {
        format!("-{out}")
    } else {
        out
    }
}

fn js_number_to_precision(value: f64, precision: usize) -> String {
    if !value.is_finite() {
        return QmlValue::Number(value).to_js_string();
    }
    if value == 0.0 {
        if precision <= 1 {
            return "0".to_string();
        }
        return format!("0.{}", "0".repeat(precision - 1));
    }
    let abs = value.abs();
    let exponent = abs.log10().floor() as i32;
    if exponent < -6 || exponent >= precision as i32 {
        let text = format!("{:.*e}", precision.saturating_sub(1), value);
        if let Some((mantissa, exp)) = text.split_once('e') {
            let exp_num: i32 = exp.parse().unwrap_or(0);
            let sign = if exp_num >= 0 { "+" } else { "-" };
            return format!("{mantissa}e{sign}{}", exp_num.abs());
        }
        text
    } else {
        let decimals = (precision as i32 - (exponent + 1)).max(0) as usize;
        format!("{value:.decimals$}")
    }
}

fn call_number_method(value: f64, method: &str, args: &[QmlValue]) -> Result<QmlValue, JsError> {
    let result = match method {
        "toString" => {
            let radix = args
                .first()
                .filter(|arg| !matches!(arg, QmlValue::Undefined))
                .map(QmlValue::to_number_js)
                .filter(|value| value.is_finite())
                .map(|value| value.trunc() as u32)
                .unwrap_or(10);
            if !(2..=36).contains(&radix) {
                return Err(JsError::new("toString() radix argument must be between 2 and 36"));
            }
            if radix == 10 {
                QmlValue::String(QmlValue::Number(value).to_js_string())
            } else {
                QmlValue::String(js_number_to_radix(value, radix))
            }
        }
        "toFixed" => {
            let digits = args
                .first()
                .filter(|arg| !matches!(arg, QmlValue::Undefined))
                .map(QmlValue::to_number_js)
                .filter(|value| value.is_finite())
                .map(|value| value.clamp(0.0, 100.0) as usize)
                .unwrap_or(0);
            if !value.is_finite() || value.abs() >= 1e21 {
                QmlValue::String(QmlValue::Number(value).to_js_string())
            } else {
                QmlValue::String(format!("{value:.digits$}"))
            }
        }
        "toExponential" => {
            if !value.is_finite() {
                QmlValue::String(QmlValue::Number(value).to_js_string())
            } else {
                let text = match args.first().filter(|arg| !matches!(arg, QmlValue::Undefined)) {
                    Some(arg) => {
                        let digits = arg
                            .to_number_js()
                            .clamp(0.0, 100.0) as usize;
                        format!("{value:.digits$e}")
                    }
                    None => format!("{value:e}"),
                };
                if let Some((mantissa, exp)) = text.split_once('e') {
                    let exp_num: i32 = exp.parse().unwrap_or(0);
                    let sign = if exp_num >= 0 { "+" } else { "-" };
                    QmlValue::String(format!("{mantissa}e{sign}{}", exp_num.abs()))
                } else {
                    QmlValue::String(text)
                }
            }
        }
        "toPrecision" => {
            match args.first().filter(|arg| !matches!(arg, QmlValue::Undefined)) {
                None => QmlValue::String(QmlValue::Number(value).to_js_string()),
                Some(arg) => {
                    let precision = arg.to_number_js();
                    if !precision.is_finite() || precision < 1.0 || precision > 100.0 {
                        return Err(JsError::new("toPrecision() argument must be between 1 and 100"));
                    }
                    QmlValue::String(js_number_to_precision(value, precision.trunc() as usize))
                }
            }
        }
        "valueOf" => QmlValue::Number(value),
        "toLocaleString" => QmlValue::String(QmlValue::Number(value).to_js_string()),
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

fn json_escape_string(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            other => out.push(other),
        }
    }
    out
}

fn json_stringify_inner(value: &QmlValue, gap: Option<&str>, depth: usize) -> Option<String> {
    match value {
        QmlValue::Undefined | QmlValue::Function(_) => None,
        QmlValue::Null => Some("null".to_string()),
        QmlValue::Bool(value) => Some(value.to_string()),
        QmlValue::Number(value) => {
            if value.is_finite() {
                Some(QmlValue::Number(*value).to_js_string())
            } else {
                Some("null".to_string())
            }
        }
        QmlValue::String(value) => Some(format!("\"{}\"", json_escape_string(value))),
        QmlValue::Array(values) => {
            if values.is_empty() {
                return Some("[]".to_string());
            }
            let mut items = Vec::new();
            for item in values {
                items.push(
                    json_stringify_inner(item, gap, depth + 1)
                        .unwrap_or_else(|| "null".to_string()),
                );
            }
            if let Some(gap) = gap {
                let indent = gap.repeat(depth + 1);
                let closing = gap.repeat(depth);
                Some(format!(
                    "[\n{}\n{}]",
                    items
                        .iter()
                        .map(|item| format!("{indent}{item}"))
                        .collect::<Vec<_>>()
                        .join(",\n"),
                    closing
                ))
            } else {
                Some(format!("[{}]", items.join(",")))
            }
        }
        QmlValue::Map(map) => {
            if map.contains_key("__date_ms") {
                let ms = map.get("__date_ms").and_then(QmlValue::as_f64).unwrap_or(f64::NAN);
                if ms.is_finite() {
                    let (year, month, day, hours, minutes, seconds, millis) = date_decompose(ms);
                    return Some(format!(
                        "\"{year:04}-{month:02}-{day:02}T{hours:02}:{minutes:02}:{seconds:02}.{millis:03}Z\""
                    ));
                }
                return Some("null".to_string());
            }
            let mut entries = Vec::new();
            let mut keys: Vec<String> = map
                .iter()
                .filter(|(key, _)| !is_internal_key(key))
                .map(|(key, _)| key.clone())
                .collect();
            // Include getter properties as well.
            for key in map.keys() {
                if let Some(name) = key.strip_prefix("__get:") {
                    if !keys.iter().any(|existing| existing == name) {
                        keys.push(name.to_string());
                    }
                }
            }
            keys.sort();
            for key in keys {
                let one_line = json_escape_string(&key);
                let value_text = if let Some(getter) = map.get(&getter_key(&key)) {
                    let _ = getter;
                    Some("null".to_string())
                } else {
                    match map.get(&key) {
                        Some(value) => json_stringify_inner(value, gap, depth + 1),
                        None => Some("null".to_string()),
                    }
                };
                if let Some(value_text) = value_text {
                    entries.push((one_line, value_text));
                }
            }
            if entries.is_empty() {
                return Some("{}".to_string());
            }
            if let Some(gap) = gap {
                let indent = gap.repeat(depth + 1);
                let closing = gap.repeat(depth);
                Some(format!(
                    "{{\n{}\n{}}}",
                    entries
                        .iter()
                        .map(|(key, value)| format!("{indent}\"{key}\": {value}"))
                        .collect::<Vec<_>>()
                        .join(",\n"),
                    closing
                ))
            } else {
                Some(format!(
                    "{{{}}}",
                    entries
                        .iter()
                        .map(|(key, value)| format!("\"{key}\":{value}"))
                        .collect::<Vec<_>>()
                        .join(",")
                ))
            }
        }
        QmlValue::Object(_) => Some("{}".to_string()),
    }
}

fn json_stringify_value(value: &QmlValue, pretty: Option<&str>) -> Result<QmlValue, JsError> {
    let gap = pretty.and_then(|text| {
        if text.is_empty() {
            None
        } else if let Ok(number) = text.parse::<usize>() {
            Some(" ".repeat(number.min(10)))
        } else {
            Some(text.chars().take(10).collect())
        }
    });
    match json_stringify_inner(value, gap.as_deref(), 0) {
        Some(text) => Ok(QmlValue::String(text)),
        None => Ok(QmlValue::Undefined),
    }
}

#[allow(dead_code)]
fn json_stringify(value: &QmlValue) -> String {
    json_stringify_inner(value, None, 0).unwrap_or_else(|| "null".to_string())
}

// Keep ObjectId referenced in this module for FunctionInfo re-exports and
// future native method signatures.
#[allow(dead_code)]
fn _object_id_marker() -> Option<ObjectId> {
    None
}
