// SPDX-License-Identifier: AGPL-3.0-only
//! Color parsing and gradient definitions.
//!
//! Colors are stored as non-linear (sRGB-encoded) `f32` channels in `0.0..=1.0`,
//! matching the values Qt writes into its framebuffer. Parsing follows the
//! Qt `QColor::fromString` conventions for hex strings:
//!
//! * `#rgb` — each nibble is expanded (`#f80` → `#ff8800`), alpha is opaque.
//! * `#rrggbb` — standard RGB.
//! * `#aarrggbb` — **alpha first** (Qt convention; `#80ff0000` is 50 % red).
//!   This is deliberate: CSS' `#rrggbbaa` ordering is *not* accepted by
//!   [`Color::parse`]. Use [`Color::parse_css_hex`] when CSS ordering is
//!   needed; it also accepts `#rgb`, `#rgba`, `#rrggbb` and `#rrggbbaa`.
//!
//! Named colors cover the basic Qt/SVG names plus `transparent`.

use std::fmt;
use std::str::FromStr;

/// A non-premultiplied RGBA color with channels in `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Default for Color {
    fn default() -> Self {
        Self::TRANSPARENT
    }
}

impl Color {
    pub const TRANSPARENT: Color = Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };
    pub const BLACK: Color = Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };
    pub const WHITE: Color = Color {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };

    /// Builds a color from float channels; values are clamped to `0.0..=1.0`.
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self {
            r: clamp01(r),
            g: clamp01(g),
            b: clamp01(b),
            a: clamp01(a),
        }
    }

    /// Builds an opaque color from 8-bit sRGB channels.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r, g, b, 255)
    }

    /// Alias for [`Color::rgba`].
    pub const fn from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self::rgba(r, g, b, a)
    }

    /// Builds a color from 8-bit sRGB channels.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: a as f32 / 255.0,
        }
    }

    /// Parses a color string using the Qt-like hex convention documented on
    /// this module, functional `rgb()`/`rgba()`/`hsl()`/`hsla()` forms and
    /// basic named colors. Names and function names are matched
    /// case-insensitively and surrounding whitespace is ignored.
    pub fn parse(input: &str) -> Result<Color, ColorParseError> {
        let s = input.trim();
        if s.is_empty() {
            return Err(ColorParseError::new(input, "empty color string"));
        }
        if let Some(hex) = s.strip_prefix('#') {
            return parse_hex(hex, HexOrdering::QtAarrggbb, input);
        }
        if let Some(open) = s.find('(') {
            if s.ends_with(')') {
                return parse_functional(s, open, input);
            }
            return Err(ColorParseError::new(input, "unterminated color function"));
        }
        if let Some(c) = named_color(s) {
            return Ok(c);
        }
        Err(ColorParseError::new(input, "unknown color name"))
    }

    /// Parses a CSS-style hex color: `#rgb`, `#rgba`, `#rrggbb` or
    /// `#rrggbbaa` (alpha last).
    pub fn parse_css_hex(input: &str) -> Result<Color, ColorParseError> {
        let s = input.trim();
        let Some(hex) = s.strip_prefix('#') else {
            return Err(ColorParseError::new(input, "expected '#' prefix"));
        };
        parse_hex(hex, HexOrdering::CssRrggbbaa, input)
    }

    /// Multiplies alpha by `factor` (used for inherited opacity).
    pub fn with_alpha(self, alpha: f32) -> Color {
        Color {
            a: clamp01(self.a * clamp01(alpha)),
            ..self
        }
    }

    /// Multiplies all channels by `opacity` (including alpha).
    pub fn scale_alpha(self, opacity: f32) -> Color {
        Color {
            a: clamp01(self.a * clamp01(opacity)),
            ..self
        }
    }

    /// Linearly interpolates between two colors (non-premultiplied).
    pub fn lerp(self, other: Color, t: f32) -> Color {
        let t = clamp01(t);
        Color {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }

    /// Returns channels as `[r, g, b, a]`.
    pub const fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    /// Returns 8-bit channels rounded and clamped.
    pub fn to_rgba8(self) -> [u8; 4] {
        [
            (clamp01(self.r) * 255.0).round() as u8,
            (clamp01(self.g) * 255.0).round() as u8,
            (clamp01(self.b) * 255.0).round() as u8,
            (clamp01(self.a) * 255.0).round() as u8,
        ]
    }
}

