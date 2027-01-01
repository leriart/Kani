// SPDX-License-Identifier: AGPL-3.0-only
//! Small HTML-like rich text parser used by text layout and rendering.
//!
//! Supported tags: `<b>`, `<strong>`, `<i>`, `<em>`, `<u>`, `<s>`/`<del>`,
//! `<mark>`, `<font>` (color, size, face), `<span>` with inline CSS `style`
//! (weight/style/decoration/color/background-color/size/family/alignment),
//! `<code>`, headings, `<ul>`/`<ol>`/`<li>` lists, `<blockquote>`, `<br>` and
//! `<p>`/`<div>` paragraph breaks with block alignment. Character entities
//! (`&amp;`, `&lt;`, `&#x2026;`, ...) are decoded.

use super::{HorizontalAlignment, TextStyle};
use crate::color::Color;

/// Per-span style overrides produced by rich text markup.
#[derive(Clone, Debug, PartialEq)]
pub struct SpanStyle {
    pub weight: u16,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: Option<Color>,
    pub background: Option<Color>,
    pub font_size: Option<f32>,
    pub font_family: Option<String>,
    /// Per-span/block horizontal alignment override (from `<p align>` or
    /// `text-align` in inline CSS).
    pub text_align: Option<HorizontalAlignment>,
}

impl SpanStyle {
    pub fn from_text_style(style: &TextStyle) -> Self {
        Self {
            weight: style.weight,
            italic: style.italic,
            underline: false,
            strike: false,
            color: None,
            background: None,
            font_size: None,
            font_family: None,
            text_align: None,
        }
    }

    pub fn plain(style: &TextStyle) -> Self {
        Self::from_text_style(style)
    }
}

/// A contiguous run of plain text with a single resolved span style.
#[derive(Clone, Debug, PartialEq)]
pub struct RichTextSpan {
    pub text: String,
    pub start: usize,
    pub end: usize,
    pub style: SpanStyle,
}

