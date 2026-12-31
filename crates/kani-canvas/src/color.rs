// SPDX-License-Identifier: AGPL-3.0-only
//! CSS color parsing and an sRGB [`Color`] value type.
//!
//! Canvas color strings follow the HTML Canvas 2D / CSS Color conventions:
//! `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa` (alpha last), `rgb()`, `rgba()`,
//! `hsl()`, `hsla()` and common named colors. Unlike Qt's `QColor` hex
//! ordering, 8-digit hex is interpreted as `#rrggbbaa`.

use std::fmt;

/// Non-premultiplied sRGB color with channels in `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Default for Color {
    fn default() -> Self {
        Color::TRANSPARENT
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

    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self {
            r: clamp01(r),
            g: clamp01(g),
            b: clamp01(b),
            a: clamp01(a),
        }
    }

    pub const fn rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: a as f32 / 255.0,
        }
    }

    pub const fn rgb8(r: u8, g: u8, b: u8) -> Self {
        Self::rgba8(r, g, b, 255)
    }

    pub fn from_rgba8(rgba: [u8; 4]) -> Self {
        Self::rgba8(rgba[0], rgba[1], rgba[2], rgba[3])
    }

    pub const fn to_rgba8(self) -> [u8; 4] {
        [
            (clamp01(self.r) * 255.0 + 0.5) as u8,
            (clamp01(self.g) * 255.0 + 0.5) as u8,
            (clamp01(self.b) * 255.0 + 0.5) as u8,
            (clamp01(self.a) * 255.0 + 0.5) as u8,
        ]
    }

    pub fn with_alpha(self, alpha: f32) -> Self {
        Self {
            a: clamp01(self.a * clamp01(alpha)),
            ..self
        }
    }

    pub fn is_transparent(self) -> bool {
        self.a <= 0.0
    }

    /// Parses a CSS color string. Surrounding whitespace and case are ignored.
    pub fn parse(input: &str) -> Result<Color, ColorParseError> {
        let s = input.trim();
        if s.is_empty() {
            return Err(ColorParseError(input.to_string()));
        }
        let lower = s.to_ascii_lowercase();
        if lower == "transparent" {
            return Ok(Color::TRANSPARENT);
        }
        if let Some(hex) = lower.strip_prefix('#') {
            return parse_hex(hex, input);
        }
        if let Some(open) = lower.find('(') {
            if !lower.ends_with(')') {
                return Err(ColorParseError(input.to_string()));
            }
            let name = lower[..open].trim();
            let body = &lower[open + 1..lower.len() - 1];
            let parts: Vec<&str> = body
                .split(|c| c == ',' || c == '/' || c == ' ' || c == '\t')
                .filter(|p| !p.trim().is_empty())
                .map(|p| p.trim())
                .collect();
            return match name {
                "rgb" | "rgba" => parse_rgb(&parts, input),
                "hsl" | "hsla" => parse_hsl(&parts, input),
                _ => Err(ColorParseError(input.to_string())),
            };
        }
        named_color(&lower)
            .map(|c| c)
            .ok_or_else(|| ColorParseError(input.to_string()))
    }

    /// Alias of [`Color::parse`] for callers thinking in CSS terms.
    pub fn parse_css(input: &str) -> Result<Color, ColorParseError> {
        Color::parse(input)
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [r, g, b, a] = self.to_rgba8();
        if a == 255 {
            write!(f, "#{r:02x}{g:02x}{b:02x}")
        } else {
            write!(f, "#{r:02x}{g:02x}{b:02x}{a:02x}")
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorParseError(pub String);

impl fmt::Display for ColorParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid CSS color: {:?}", self.0)
    }
}

impl std::error::Error for ColorParseError {}

const fn clamp01(v: f32) -> f32 {
    if v < 0.0 {
        0.0
    } else if v > 1.0 {
        1.0
    } else {
        v
    }
}

fn parse_hex(hex: &str, original: &str) -> Result<Color, ColorParseError> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ColorParseError(original.to_string()));
    }
    let nibble = |i: usize| -> u8 {
        u8::from_str_radix(&hex[i..i + 1], 16).unwrap_or(0) * 17
    };
    let byte = |i: usize| -> u8 { u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0) };
    match hex.len() {
        3 => Ok(Color::rgba8(nibble(0), nibble(1), nibble(2), 255)),
        4 => Ok(Color::rgba8(nibble(0), nibble(1), nibble(2), nibble(3))),
        6 => Ok(Color::rgba8(byte(0), byte(2), byte(4), 255)),
        8 => Ok(Color::rgba8(byte(0), byte(2), byte(4), byte(6))),
        _ => Err(ColorParseError(original.to_string())),
    }
}

fn parse_channel(token: &str) -> Option<f32> {
    if let Some(p) = token.strip_suffix('%') {
        let v: f32 = p.trim().parse().ok()?;
        Some((v / 100.0).clamp(0.0, 1.0))
    } else {
        let v: f32 = token.trim().parse().ok()?;
        Some((v / 255.0).clamp(0.0, 1.0))
    }
}