const fn clamp01(v: f32) -> f32 {
    if v < 0.0 {
        0.0
    } else if v > 1.0 {
        1.0
    } else {
        v
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HexOrdering {
    /// Qt: `#aarrggbb`.
    QtAarrggbb,
    /// CSS: `#rrggbbaa`.
    CssRrggbbaa,
}

fn parse_hex(hex: &str, ordering: HexOrdering, original: &str) -> Result<Color, ColorParseError> {
    let bytes = hex.as_bytes();
    if !bytes.iter().all(|b| b.is_ascii_hexdigit()) {
        return Err(ColorParseError::new(original, "invalid hex digit"));
    }
    let nib = |b: u8| -> u8 {
        match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => 0,
        }
    };
    let byte = |hi: u8, lo: u8| -> u8 { (nib(hi) << 4) | nib(lo) };
    match bytes.len() {
        3 => {
            let r = nib(bytes[0]) * 17;
            let g = nib(bytes[1]) * 17;
            let b = nib(bytes[2]) * 17;
            Ok(Color::rgb(r, g, b))
        }
        4 => {
            let c0 = nib(bytes[0]) * 17;
            let c1 = nib(bytes[1]) * 17;
            let c2 = nib(bytes[2]) * 17;
            let c3 = nib(bytes[3]) * 17;
            match ordering {
                HexOrdering::QtAarrggbb => Ok(Color::rgba(c1, c2, c3, c0)),
                HexOrdering::CssRrggbbaa => Ok(Color::rgba(c0, c1, c2, c3)),
            }
        }
        6 => {
            let r = byte(bytes[0], bytes[1]);
            let g = byte(bytes[2], bytes[3]);
            let b = byte(bytes[4], bytes[5]);
            Ok(Color::rgb(r, g, b))
        }
        8 => {
            let a = byte(bytes[0], bytes[1]);
            let b0 = byte(bytes[2], bytes[3]);
            let b1 = byte(bytes[4], bytes[5]);
            let b2 = byte(bytes[6], bytes[7]);
            match ordering {
                HexOrdering::QtAarrggbb => Ok(Color::rgba(b0, b1, b2, a)),
                HexOrdering::CssRrggbbaa => Ok(Color::rgba(a, b0, b1, b2)),
            }
        }
        _ => Err(ColorParseError::new(
            original,
            "expected 3, 4, 6 or 8 hex digits",
        )),
    }
}

fn parse_functional(s: &str, open: usize, original: &str) -> Result<Color, ColorParseError> {
    let name = s[..open].trim().to_ascii_lowercase();
    let inner = &s[open + 1..s.len().saturating_sub(1)];
    let tokens: Vec<&str> = inner
        .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
        .filter(|token| !token.is_empty())
        .collect();
    match name.as_str() {
        "rgb" | "rgba" => {
            if tokens.len() != 3 && tokens.len() != 4 {
                return Err(ColorParseError::new(
                    original,
                    "rgb() expects 3 or 4 components",
                ));
            }
            let r = parse_rgb_channel(tokens[0], original)?;
            let g = parse_rgb_channel(tokens[1], original)?;
            let b = parse_rgb_channel(tokens[2], original)?;
            let a = if tokens.len() == 4 {
                parse_alpha_channel(tokens[3], original)?
            } else {
                1.0
            };
            Ok(Color::new(r, g, b, a))
        }
        "hsl" | "hsla" => {
            if tokens.len() != 3 && tokens.len() != 4 {
                return Err(ColorParseError::new(
                    original,
                    "hsl() expects 3 or 4 components",
                ));
            }
            let h = parse_hue(tokens[0], original)?;
            let sat = parse_unit_interval(tokens[1], original)?;
            let light = parse_unit_interval(tokens[2], original)?;
            let a = if tokens.len() == 4 {
                parse_alpha_channel(tokens[3], original)?
            } else {
                1.0
            };
            let (r, g, b) = hsl_to_rgb(h, sat, light);
            Ok(Color::new(r, g, b, a))
        }
        _ => Err(ColorParseError::new(original, "unknown color function")),
    }
}

fn parse_rgb_channel(token: &str, original: &str) -> Result<f32, ColorParseError> {
    let token = token.trim();
    let value = if let Some(percent) = token.strip_suffix('%') {
        percent
            .trim()
            .parse::<f32>()
            .map_err(|_| ColorParseError::new(original, "invalid rgb component"))?
            / 100.0
    } else {
        token
            .parse::<f32>()
            .map_err(|_| ColorParseError::new(original, "invalid rgb component"))?
            / 255.0
    };
    Ok(clamp01(value))
}

fn parse_alpha_channel(token: &str, original: &str) -> Result<f32, ColorParseError> {
    let token = token.trim();
    let value = if let Some(percent) = token.strip_suffix('%') {
        percent
            .trim()
            .parse::<f32>()
            .map_err(|_| ColorParseError::new(original, "invalid alpha component"))?
            / 100.0
    } else {
        let value = token
            .parse::<f32>()
            .map_err(|_| ColorParseError::new(original, "invalid alpha component"))?;
        if value > 1.0 {
            value / 255.0
        } else {
            value
        }
    };
    Ok(clamp01(value))
}

fn parse_unit_interval(token: &str, original: &str) -> Result<f32, ColorParseError> {
    let token = token.trim();
    let value = if let Some(percent) = token.strip_suffix('%') {
        percent
            .trim()
            .parse::<f32>()
            .map_err(|_| ColorParseError::new(original, "invalid hsl component"))?
            / 100.0
    } else {
        let value = token
            .parse::<f32>()
            .map_err(|_| ColorParseError::new(original, "invalid hsl component"))?;
        if value > 1.0 {
            value / 100.0
        } else {
            value
        }
    };
    Ok(clamp01(value))
}

fn parse_hue(token: &str, original: &str) -> Result<f32, ColorParseError> {
    let lower = token.trim().to_ascii_lowercase();
    let (number, scale) = if let Some(value) = lower.strip_suffix("deg") {
        (value, 1.0f32)
    } else if let Some(value) = lower.strip_suffix("grad") {
        (value, 0.9f32)
    } else if let Some(value) = lower.strip_suffix("rad") {
        (value, 180.0 / std::f32::consts::PI)
    } else if let Some(value) = lower.strip_suffix("turn") {
        (value, 360.0f32)
    } else {
        (lower.as_str(), 1.0f32)
    };
    let degrees = number
        .trim()
        .parse::<f32>()
        .map_err(|_| ColorParseError::new(original, "invalid hue component"))?
        * scale;
    Ok(((degrees % 360.0) + 360.0) % 360.0)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let h = (((h % 360.0) + 360.0) % 360.0) / 360.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h * 6.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h * 6.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (r + m, g + m, b + m)
}

fn named_color(name: &str) -> Option<Color> {
    let lower = name.to_ascii_lowercase();
    Some(match lower.as_str() {
        "transparent" => Color::TRANSPARENT,
        "black" => Color::rgb(0, 0, 0),
        "white" => Color::rgb(255, 255, 255),
        "red" => Color::rgb(255, 0, 0),
        "green" => Color::rgb(0, 128, 0),
        "lime" => Color::rgb(0, 255, 0),
        "blue" => Color::rgb(0, 0, 255),
        "yellow" => Color::rgb(255, 255, 0),
        "cyan" | "aqua" => Color::rgb(0, 255, 255),
        "magenta" | "fuchsia" => Color::rgb(255, 0, 255),
        "gray" | "grey" => Color::rgb(128, 128, 128),
        "silver" => Color::rgb(192, 192, 192),
        "maroon" => Color::rgb(128, 0, 0),
        "olive" => Color::rgb(128, 128, 0),
        "purple" => Color::rgb(128, 0, 128),
        "teal" => Color::rgb(0, 128, 128),
        "navy" => Color::rgb(0, 0, 128),
        "orange" => Color::rgb(255, 165, 0),
        "pink" => Color::rgb(255, 192, 203),
        "brown" => Color::rgb(165, 42, 42),
        "gold" => Color::rgb(255, 215, 0),
        "salmon" => Color::rgb(250, 128, 114),
        "tomato" => Color::rgb(255, 99, 71),
        "skyblue" => Color::rgb(135, 206, 235),
        "steelblue" => Color::rgb(70, 130, 180),
        "darkgray" | "darkgrey" => Color::rgb(169, 169, 169),
        "lightgray" | "lightgrey" => Color::rgb(211, 211, 211),
        "darkred" => Color::rgb(139, 0, 0),
        "darkgreen" => Color::rgb(0, 100, 0),
        "darkblue" => Color::rgb(0, 0, 139),
        _ => return None,
    })
}

/// Error returned by [`Color::parse`] and friends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorParseError {
    input: String,
    message: &'static str,
}

