//! Dynamic value model shared by properties, bindings and the scripting layer.

use std::collections::BTreeMap;
use std::fmt;

use qml_syntax::PropertyKind;

use crate::object::ObjectId;

/// Reference to a callable value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FunctionRef {
    /// A function declared on a QML object.
    Qml { owner: ObjectId, name: String },
    /// A named built-in function (mostly used for diagnostics/future JS bridge).
    Builtin(String),
    /// A MiniJs closure stored in the interpreter's closure table.
    Local(u64),
    /// A QML signal exposed as a callable handle with `.connect()`/`.disconnect()`.
    Signal { owner: ObjectId, signal: String },
}

/// A dynamically typed QML/JavaScript value.
#[derive(Debug, Clone, PartialEq)]
pub enum QmlValue {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<QmlValue>),
    /// Reference to an object in the runtime arena.
    Object(ObjectId),
    /// Plain JavaScript-style object/map (object literals, data bags).
    Map(BTreeMap<String, QmlValue>),
    /// Function value (QML function reference or built-in marker).
    Function(FunctionRef),
}

impl Default for QmlValue {
    fn default() -> Self {
        Self::Undefined
    }
}

impl QmlValue {
    /// JavaScript truthiness.
    pub fn is_truthy(&self) -> bool {
        match self {
            Self::Undefined | Self::Null => false,
            Self::Bool(value) => *value,
            Self::Number(value) => *value != 0.0 && !value.is_nan(),
            Self::String(value) => !value.is_empty(),
            Self::Array(_) | Self::Object(_) | Self::Map(_) | Self::Function(_) => true,
        }
    }

    /// True for `undefined` and `null`.
    pub fn is_nullish(&self) -> bool {
        matches!(self, Self::Undefined | Self::Null)
    }

