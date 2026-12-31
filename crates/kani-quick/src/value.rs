// SPDX-License-Identifier: AGPL-3.0-only
//! Dynamic QML property values shared by the item tree, animations and the QML
//! bridge: numbers, strings, booleans, colors, arrays, objects and item
//! references.

use crate::item::ItemId;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

/// An sRGB color with straight (non-premultiplied) alpha in `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const TRANSPARENT: Color = Color::rgba(0.0, 0.0, 0.0, 0.0);
    pub const BLACK: Color = Color::rgba(0.0, 0.0, 0.0, 1.0);
    pub const WHITE: Color = Color::rgba(1.0, 1.0, 1.0, 1.0);

    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self::rgba(r, g, b, 1.0)
    }

    /// Construct from 8-bit channels (alpha defaults to 255 via [`Color::from_rgba8`]).
    pub const fn from_rgb8(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0)
    }

    pub const fn from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self::rgba(
            r as f32 / 255.0,
            g as f32 / 255.0,
            b as f32 / 255.0,
            a as f32 / 255.0,
        )
    }

    pub fn with_alpha(self, alpha: f32) -> Self {
        Self { a: alpha.clamp(0.0, 1.0), ..self }
    }

    pub fn clamped(self) -> Self {
        Self {
            r: self.r.clamp(0.0, 1.0),
            g: self.g.clamp(0.0, 1.0),
            b: self.b.clamp(0.0, 1.0),
            a: self.a.clamp(0.0, 1.0),
        }
    }

    pub fn to_rgba8(self) -> [u8; 4] {
        let c = self.clamped();
        [
            (c.r * 255.0).round() as u8,
            (c.g * 255.0).round() as u8,
            (c.b * 255.0).round() as u8,
            (c.a * 255.0).round() as u8,
        ]
    }

    /// Linear interpolation in sRGB space.
    pub fn interpolate(from: Color, to: Color, t: f32) -> Color {
        let t = t.clamp(0.0, 1.0);
        Color::rgba(
            from.r + (to.r - from.r) * t,
            from.g + (to.g - from.g) * t,
            from.b + (to.b - from.b) * t,
            from.a + (to.a - from.a) * t,
        )
    }

    pub fn is_transparent(self) -> bool {
        self.a <= 0.0
    }

    /// Format as `#rrggbb` or `#aarrggbb` (Qt style) when alpha is not opaque.
    pub fn to_hex(self) -> String {
        let [r, g, b, a] = self.to_rgba8();
        if a == 255 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("#{a:02x}{r:02x}{g:02x}{b:02x}")
        }
    }

    /// Parse `#rgb`, `#rrggbb`, `#aarrggbb` (Qt/QML style) or a small set of
    /// common named colors. Case-insensitive.
    pub fn parse(input: &str) -> Result<Color, ColorParseError> {
        let text = input.trim();
        if let Some(hex) = text.strip_prefix('#') {
            return parse_hex(hex);
        }
        let lower = text.to_ascii_lowercase();
        let named = match lower.as_str() {
            "transparent" => Some(Color::TRANSPARENT),
            "black" => Some(Color::from_rgb8(0, 0, 0)),
            "white" => Some(Color::from_rgb8(255, 255, 255)),
            "red" => Some(Color::from_rgb8(255, 0, 0)),
            "green" => Some(Color::from_rgb8(0, 128, 0)),
            "lime" => Some(Color::from_rgb8(0, 255, 0)),
            "blue" => Some(Color::from_rgb8(0, 0, 255)),
            "yellow" => Some(Color::from_rgb8(255, 255, 0)),
            "cyan" | "aqua" => Some(Color::from_rgb8(0, 255, 255)),
            "magenta" | "fuchsia" => Some(Color::from_rgb8(255, 0, 255)),
            "gray" | "grey" => Some(Color::from_rgb8(128, 128, 128)),
            "silver" => Some(Color::from_rgb8(192, 192, 192)),
            "orange" => Some(Color::from_rgb8(255, 165, 0)),
            "purple" => Some(Color::from_rgb8(128, 0, 128)),
            "pink" => Some(Color::from_rgb8(255, 192, 203)),
            "navy" => Some(Color::from_rgb8(0, 0, 128)),
            "teal" => Some(Color::from_rgb8(0, 128, 128)),
            "olive" => Some(Color::from_rgb8(128, 128, 0)),
            "maroon" => Some(Color::from_rgb8(128, 0, 0)),
            _ => None,
        };
        named.ok_or_else(|| ColorParseError::new(text))
    }
}

fn parse_hex(hex: &str) -> Result<Color, ColorParseError> {
    let invalid = || ColorParseError::new(hex);
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    let nibble = |c: char| c.to_digit(16).unwrap() as u8;
    match hex.len() {
        3 => {
            let r = nibble(hex.as_bytes()[0] as char) * 17;
            let g = nibble(hex.as_bytes()[1] as char) * 17;
            let b = nibble(hex.as_bytes()[2] as char) * 17;
            Ok(Color::from_rgb8(r, g, b))
        }
        4 => {
            // #argb shorthand (Qt)
            let a = nibble(hex.as_bytes()[0] as char) * 17;
            let r = nibble(hex.as_bytes()[1] as char) * 17;
            let g = nibble(hex.as_bytes()[2] as char) * 17;
            let b = nibble(hex.as_bytes()[3] as char) * 17;
            Ok(Color::from_rgba8(r, g, b, a))
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).map_err(|_| invalid())?;
            let g = u8::from_str_radix(&hex[2..4], 16).map_err(|_| invalid())?;
            let b = u8::from_str_radix(&hex[4..6], 16).map_err(|_| invalid())?;
            Ok(Color::from_rgb8(r, g, b))
        }
        8 => {
            // QML/Qt order: #aarrggbb
            let a = u8::from_str_radix(&hex[0..2], 16).map_err(|_| invalid())?;
            let r = u8::from_str_radix(&hex[2..4], 16).map_err(|_| invalid())?;
            let g = u8::from_str_radix(&hex[4..6], 16).map_err(|_| invalid())?;
            let b = u8::from_str_radix(&hex[6..8], 16).map_err(|_| invalid())?;
            Ok(Color::from_rgba8(r, g, b, a))
        }
        _ => Err(invalid()),
    }
}