impl ColorParseError {
    fn new(input: &str, message: &'static str) -> Self {
        Self {
            input: input.to_string(),
            message,
        }
    }
}

impl fmt::Display for ColorParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid color {:?}: {}", self.input, self.message)
    }
}

impl std::error::Error for ColorParseError {}

impl FromStr for Color {
    type Err = ColorParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Color::parse(s)
    }
}

/// A single stop in a gradient.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    /// Position in `0.0..=1.0`.
    pub offset: f32,
    pub color: Color,
}

impl GradientStop {
    pub fn new(offset: f32, color: Color) -> Self {
        Self {
            offset: clamp01(offset),
            color,
        }
    }
}

/// Gradient paint for a rectangle. Coordinates are expressed in the node's
/// local pixel space (`0..size`).
#[derive(Clone, Debug, PartialEq)]
pub enum Gradient {
    Linear {
        start: [f32; 2],
        end: [f32; 2],
        stops: Vec<GradientStop>,
    },
    Radial {
        center: [f32; 2],
        radius: f32,
        stops: Vec<GradientStop>,
    },
}

impl Gradient {
    /// Samples the gradient at parameter `t` (`0.0..=1.0`).
    ///
    /// Stops are sorted by offset before sampling; out-of-range values clamp
    /// to the first/last stop. When there are no stops, the result is
    /// transparent.
    pub fn sample(&self, t: f32) -> Color {
        let stops = match self {
            Gradient::Linear { stops, .. } | Gradient::Radial { stops, .. } => stops,
        };
        sample_stops(stops, t)
    }