    /// JavaScript `typeof` result.
    pub fn type_of(&self) -> &'static str {
        match self {
            Self::Undefined => "undefined",
            Self::Null => "object",
            Self::Bool(_) => "boolean",
            Self::Number(_) => "number",
            Self::String(_) => "string",
            Self::Array(_) | Self::Object(_) | Self::Map(_) => "object",
            Self::Function(_) => "function",
        }
    }

    /// JavaScript `Number(value)` conversion (may yield `NaN`).
    pub fn to_number_js(&self) -> f64 {
        match self {
            Self::Undefined => f64::NAN,
            Self::Null => 0.0,
            Self::Bool(value) => {
                if *value {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Number(value) => *value,
            Self::String(value) => {
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    0.0
                } else if let Some(hex) = trimmed
                    .strip_prefix("0x")
                    .or_else(|| trimmed.strip_prefix("0X"))
                {
                    u64::from_str_radix(hex, 16)
                        .map(|v| v as f64)
                        .unwrap_or(f64::NAN)
                } else {
                    trimmed.parse::<f64>().unwrap_or(f64::NAN)
                }
            }
            Self::Array(values) => {
                if values.is_empty() {
                    0.0
                } else {
                    Self::String(Self::join_array(values, ",")).to_number_js()
                }
            }
            Self::Object(_) | Self::Map(_) | Self::Function(_) => f64::NAN,
        }
    }

    /// JavaScript `String(value)` conversion.
    pub fn to_js_string(&self) -> String {
        match self {
            Self::Undefined => "undefined".to_string(),
            Self::Null => "null".to_string(),
            Self::Bool(value) => {
                if *value {
                    "true".to_string()
                } else {
                    "false".to_string()
                }
            }
            Self::Number(value) => format_number(*value),
            Self::String(value) => value.clone(),
            Self::Array(values) => Self::join_array(values, ","),
            Self::Object(_) => "[object Object]".to_string(),
            Self::Map(_) => "[object Object]".to_string(),
            Self::Function(_) => "function () { [native code] }".to_string(),
        }
    }

    fn join_array(values: &[QmlValue], separator: &str) -> String {
        values
            .iter()
            .map(|value| match value {
                QmlValue::Null | QmlValue::Undefined => String::new(),
                other => other.to_js_string(),
            })
            .collect::<Vec<_>>()
            .join(separator)
    }

    /// Strict equality (`===`). Objects compare by identity; arrays/maps compare
    /// structurally because this runtime passes them by value.
    pub fn strict_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Undefined, Self::Undefined) => true,
            (Self::Null, Self::Null) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Number(a), Self::Number(b)) => a == b,
            (Self::String(a), Self::String(b)) => a == b,
            (Self::Array(a), Self::Array(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.strict_eq(y))
            }
            (Self::Object(a), Self::Object(b)) => a == b,
            (Self::Map(a), Self::Map(b)) => {
                a.len() == b.len()
                    && a.iter().all(|(key, value)| {
                        b.get(key).is_some_and(|other| value.strict_eq(other))
                    })
            }
            (Self::Function(a), Self::Function(b)) => a == b,
            _ => false,
        }
    }

    /// Loose equality (`==`), covering the primitive coercions needed by QML.
    pub fn loose_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Undefined | Self::Null, Self::Undefined | Self::Null) => true,
            (Self::Bool(_), _) | (_, Self::Bool(_)) => {
                self.to_number_js() == other.to_number_js()
            }
            (Self::Number(_), _) | (_, Self::Number(_)) => {
                self.to_number_js() == other.to_number_js()
            }
            _ => self.strict_eq(other),
        }
    }

    /// Convert a value to the representation stored in a property of `kind`.
    pub fn coerce(self, kind: PropertyKind) -> Self {
        match kind {
            PropertyKind::Int => {
                let number = js_round_to_int(self.to_number_js());
                Self::Number(number)
            }
            PropertyKind::Real => Self::Number(self.to_number_js()),
            PropertyKind::Bool => Self::Bool(self.is_truthy()),
            PropertyKind::String | PropertyKind::Color | PropertyKind::Url => {
                Self::String(self.to_js_string())
            }
            PropertyKind::List => match self {
                Self::Array(values) => Self::Array(values),
                Self::Undefined | Self::Null => Self::Array(Vec::new()),
                other => Self::Array(vec![other]),
            },
            PropertyKind::Var
            | PropertyKind::Variant
            | PropertyKind::Alias
            | PropertyKind::Point
            | PropertyKind::Rect
            | PropertyKind::Size
            | PropertyKind::Date
            | PropertyKind::Font => self,
        }
    }

    /// Default value for a property of `kind` before any binding is evaluated.
    pub fn default_for_kind(kind: PropertyKind) -> Self {
        match kind {
            PropertyKind::Int | PropertyKind::Real => Self::Number(0.0),
            PropertyKind::Bool => Self::Bool(false),
            PropertyKind::String | PropertyKind::Color | PropertyKind::Url => {
                Self::String(String::new())
            }
            PropertyKind::List => Self::Array(Vec::new()),
            PropertyKind::Var
            | PropertyKind::Variant
            | PropertyKind::Alias
            | PropertyKind::Point
            | PropertyKind::Rect
            | PropertyKind::Size
            | PropertyKind::Date
            | PropertyKind::Font => Self::Undefined,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Number(value) if value.is_finite() => Some(*value as i64),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<ObjectId> {
        match self {
            Self::Object(id) => Some(*id),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[QmlValue]> {
        match self {
            Self::Array(values) => Some(values),
            _ => None,
        }
    }

    /// Add two values using JavaScript `+` semantics.
    pub fn add(&self, other: &Self) -> Self {
        if matches!(self, Self::String(_)) || matches!(other, Self::String(_)) {
            Self::String(format!("{}{}", self.to_js_string(), other.to_js_string()))
        } else {
            Self::Number(self.to_number_js() + other.to_number_js())
        }
    }
}

fn js_round_to_int(value: f64) -> f64 {
    if value.is_nan() || value == 0.0 || value.is_infinite() {
        0.0
    } else {
        value.trunc()
    }
}

fn format_number(value: f64) -> String {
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
    if value.fract() == 0.0 && value.abs() < 1e21 {
        format!("{value:.0}")
    } else {
        let text = format!("{value}");
        text
    }
}

impl fmt::Display for QmlValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::String(value) => f.write_str(value),
            other => f.write_str(&other.to_js_string()),
        }
    }
}

impl From<bool> for QmlValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<f64> for QmlValue {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<f32> for QmlValue {
    fn from(value: f32) -> Self {
        Self::Number(value as f64)
    }
}

impl From<i32> for QmlValue {
    fn from(value: i32) -> Self {
        Self::Number(value as f64)
    }
}

impl From<i64> for QmlValue {
    fn from(value: i64) -> Self {
        Self::Number(value as f64)
    }
}

impl From<u32> for QmlValue {
    fn from(value: u32) -> Self {
        Self::Number(value as f64)
    }
}

impl From<usize> for QmlValue {
    fn from(value: usize) -> Self {
        Self::Number(value as f64)
    }
}

impl From<&str> for QmlValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_string())
    }
}

impl From<String> for QmlValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<Vec<QmlValue>> for QmlValue {
    fn from(values: Vec<QmlValue>) -> Self {
        Self::Array(values)
    }
}

impl From<ObjectId> for QmlValue {
    fn from(id: ObjectId) -> Self {
        Self::Object(id)
    }
}

impl<T: Into<QmlValue>> From<Option<T>> for QmlValue {
    fn from(value: Option<T>) -> Self {
        match value {
            Some(value) => value.into(),
            None => Self::Null,
        }
    }
}

impl From<BTreeMap<String, QmlValue>> for QmlValue {
    fn from(value: BTreeMap<String, QmlValue>) -> Self {
        Self::Map(value)
    }
}