/// Error returned when a color string cannot be parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorParseError {
    input: String,
}

impl ColorParseError {
    fn new(input: &str) -> Self {
        Self {
            input: input.to_string(),
        }
    }
}

impl fmt::Display for ColorParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid color: {:?}", self.input)
    }
}

impl std::error::Error for ColorParseError {}

impl FromStr for Color {
    type Err = ColorParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Color::parse(s)
    }
}

/// A dynamically typed value as stored in QML properties.
#[derive(Clone, Debug, PartialEq)]
pub enum QuickValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Color(Color),
    Array(Vec<QuickValue>),
    Object(BTreeMap<String, QuickValue>),
    /// Reference to another item, used for the default `data` property and
    /// object-valued properties.
    Item(ItemId),
}

impl QuickValue {
    pub fn point(x: f64, y: f64) -> Self {
        QuickValue::Array(vec![QuickValue::Number(x), QuickValue::Number(y)])
    }

    pub fn is_null(&self) -> bool {
        matches!(self, QuickValue::Null)
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            QuickValue::Bool(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            QuickValue::Number(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_f32(&self) -> Option<f32> {
        self.as_f64().map(|v| v as f32)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            QuickValue::String(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_color(&self) -> Option<Color> {
        match self {
            QuickValue::Color(c) => Some(*c),
            QuickValue::String(s) => Color::parse(s).ok(),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[QuickValue]> {
        match self {
            QuickValue::Array(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&BTreeMap<String, QuickValue>> {
        match self {
            QuickValue::Object(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_item(&self) -> Option<ItemId> {
        match self {
            QuickValue::Item(id) => Some(*id),
            _ => None,
        }
    }

    /// Interpolate `from -> to` at `t` in `0.0..=1.0`.
    ///
    /// Numbers, colors, arrays and objects interpolate component-wise. Any
    /// other (or mismatched) value switches to `to` at `t >= 1.0`.
    pub fn interpolate(from: &QuickValue, to: &QuickValue, t: f64) -> QuickValue {
        let t = t.clamp(0.0, 1.0);
        match (from, to) {
            (QuickValue::Number(a), QuickValue::Number(b)) => {
                QuickValue::Number(a + (b - a) * t)
            }
            (QuickValue::Color(a), QuickValue::Color(b)) => {
                QuickValue::Color(Color::interpolate(*a, *b, t as f32))
            }
            (QuickValue::Array(a), QuickValue::Array(b)) if a.len() == b.len() => {
                QuickValue::Array(
                    a.iter()
                        .zip(b.iter())
                        .map(|(x, y)| QuickValue::interpolate(x, y, t))
                        .collect(),
                )
            }
            (QuickValue::Object(a), QuickValue::Object(b)) if a.len() == b.len() => {
                let mut out = BTreeMap::new();
                let same_keys = a.keys().all(|k| b.contains_key(k));
                if same_keys {
                    for (k, va) in a {
                        out.insert(k.clone(), QuickValue::interpolate(va, &b[k], t));
                    }
                    QuickValue::Object(out)
                } else if t >= 1.0 {
                    to.clone()
                } else {
                    from.clone()
                }
            }
            _ => {
                if t >= 1.0 {
                    to.clone()
                } else {
                    from.clone()
                }
            }
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            QuickValue::Null => "null",
            QuickValue::Bool(_) => "bool",
            QuickValue::Number(_) => "number",
            QuickValue::String(_) => "string",
            QuickValue::Color(_) => "color",
            QuickValue::Array(_) => "array",
            QuickValue::Object(_) => "object",
            QuickValue::Item(_) => "item",
        }
    }
}

impl From<bool> for QuickValue {
    fn from(v: bool) -> Self {
        QuickValue::Bool(v)
    }
}

impl From<f64> for QuickValue {
    fn from(v: f64) -> Self {
        QuickValue::Number(v)
    }
}

impl From<i32> for QuickValue {
    fn from(v: i32) -> Self {
        QuickValue::Number(v as f64)
    }
}

impl From<f32> for QuickValue {
    fn from(v: f32) -> Self {
        QuickValue::Number(v as f64)
    }
}

impl From<&str> for QuickValue {
    fn from(v: &str) -> Self {
        QuickValue::String(v.to_string())
    }
}

impl From<String> for QuickValue {
    fn from(v: String) -> Self {
        QuickValue::String(v)
    }
}

impl From<Color> for QuickValue {
    fn from(v: Color) -> Self {
        QuickValue::Color(v)
    }
}

impl From<ItemId> for QuickValue {
    fn from(v: ItemId) -> Self {
        QuickValue::Item(v)
    }
}

impl<T: Into<QuickValue>> From<Vec<T>> for QuickValue {
    fn from(v: Vec<T>) -> Self {
        QuickValue::Array(v.into_iter().map(Into::into).collect())
    }
}