    /// Number of stops.
    pub fn stop_count(&self) -> usize {
        match self {
            Gradient::Linear { stops, .. } | Gradient::Radial { stops, .. } => stops.len(),
        }
    }

    /// Resamples the gradient into exactly `n` evenly spaced stops. Used by
    /// the GPU path, which uploads a fixed number of stops per rectangle.
    pub fn resample(&self, n: usize) -> Vec<GradientStop> {
        let n = n.max(2);
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let offset = i as f32 / (n - 1) as f32;
            out.push(GradientStop {
                offset,
                color: self.sample(offset),
            });
        }
        out
    }
}

/// Evaluates a sorted stop list at `t`.
pub fn sample_stops(stops: &[GradientStop], t: f32) -> Color {
    if stops.is_empty() {
        return Color::TRANSPARENT;
    }
    let mut sorted: Vec<GradientStop> = stops.to_vec();
    sorted.sort_by(|a, b| a.offset.partial_cmp(&b.offset).unwrap_or(std::cmp::Ordering::Equal));
    let t = t.clamp(0.0, 1.0);
    if t <= sorted[0].offset {
        return sorted[0].color;
    }
    let last = sorted[sorted.len() - 1];
    if t >= last.offset {
        return last.color;
    }
    for pair in sorted.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if t >= a.offset && t <= b.offset {
            let span = b.offset - a.offset;
            let local = if span <= f32::EPSILON {
                0.0
            } else {
                (t - a.offset) / span
            };
            return a.color.lerp(b.color, local);
        }
    }
    last.color
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: Color, b: Color) {
        assert!((a.r - b.r).abs() < 1e-4, "r: {a:?} != {b:?}");
        assert!((a.g - b.g).abs() < 1e-4, "g: {a:?} != {b:?}");
        assert!((a.b - b.b).abs() < 1e-4, "b: {a:?} != {b:?}");
        assert!((a.a - b.a).abs() < 1e-4, "a: {a:?} != {b:?}");
    }

    #[test]
    fn parse_short_and_long_hex() {
        approx(Color::parse("#f80").unwrap(), Color::rgb(255, 136, 0));
        approx(Color::parse("#ff8800").unwrap(), Color::rgb(255, 136, 0));
        approx(Color::parse("#0000").unwrap(), Color::TRANSPARENT);
        assert!(Color::parse("#12345").is_err());
        assert!(Color::parse("#gg0000").is_err());
    }

    #[test]
    fn eight_digit_hex_is_qt_aarrggbb() {
        // 50 % alpha red, alpha first (Qt convention).
        approx(Color::parse("#80ff0000").unwrap(), Color::rgba(255, 0, 0, 128));
        // CSS order requires the explicit helper.
        approx(Color::parse_css_hex("#ff000080").unwrap(), Color::rgba(255, 0, 0, 128));
        assert_ne!(
            Color::parse("#ff000080").unwrap(),
            Color::parse_css_hex("#ff000080").unwrap()
        );
    }

    #[test]
    fn parse_named_colors_case_insensitive() {
        approx(Color::parse(" Transparent ").unwrap(), Color::TRANSPARENT);
        approx(Color::parse("WHITE").unwrap(), Color::WHITE);
        approx(Color::parse("red").unwrap(), Color::rgb(255, 0, 0));
        assert!(Color::parse("not-a-color").is_err());
        assert!(Color::parse("").is_err());
    }

    #[test]
    fn roundtrip_rgba8() {
        let c = Color::rgba(12, 34, 56, 78);
        assert_eq!(c.to_rgba8(), [12, 34, 56, 78]);
        let parsed: Color = "#4e0c2238".parse().unwrap();
        assert_eq!(parsed.to_rgba8(), [12, 34, 56, 78]);
    }

    #[test]
    fn gradient_sampling_linear_and_radial() {
        let linear = Gradient::Linear {
            start: [0.0, 0.0],
            end: [10.0, 0.0],
            stops: vec![
                GradientStop::new(0.0, Color::BLACK),
                GradientStop::new(1.0, Color::WHITE),
            ],
        };
        approx(linear.sample(0.0), Color::BLACK);
        assert!((linear.sample(0.5).r - 0.5).abs() < 1e-3);
        assert!((linear.sample(0.5).a - 1.0).abs() < 1e-3);
        approx(linear.sample(2.0), Color::WHITE);

        let radial = Gradient::Radial {
            center: [5.0, 5.0],
            radius: 5.0,
            stops: vec![
                GradientStop::new(0.0, Color::WHITE),
                GradientStop::new(1.0, Color::BLACK),
            ],
        };
        assert!((radial.sample(0.25).r - 0.75).abs() < 1e-3);
        assert_eq!(radial.stop_count(), 2);
        let resampled = radial.resample(4);
        assert_eq!(resampled.len(), 4);
        assert!((resampled[2].color.r - 0.333).abs() < 1e-2);
    }

    #[test]
    fn alpha_scaling_and_clamping() {
        let c = Color::new(2.0, -1.0, 0.5, 1.0);
        assert_eq!((c.r, c.g, c.b, c.a), (1.0, 0.0, 0.5, 1.0));
        assert!((Color::WHITE.with_alpha(0.5).a - 0.5).abs() < 1e-6);
    }
}