fn parse_alpha(token: &str) -> Option<f32> {
    if let Some(p) = token.strip_suffix('%') {
        let v: f32 = p.trim().parse().ok()?;
        Some((v / 100.0).clamp(0.0, 1.0))
    } else {
        let v: f32 = token.trim().parse().ok()?;
        Some(v.clamp(0.0, 1.0))
    }
}

fn parse_rgb(parts: &[&str], original: &str) -> Result<Color, ColorParseError> {
    if parts.len() != 3 && parts.len() != 4 {
        return Err(ColorParseError(original.to_string()));
    }
    let r = parse_channel(parts[0]).ok_or_else(|| ColorParseError(original.to_string()))?;
    let g = parse_channel(parts[1]).ok_or_else(|| ColorParseError(original.to_string()))?;
    let b = parse_channel(parts[2]).ok_or_else(|| ColorParseError(original.to_string()))?;
    let a = if parts.len() == 4 {
        parse_alpha(parts[3]).ok_or_else(|| ColorParseError(original.to_string()))?
    } else {
        1.0
    };
    Ok(Color::new(r, g, b, a))
}

fn parse_hsl(parts: &[&str], original: &str) -> Result<Color, ColorParseError> {
    if parts.len() != 3 && parts.len() != 4 {
        return Err(ColorParseError(original.to_string()));
    }
    let hue_token = parts[0]
        .strip_suffix("deg")
        .unwrap_or(parts[0]);
    let h: f32 = hue_token
        .parse()
        .map_err(|_| ColorParseError(original.to_string()))?;
    let s: f32 = parts[1]
        .trim_end_matches('%')
        .parse::<f32>()
        .map_err(|_| ColorParseError(original.to_string()))?
        / 100.0;
    let l: f32 = parts[2]
        .trim_end_matches('%')
        .parse::<f32>()
        .map_err(|_| ColorParseError(original.to_string()))?
        / 100.0;
    let a = if parts.len() == 4 {
        parse_alpha(parts[3]).ok_or_else(|| ColorParseError(original.to_string()))?
    } else {
        1.0
    };
    let h = (h.rem_euclid(360.0)) / 360.0;
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    let (r, g, b) = if s <= 0.0 {
        (l, l, l)
    } else {
        let q = if l < 0.5 {
            l * (1.0 + s)
        } else {
            l + s - l * s
        };
        let p = 2.0 * l - q;
        (
            hue_to_rgb(p, q, h + 1.0 / 3.0),
            hue_to_rgb(p, q, h),
            hue_to_rgb(p, q, h - 1.0 / 3.0),
        )
    };
    Ok(Color::new(r, g, b, a))
}

fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        p + (q - p) * 6.0 * t
    } else if t < 1.0 / 2.0 {
        q
    } else if t < 2.0 / 3.0 {
        p + (q - p) * (2.0 / 3.0 - t) * 6.0
    } else {
        p
    }
}