impl RichTextSpan {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

/// Parses rich text markup using the default base style.
pub fn parse_rich_text(markup: &str) -> Vec<RichTextSpan> {
    parse_rich_text_styled(markup, &TextStyle::default())
}

/// Parses rich text markup, inheriting unspecified properties from `base`.
pub fn parse_rich_text_styled(markup: &str, base: &TextStyle) -> Vec<RichTextSpan> {
    let base_span = SpanStyle::from_text_style(base);
    let mut state = base_span.clone();
    let mut stack: Vec<(String, SpanStyle)> = Vec::new();
    let mut out: Vec<RichTextSpan> = Vec::new();
    let mut pending = String::new();
    let mut pending_style = state.clone();
    let mut offset = 0usize;
    let mut lists: Vec<(bool, usize)> = Vec::new();

    let flush = |out: &mut Vec<RichTextSpan>,
                 pending: &mut String,
                 style: &SpanStyle,
                 offset: &mut usize| {
        if pending.is_empty() {
            return;
        }
        let text = std::mem::take(pending);
        let start = *offset;
        *offset += text.len();
        out.push(RichTextSpan {
            text,
            start,
            end: *offset,
            style: style.clone(),
        });
    };

    let mut i = 0usize;
    while i < markup.len() {
        let ch = markup[i..].chars().next().unwrap();
        if ch == '<' {
            if let Some(rel_end) = find_tag_end(markup, i) {
                let tag_body = &markup[i + 1..rel_end];
                let tag_trim = tag_body.trim();
                if tag_trim.starts_with('!') || tag_trim.starts_with('?') {
                    i = rel_end + 1;
                    continue;
                }
                if let Some(tag) = parse_tag(tag_trim) {
                    let closing = tag.closing;
                    let self_closing = tag.self_closing;
                    let mut next_style = state.clone();
                    let mut recognized = true;
                    let mut break_before = false;
                    let mut break_after = false;
                    let mut prefix: Option<String> = None;
                    match tag.name.as_str() {
                        "br" => {}
                        "p" | "div" => {
                            break_before = !closing;
                            break_after = closing || self_closing;
                            for (key, value) in &tag.attrs {
                                if key == "align" {
                                    next_style.text_align = parse_align(value);
                                }
                            }
                        }
                        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                            break_before = !closing;
                            break_after = closing || self_closing;
                            next_style.weight = 700;
                            let scale = match tag.name.as_str() {
                                "h1" => 2.0,
                                "h2" => 1.6,
                                "h3" => 1.35,
                                "h4" => 1.2,
                                "h5" => 1.1,
                                _ => 1.0,
                            };
                            next_style.font_size = Some((base.font_size * scale).max(1.0));
                        }
                        "blockquote" => {
                            break_before = !closing;
                            break_after = closing || self_closing;
                            next_style.italic = true;
                        }
                        "ul" | "ol" => {
                            break_before = !closing;
                            if !closing {
                                lists.push((tag.name == "ol", 0));
                            } else if let Some(pos) =
                                lists.iter().rposition(|(ordered, _)| *ordered == (tag.name == "ol"))
                            {
                                lists.remove(pos);
                            }
                            break_after = closing || self_closing;
                        }
                        "li" => {
                            break_before = !closing;
                            break_after = closing || self_closing;
                            if closing {
                                // list item close only ends the line
                            } else if let Some((ordered, counter)) = lists.last_mut() {
                                if *ordered {
                                    *counter += 1;
                                    prefix = Some(format!("{counter}. "));
                                } else {
                                    prefix = Some("\u{2022} ".to_string());
                                }
                            }
                        }
                        "b" | "strong" => {
                            next_style.weight = 700;
                        }
                        "i" | "em" | "cite" | "var" => {
                            next_style.italic = true;
                        }
                        "u" | "ins" => {
                            next_style.underline = true;
                        }
                        "s" | "strike" | "del" => {
                            next_style.strike = true;
                        }
                        "mark" => {
                            if next_style.background.is_none() {
                                next_style.background = Some(Color::rgb(255, 255, 0));
                            }
                        }
                        "code" | "pre" | "tt" | "kbd" | "samp" => {
                            next_style.font_family = Some("monospace".to_string());
                        }
                        "font" => {
                            for (key, value) in &tag.attrs {
                                match key.as_str() {
                                    "color" => {
                                        if let Ok(color) = parse_color(value) {
                                            next_style.color = Some(color);
                                        }
                                    }
                                    "size" => {
                                        if let Some(size) = parse_font_size(value, base.font_size) {
                                            next_style.font_size = Some(size);
                                        }
                                    }
                                    "face" => {
                                        let face = value.trim().trim_matches(|c| c == '\'' || c == '"');
                                        if !face.is_empty() {
                                            next_style.font_family = Some(face.to_string());
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        "span" | "a" | "small" | "big" | "sub" | "sup" => {
                            for (key, value) in &tag.attrs {
                                match key.as_str() {
                                    "style" => apply_css_style(value, &mut next_style, base.font_size),
                                    "color" => {
                                        if let Ok(color) = parse_color(value) {
                                            next_style.color = Some(color);
                                        }
                                    }
                                    "align" => {
                                        next_style.text_align = parse_align(value);
                                    }
                                    "size" if tag.name == "font" => {
                                        if let Some(size) = parse_font_size(value, base.font_size) {
                                            next_style.font_size = Some(size);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            if tag.name == "small" {
                                next_style.font_size =
                                    Some((base.font_size * 0.85).max(1.0));
                            } else if tag.name == "big" {
                                next_style.font_size =
                                    Some((base.font_size * 1.25).max(1.0));
                            }
                        }
                        _ => recognized = false,
                    }
                    if recognized {
                        flush(&mut out, &mut pending, &pending_style, &mut offset);
                        if closing {
                            if let Some(pos) = stack.iter().rposition(|(name, _)| name == &tag.name) {
                                let (_, saved) = stack.remove(pos);
                                stack.truncate(pos);
                                state = saved;
                            } else if matches!(
                                tag.name.as_str(),
                                "b" | "strong" | "i" | "em" | "u" | "ins" | "s" | "strike"
                                    | "del" | "mark" | "font" | "span" | "code" | "pre" | "tt"
                                    | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote"
                                    | "a" | "small" | "big" | "sub" | "sup"
                            ) {
                                state = stack
                                    .last()
                                    .map(|(_, s)| s.clone())
                                    .unwrap_or_else(|| base_span.clone());
                            }
                        } else if matches!(tag.name.as_str(), "br") {
                            if !ends_with_newline(&out, &pending) {
                                pending.push('\n');
                            }
                        } else if !self_closing && !matches!(tag.name.as_str(), "li") {
                            stack.push((tag.name.clone(), state.clone()));
                            state = next_style;
                        } else if !self_closing && matches!(tag.name.as_str(), "li") {
                            // List item marker is emitted as its own styled text,
                            // and the item body inherits the current style.
                            stack.push((tag.name.clone(), state.clone()));
                            state = next_style;
                        }
                        if break_before
                            && (!out.is_empty() || !pending.is_empty())
                            && !ends_with_newline(&out, &pending)
                        {
                            pending.push('\n');
                        }
                        if let Some(marker) = prefix {
                            pending.push_str(&marker);
                        }
                        if break_after && !ends_with_newline(&out, &pending) {
                            pending.push('\n');
                        }
                        pending_style = state.clone();
                    }
                    i = rel_end + 1;
                    continue;
                }
            }
        }
        if ch == '&' {
            if let Some((decoded, consumed)) = decode_entity(&markup[i..]) {
                if pending_style != state && !pending.is_empty() {
                    flush(&mut out, &mut pending, &pending_style, &mut offset);
                }
                if pending.is_empty() {
                    pending_style = state.clone();
                }
                pending.push_str(&decoded);
                i += consumed;
                continue;
            }
        }
        if pending_style != state && !pending.is_empty() {
            flush(&mut out, &mut pending, &pending_style, &mut offset);
        }
        if pending.is_empty() {
            pending_style = state.clone();
        }
        pending.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut out, &mut pending, &pending_style, &mut offset);
    out
}

fn ends_with_newline(out: &[RichTextSpan], pending: &str) -> bool {
    if let Some(ch) = pending.chars().last() {
        return ch == '\n';
    }
    out.last()
        .and_then(|span| span.text.chars().last())
        .is_some_and(|ch| ch == '\n')
}

fn find_tag_end(markup: &str, start: usize) -> Option<usize> {
    let bytes = markup.as_bytes();
    let mut i = start + 1;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) => {
                if b == q {
                    quote = None;
                }
            }
            None => {
                if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    return Some(i);
                } else if b == b'<' {
                    return None;
                }
            }
        }
        i += 1;
    }
    None
}

struct ParsedTag {
    name: String,
    closing: bool,
    self_closing: bool,
    attrs: Vec<(String, String)>,
}

fn parse_tag(body: &str) -> Option<ParsedTag> {
    let mut rest = body.trim();
    if rest.is_empty() {
        return None;
    }
    let closing = if let Some(stripped) = rest.strip_prefix('/') {
        rest = stripped.trim_start();
        true
    } else {
        false
    };
    let self_closing = rest.ends_with('/');
    if self_closing {
        rest = rest[..rest.len() - 1].trim_end();
    }
    let name_end = rest
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(rest.len());
    let name = rest[..name_end].to_ascii_lowercase();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let mut attrs = Vec::new();
    let mut attr_rest = &rest[name_end..];
    while !attr_rest.is_empty() {
        attr_rest = attr_rest.trim_start();
        if attr_rest.is_empty() || attr_rest.starts_with('/') {
            break;
        }
        let key_end = attr_rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '/')
            .unwrap_or(attr_rest.len());
        if key_end == 0 {
            break;
        }
        let key = attr_rest[..key_end].to_ascii_lowercase();
        attr_rest = &attr_rest[key_end..];
        attr_rest = attr_rest.trim_start();
        let value = if let Some(after_eq) = attr_rest.strip_prefix('=') {
            let after_eq = after_eq.trim_start();
            if let Some(quote) = after_eq.chars().next().filter(|c| *c == '"' || *c == '\'') {
                let inner = &after_eq[quote.len_utf8()..];
                if let Some(end) = inner.find(quote) {
                    let value = &inner[..end];
                    attr_rest = &inner[end + quote.len_utf8()..];
                    value.to_string()
                } else {
                    attr_rest = "";
                    inner.to_string()
                }
            } else {
                let end = after_eq
                    .find(|c: char| c.is_whitespace() || c == '/')
                    .unwrap_or(after_eq.len());
                let value = &after_eq[..end];
                attr_rest = &after_eq[end..];
                value.to_string()
            }
        } else {
            String::new()
        };
        attrs.push((key, decode_entities(&value)));
    }
    Some(ParsedTag {
        name,
        closing,
        self_closing,
        attrs,
    })
}

fn parse_color(value: &str) -> Result<Color, ()> {
    let trimmed = value.trim();
    Color::parse(trimmed)
        .or_else(|_| Color::parse_css_hex(trimmed))
        .map_err(|_| ())
}

fn parse_font_size(value: &str, base_size: f32) -> Option<f32> {
    let trimmed = value.trim().to_ascii_lowercase();
    let (numeric, scale) = if let Some(v) = trimmed.strip_suffix("px") {
        (v, 1.0)
    } else if let Some(v) = trimmed.strip_suffix("pt") {
        (v, 4.0 / 3.0)
    } else if let Some(v) = trimmed.strip_suffix("rem") {
        (v, 16.0)
    } else if let Some(v) = trimmed.strip_suffix("em") {
        (v, base_size.max(1.0))
    } else if let Some(v) = trimmed.strip_suffix('%') {
        (v, base_size.max(1.0) / 100.0)
    } else {
        (trimmed.as_str(), 1.0)
    };
    let n: f32 = numeric.trim().parse().ok()?;
    if !n.is_finite() || n <= 0.0 {
        return None;
    }
    if scale == 1.0
        && !trimmed.ends_with("px")
        && !trimmed.ends_with("pt")
        && n <= 7.0
        && n.fract() == 0.0
    {
        const SIZES: [f32; 7] = [10.0, 13.0, 16.0, 18.0, 24.0, 32.0, 48.0];
        let idx = (n.round() as usize).clamp(1, 7) - 1;
        return Some(SIZES[idx]);
    }
    Some((n * scale).max(base_size * 0.1))
}

fn apply_css_style(value: &str, style: &mut SpanStyle, base_size: f32) {
    for decl in value.split(';') {
        let Some((key, val)) = decl.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let val = val.trim();
        match key.as_str() {
            "font-weight" => {
                if val.eq_ignore_ascii_case("bold") || val == "700" {
                    style.weight = 700;
                } else if val.eq_ignore_ascii_case("normal") {
                    style.weight = 400;
                } else if let Ok(weight) = val.parse::<u16>() {
                    if (100..=900).contains(&weight) {
                        style.weight = weight;
                    }
                }
            }
            "font-style" => {
                if val.eq_ignore_ascii_case("italic") || val.eq_ignore_ascii_case("oblique") {
                    style.italic = true;
                } else if val.eq_ignore_ascii_case("normal") {
                    style.italic = false;
                }
            }
            "text-decoration" | "text-decoration-line" => {
                let lower = val.to_ascii_lowercase();
                if lower.contains("none") {
                    style.underline = false;
                    style.strike = false;
                } else {
                    if lower.contains("underline") {
                        style.underline = true;
                    }
                    if lower.contains("line-through") {
                        style.strike = true;
                    }
                }
            }
            "color" => {
                if let Ok(color) = parse_color(val) {
                    style.color = Some(color);
                }
            }
            "background" | "background-color" => {
                if val.eq_ignore_ascii_case("transparent") || val.eq_ignore_ascii_case("none") {
                    style.background = None;
                } else if let Ok(color) = parse_color(val) {
                    style.background = Some(color);
                }
            }
            "text-align" | "align" => {
                if let Some(align) = parse_align(val) {
                    style.text_align = Some(align);
                }
            }
            "font-size" => {
                if let Some(size) = parse_font_size(val, base_size) {
                    style.font_size = Some(size);
                }
            }
            "font-family" => {
                let family = val
                    .split(',')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_matches(|c| c == '"' || c == '\'');
                if !family.is_empty() {
                    style.font_family = Some(family.to_string());
                }
            }
            "font" => {
                // Minimal font shorthand: style/weight/size/family.
                let tokens: Vec<&str> = val.split_whitespace().collect();
                for (i, tok) in tokens.iter().enumerate() {
                    if let Some(size) = parse_font_size(tok, base_size) {
                        style.font_size = Some(size);
                        if let Some(family) = tokens.get(i + 1) {
                            let family = family
                                .split(',')
                                .next()
                                .unwrap_or("")
                                .trim()
                                .trim_matches(|c| c == '"' || c == '\'');
                            if !family.is_empty() {
                                style.font_family = Some(family.to_string());
                            }
                        }
                        break;
                    }
                    if tok.eq_ignore_ascii_case("italic") || tok.eq_ignore_ascii_case("oblique") {
                        style.italic = true;
                    } else if tok.eq_ignore_ascii_case("bold") || tok.eq_ignore_ascii_case("700") {
                        style.weight = 700;
                    }
                }
            }
            _ => {}
        }
    }
}

fn parse_align(value: &str) -> Option<HorizontalAlignment> {
    match value.trim().to_ascii_lowercase().as_str() {
        "left" | "start" | "justify" => Some(HorizontalAlignment::Left),
        "center" | "middle" => Some(HorizontalAlignment::Center),
        "right" | "end" => Some(HorizontalAlignment::Right),
        _ => None,
    }
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let ch = text[i..].chars().next().unwrap();
        if ch == '&' {
            if let Some((decoded, consumed)) = decode_entity(&text[i..]) {
                out.push_str(&decoded);
                i += consumed;
                continue;
            }
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn decode_entity(text: &str) -> Option<(String, usize)> {
    let rest = text.strip_prefix('&')?;
    let semi = rest.find(';')?;
    if semi == 0 || semi > 32 {
        return None;
    }
    let body = &rest[..semi];
    let decoded = if let Some(num) = body.strip_prefix('#') {
        let (radix, digits) = if let Some(hex) = num.strip_prefix(['x', 'X']) {
            (16, hex)
        } else {
            (10, num)
        };
        let value = u32::from_str_radix(digits, radix).ok()?;
        char::from_u32(value)?.to_string()
    } else {
        match body {
            "amp" => "&".to_string(),
            "lt" => "<".to_string(),
            "gt" => ">".to_string(),
            "quot" => "\"".to_string(),
            "apos" | "#39" => "'".to_string(),
            "nbsp" => "\u{00a0}".to_string(),
            "mdash" => "\u{2014}".to_string(),
            "ndash" => "\u{2013}".to_string(),
            "hellip" => "\u{2026}".to_string(),
            "copy" => "\u{00a9}".to_string(),
            "reg" => "\u{00ae}".to_string(),
            "trade" => "\u{2122}".to_string(),
            "larr" => "\u{2190}".to_string(),
            "rarr" => "\u{2192}".to_string(),
            "uarr" => "\u{2191}".to_string(),
            "darr" => "\u{2193}".to_string(),
            _ => return None,
        }
    };
    Some((decoded, semi + 2))
}

/// Concatenated plain text of parsed rich spans.
pub fn rich_text_plain(spans: &[RichTextSpan]) -> String {
    let mut out = String::new();
    for span in spans {
        out.push_str(&span.text);
    }
    out
}
