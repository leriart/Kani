// SPDX-License-Identifier: AGPL-3.0-only
//! Canvas 2D style, text, gradient and paint value types.

use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use crate::color::Color;
use crate::image::CanvasImage;

/// Identifier handed to the embedder for a recorded gradient resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GradientId(pub u32);

/// Identifier handed to the embedder for a recorded pattern resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PatternId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

impl FromStr for LineCap {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "butt" => Ok(LineCap::Butt),
            "round" => Ok(LineCap::Round),
            "square" => Ok(LineCap::Square),
            other => Err(format!("invalid lineCap {other:?}")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

impl FromStr for LineJoin {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "miter" => Ok(LineJoin::Miter),
            "round" => Ok(LineJoin::Round),
            "bevel" => Ok(LineJoin::Bevel),
            other => Err(format!("invalid lineJoin {other:?}")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

impl FromStr for FillRule {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "nonzero" => Ok(FillRule::NonZero),
            "evenodd" => Ok(FillRule::EvenOdd),
            other => Err(format!("invalid fill rule {other:?}")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Start,
    End,
    Left,
    Right,
    Center,
}

impl FromStr for TextAlign {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "start" => Ok(TextAlign::Start),
            "end" => Ok(TextAlign::End),
            "left" => Ok(TextAlign::Left),
            "right" => Ok(TextAlign::Right),
            "center" => Ok(TextAlign::Center),
            other => Err(format!("invalid textAlign {other:?}")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextBaseline {
    #[default]
    Alphabetic,
    Top,
    Hanging,
    Middle,
    Ideographic,
    Bottom,
}

impl FromStr for TextBaseline {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "alphabetic" => Ok(TextBaseline::Alphabetic),
            "top" => Ok(TextBaseline::Top),
            "hanging" => Ok(TextBaseline::Hanging),
            "middle" => Ok(TextBaseline::Middle),
            "ideographic" => Ok(TextBaseline::Ideographic),
            "bottom" => Ok(TextBaseline::Bottom),
            other => Err(format!("invalid textBaseline {other:?}")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextDirection {
    #[default]
    Inherit,
    Ltr,
    Rtl,
}

impl FromStr for TextDirection {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "inherit" => Ok(TextDirection::Inherit),
            "ltr" => Ok(TextDirection::Ltr),
            "rtl" => Ok(TextDirection::Rtl),
            other => Err(format!("invalid direction {other:?}")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Repetition {
    #[default]
    Repeat,
    RepeatX,
    RepeatY,
    NoRepeat,
}

impl FromStr for Repetition {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "repeat" => Ok(Repetition::Repeat),
            "repeat-x" => Ok(Repetition::RepeatX),
            "repeat-y" => Ok(Repetition::RepeatY),
            "no-repeat" => Ok(Repetition::NoRepeat),
            other => Err(format!("invalid pattern repetition {other:?}")),
        }
    }
}

/// Canvas `globalCompositeOperation` modes. The full tiny-skia blend set is
/// exposed; unknown names in [`crate::CanvasCall`] fall back to `SourceOver`
/// with a diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CompositeOperation {
    #[default]
    SourceOver,
    SourceIn,
    SourceOut,
    SourceAtop,
    DestinationOver,
    DestinationIn,
    DestinationOut,
    DestinationAtop,
    Lighter,
    Copy,
    Xor,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl FromStr for CompositeOperation {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "source-over" => Ok(Self::SourceOver),
            "source-in" => Ok(Self::SourceIn),
            "source-out" => Ok(Self::SourceOut),
            "source-atop" => Ok(Self::SourceAtop),
            "destination-over" => Ok(Self::DestinationOver),
            "destination-in" => Ok(Self::DestinationIn),
            "destination-out" => Ok(Self::DestinationOut),
            "destination-atop" => Ok(Self::DestinationAtop),
            "lighter" => Ok(Self::Lighter),
            "copy" => Ok(Self::Copy),
            "xor" => Ok(Self::Xor),
            "multiply" => Ok(Self::Multiply),
            "screen" => Ok(Self::Screen),
            "overlay" => Ok(Self::Overlay),
            "darken" => Ok(Self::Darken),
            "lighten" => Ok(Self::Lighten),
            "color-dodge" => Ok(Self::ColorDodge),
            "color-burn" => Ok(Self::ColorBurn),
            "hard-light" => Ok(Self::HardLight),
            "soft-light" => Ok(Self::SoftLight),
            "difference" => Ok(Self::Difference),
            "exclusion" => Ok(Self::Exclusion),
            "hue" => Ok(Self::Hue),
            "saturation" => Ok(Self::Saturation),
            "color" => Ok(Self::Color),
            "luminosity" => Ok(Self::Luminosity),
            other => Err(format!("unsupported globalCompositeOperation {other:?}")),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CanvasGradientStop {
    pub offset: f32,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GradientKind {
    Linear {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
    },
    Radial {
        x0: f32,
        y0: f32,
        r0: f32,
        x1: f32,
        y1: f32,
        r1: f32,
    },
}

/// A `CanvasGradient` resource. Stops are kept in insertion order and sorted
/// (stably) by offset when rasterized, matching Canvas 2D.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasGradient {
    pub kind: GradientKind,
    pub stops: Vec<CanvasGradientStop>,
}

impl CanvasGradient {
    /// Sorted copy of the stops; out-of-range offsets are clamped to `0..=1`.
    pub fn sorted_stops(&self) -> Vec<CanvasGradientStop> {
        let mut stops: Vec<CanvasGradientStop> = self
            .stops
            .iter()
            .map(|s| CanvasGradientStop {
                offset: if s.offset.is_finite() {
                    s.offset.clamp(0.0, 1.0)
                } else {
                    0.0
                },
                color: s.color,
            })
            .collect();
        stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
        stops
    }
}

/// A repeating image pattern resource.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasPattern {
    pub image: Arc<CanvasImage>,
    pub repetition: Repetition,
}

/// A fully resolved paint snapshot stored in a recorded draw command.
#[derive(Clone, Debug, PartialEq)]
pub enum PaintSource {
    Solid(Color),
    LinearGradient(CanvasGradient),
    RadialGradient(CanvasGradient),
    Pattern(CanvasPattern),
}

impl PaintSource {
    pub fn solid(color: Color) -> Self {
        PaintSource::Solid(color)
    }
}

/// Resolved shadow parameters attached to each recorded draw command.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowStyle {
    pub blur: f32,
    pub color: Color,
    pub offset_x: f32,
    pub offset_y: f32,
}

impl Default for ShadowStyle {
    fn default() -> Self {
        Self {
            blur: 0.0,
            color: Color::TRANSPARENT,
            offset_x: 0.0,
            offset_y: 0.0,
        }
    }
}

impl ShadowStyle {
    pub fn is_visible(&self) -> bool {
        self.color.a > 0.0 && (self.blur > 0.0 || self.offset_x != 0.0 || self.offset_y != 0.0)
    }
}

/// Parsed CSS font shorthand state, used by `measureText`, `fillText` and
/// `strokeText`.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasFont {
    pub family: String,
    pub size: f32,
    pub weight: u16,
    pub italic: bool,
}

impl Default for CanvasFont {
    fn default() -> Self {
        Self {
            family: "sans-serif".to_string(),
            size: 10.0,
            weight: 400,
            italic: false,
        }
    }
}

impl CanvasFont {
    /// Parses a Canvas 2D font shorthand such as `italic bold 16px "DejaVu Sans"`.
    pub fn parse(input: &str) -> Result<Self, String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("empty font string".into());
        }
        let bytes = trimmed.as_bytes();
        let mut tokens: Vec<(usize, usize)> = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let start = i;
            let mut quote: Option<u8> = None;
            while i < bytes.len() {
                let b = bytes[i];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                    i += 1;
                } else if b == b'"' || b == b'\'' {
                    quote = Some(b);
                    i += 1;
                } else if b.is_ascii_whitespace() {
                    break;
                } else {
                    i += 1;
                }
            }
            tokens.push((start, i));
        }
        let mut size_index = None;
        for (idx, &(a, b)) in tokens.iter().enumerate() {
            let token = &trimmed[a..b];
            let size_part = token.split('/').next().unwrap_or(token);
            if parse_font_size(size_part).is_some() {
                size_index = Some(idx);
                break;
            }
        }
        let Some(size_idx) = size_index else {
            return Err(format!("font string has no size: {input:?}"));
        };
        let (sa, sb) = tokens[size_idx];
        let size_token = &trimmed[sa..sb];
        let size_part = size_token.split('/').next().unwrap_or(size_token);
        let (mut weight, mut italic) = (400u16, false);
        for &(a, b) in &tokens[..size_idx] {
            let token = trimmed[a..b].to_ascii_lowercase();
            match token.as_str() {
                "italic" | "oblique" => italic = true,
                "bold" => weight = 700,
                "bolder" => weight = 700,
                "lighter" => weight = 300,
                _ => {
                    if let Ok(w) = token.parse::<u16>() {
                        if (1..=1000).contains(&w) {
                            weight = w.clamp(100, 900);
                        }
                    }
                }
            }
        }
        let size = parse_font_size(size_part).unwrap_or(10.0);
        let family_start = if size_idx + 1 < tokens.len() {
            tokens[size_idx + 1].0
        } else {
            trimmed.len()
        };
        let family_raw = trimmed[family_start..].trim();
        let family = family_raw
            .split(',')
            .next()
            .unwrap_or("sans-serif")
            .trim()
            .trim_matches(|c| c == '"' || c == '\'')
            .to_string();
        let family = if family.is_empty() {
            "sans-serif".to_string()
        } else {
            family
        };
        Ok(Self {
            family,
            size,
            weight,
            italic,
        })
    }
}

fn parse_font_size(token: &str) -> Option<f32> {
    let t = token.trim();
    if t.is_empty() {
        return None;
    }
    let (num, mult) = if let Some(v) = t.strip_suffix("px") {
        (v, 1.0)
    } else if let Some(v) = t.strip_suffix("pt") {
        (v, 4.0 / 3.0)
    } else if let Some(v) = t.strip_suffix("em") {
        (v, 16.0)
    } else if let Some(v) = t.strip_suffix("rem") {
        (v, 16.0)
    } else if let Some(v) = t.strip_suffix('%') {
        (v, 0.16)
    } else {
        return None;
    };
    let value: f32 = num.trim().parse().ok()?;
    let value = value * mult;
    if value.is_finite() && value > 0.0 {
        Some(value)
    } else {
        None
    }
}

/// Metrics returned by `measureText`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasTextMetrics {
    pub width: f32,
    pub actual_bounding_box_left: f32,
    pub actual_bounding_box_right: f32,
    pub actual_bounding_box_ascent: f32,
    pub actual_bounding_box_descent: f32,
    pub font_bounding_box_ascent: f32,
    pub font_bounding_box_descent: f32,
}

impl CanvasTextMetrics {
    pub fn zero() -> Self {
        Self {
            width: 0.0,
            actual_bounding_box_left: 0.0,
            actual_bounding_box_right: 0.0,
            actual_bounding_box_ascent: 0.0,
            actual_bounding_box_descent: 0.0,
            font_bounding_box_ascent: 0.0,
            font_bounding_box_descent: 0.0,
        }
    }
}

/// Embedded embedder-facing style selector for `SetFillStyle`/`SetStrokeStyle`.
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasStyle {
    /// Pre-parsed color.
    Color(Color),
    /// CSS color string; invalid strings are ignored with a diagnostic.
    Css(String),
    Gradient(GradientId),
    Pattern(PatternId),
}

impl fmt::Display for CompositeOperation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::SourceOver => "source-over",
            Self::SourceIn => "source-in",
            Self::SourceOut => "source-out",
            Self::SourceAtop => "source-atop",
            Self::DestinationOver => "destination-over",
            Self::DestinationIn => "destination-in",
            Self::DestinationOut => "destination-out",
            Self::DestinationAtop => "destination-atop",
            Self::Lighter => "lighter",
            Self::Copy => "copy",
            Self::Xor => "xor",
            Self::Multiply => "multiply",
            Self::Screen => "screen",
            Self::Overlay => "overlay",
            Self::Darken => "darken",
            Self::Lighten => "lighten",
            Self::ColorDodge => "color-dodge",
            Self::ColorBurn => "color-burn",
            Self::HardLight => "hard-light",
            Self::SoftLight => "soft-light",
            Self::Difference => "difference",
            Self::Exclusion => "exclusion",
            Self::Hue => "hue",
            Self::Saturation => "saturation",
            Self::Color => "color",
            Self::Luminosity => "luminosity",
        };
        f.write_str(name)
    }
}