const NAMED: &[(&str, [u8; 4])] = &[
    ("black", [0, 0, 0, 255]),
    ("silver", [192, 192, 192, 255]),
    ("gray", [128, 128, 128, 255]),
    ("grey", [128, 128, 128, 255]),
    ("white", [255, 255, 255, 255]),
    ("maroon", [128, 0, 0, 255]),
    ("red", [255, 0, 0, 255]),
    ("purple", [128, 0, 128, 255]),
    ("fuchsia", [255, 0, 255, 255]),
    ("magenta", [255, 0, 255, 255]),
    ("green", [0, 128, 0, 255]),
    ("lime", [0, 255, 0, 255]),
    ("olive", [128, 128, 0, 255]),
    ("yellow", [255, 255, 0, 255]),
    ("navy", [0, 0, 128, 255]),
    ("blue", [0, 0, 255, 255]),
    ("teal", [0, 128, 128, 255]),
    ("aqua", [0, 255, 255, 255]),
    ("cyan", [0, 255, 255, 255]),
    ("orange", [255, 165, 0, 255]),
    ("orangered", [255, 69, 0, 255]),
    ("darkorange", [255, 140, 0, 255]),
    ("gold", [255, 215, 0, 255]),
    ("yellowgreen", [154, 205, 50, 255]),
    ("limegreen", [50, 205, 50, 255]),
    ("forestgreen", [34, 139, 34, 255]),
    ("seagreen", [46, 139, 87, 255]),
    ("darkgreen", [0, 100, 0, 255]),
    ("aquamarine", [127, 255, 212, 255]),
    ("turquoise", [64, 224, 208, 255]),
    ("deepskyblue", [0, 191, 255, 255]),
    ("skyblue", [135, 206, 235, 255]),
    ("steelblue", [70, 130, 180, 255]),
    ("dodgerblue", [30, 144, 255, 255]),
    ("cornflowerblue", [100, 149, 237, 255]),
    ("royalblue", [65, 105, 225, 255]),
    ("mediumblue", [0, 0, 205, 255]),
    ("darkblue", [0, 0, 139, 255]),
    ("midnightblue", [25, 25, 112, 255]),
    ("indigo", [75, 0, 130, 255]),
    ("violet", [238, 130, 238, 255]),
    ("orchid", [218, 112, 214, 255]),
    ("plum", [221, 160, 221, 255]),
    ("lavender", [230, 230, 250, 255]),
    ("pink", [255, 192, 203, 255]),
    ("hotpink", [255, 105, 180, 255]),
    ("deeppink", [255, 20, 147, 255]),
    ("crimson", [220, 20, 60, 255]),
    ("darkred", [139, 0, 0, 255]),
    ("firebrick", [178, 34, 34, 255]),
    ("indianred", [205, 92, 92, 255]),
    ("salmon", [250, 128, 114, 255]),
    ("tomato", [255, 99, 71, 255]),
    ("coral", [255, 127, 80, 255]),
    ("chocolate", [210, 105, 30, 255]),
    ("sienna", [160, 82, 45, 255]),
    ("saddlebrown", [139, 69, 19, 255]),
    ("brown", [165, 42, 42, 255]),
    ("tan", [210, 180, 140, 255]),
    ("beige", [245, 245, 220, 255]),
    ("ivory", [255, 255, 240, 255]),
    ("snow", [255, 250, 250, 255]),
    ("whitesmoke", [245, 245, 245, 255]),
    ("lightgray", [211, 211, 211, 255]),
    ("lightgrey", [211, 211, 211, 255]),
    ("darkgray", [169, 169, 169, 255]),
    ("darkgrey", [169, 169, 169, 255]),
    ("dimgray", [105, 105, 105, 255]),
    ("dimgrey", [105, 105, 105, 255]),
    ("lightslategray", [119, 136, 153, 255]),
    ("slategray", [112, 128, 144, 255]),
    ("darkslategray", [47, 79, 79, 255]),
    ("aliceblue", [240, 248, 255, 255]),
    ("ghostwhite", [248, 248, 255, 255]),
    ("mintcream", [245, 255, 250, 255]),
    ("honeydew", [240, 255, 240, 255]),
    ("linen", [250, 240, 230, 255]),
    ("wheat", [245, 222, 179, 255]),
    ("peachpuff", [255, 218, 185, 255]),
    ("moccasin", [255, 228, 181, 255]),
    ("khaki", [240, 230, 140, 255]),
    ("darkkhaki", [189, 183, 107, 255]),
    ("greenyellow", [173, 255, 47, 255]),
    ("chartreuse", [127, 255, 0, 255]),
    ("springgreen", [0, 255, 127, 255]),
    ("mediumspringgreen", [0, 250, 154, 255]),
    ("palegreen", [152, 251, 152, 255]),
    ("lightgreen", [144, 238, 144, 255]),
    ("mediumseagreen", [60, 179, 113, 255]),
    ("olivedrab", [107, 142, 35, 255]),
    ("darkolivegreen", [85, 107, 47, 255]),
    ("paleturquoise", [175, 238, 238, 255]),
    ("lightblue", [173, 216, 230, 255]),
    ("powderblue", [176, 224, 230, 255]),
    ("lightcyan", [224, 255, 255, 255]),
    ("palegoldenrod", [238, 232, 170, 255]),
    ("cornsilk", [255, 248, 220, 255]),
    ("lemonchiffon", [255, 250, 205, 255]),
    ("oldlace", [253, 245, 230, 255]),
    ("floralwhite", [255, 250, 240, 255]),
    ("seashell", [255, 245, 238, 255]),
    ("mistyrose", [255, 228, 225, 255]),
    ("lavenderblush", [255, 240, 245, 255]),
    ("thistle", [216, 191, 216, 255]),
    ("mediumpurple", [147, 112, 219, 255]),
    ("slateblue", [106, 90, 205, 255]),
    ("darkslateblue", [72, 61, 139, 255]),
    ("mediumvioletred", [199, 21, 133, 255]),
    ("palevioletred", [219, 112, 147, 255]),
    ("rosybrown", [188, 143, 143, 255]),
    ("lightcoral", [240, 128, 128, 255]),
];

fn named_color(name: &str) -> Option<Color> {
    NAMED
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, rgba)| Color::from_rgba8(*rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_css_colors() {
        assert_eq!(Color::parse("#f00").unwrap().to_rgba8(), [255, 0, 0, 255]);
        assert_eq!(
            Color::parse("#ff000080").unwrap().to_rgba8(),
            [255, 0, 0, 128]
        );
        assert_eq!(Color::parse("rgb(0, 255, 0)").unwrap().to_rgba8(), [0, 255, 0, 255]);
        assert_eq!(
            Color::parse("rgba(0, 0, 255, 0.5)").unwrap().to_rgba8()[3],
            128
        );
        assert_eq!(Color::parse("transparent").unwrap(), Color::TRANSPARENT);
        assert!(Color::parse("notacolor").is_err());
    }

    #[test]
    fn parses_hsl() {
        let c = Color::parse("hsl(120, 100%, 50%)").unwrap();
        assert_eq!(c.to_rgba8(), [0, 255, 0, 255]);
    }
}
