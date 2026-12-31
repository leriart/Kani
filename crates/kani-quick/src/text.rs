// SPDX-License-Identifier: AGPL-3.0-only
//! Text measurement hook and deterministic approximate text layout.
//!
//! The renderer (or a platform font backend) implements [`TextMeasurer`] to
//! provide real font metrics and run widths. [`ApproximateTextMeasurer`] is a
//! deterministic fallback for headless tests and for the QML bridge before a
//! real font backend is attached. Layout computes wrapping, elision, alignment
//! and line boxes; line boxes are the input consumed by the renderer.

use std::fmt;

/// Font description independent of any font backend.
#[derive(Clone, Debug, PartialEq)]
pub struct FontStyle {
    pub family: String,
    pub pixel_size: f32,
    /// CSS/Qt-style weight (`400` normal, `700` bold).
    pub weight: u16,
    pub italic: bool,
    pub letter_spacing: f32,
    pub word_spacing: f32,
    /// Explicit line height in pixels; `0` derives `pixel_size * 1.2`.
    pub line_height: f32,
}

impl Default for FontStyle {
    fn default() -> Self {
        Self {
            family: "sans-serif".to_string(),
            pixel_size: 16.0,
            weight: 400,
            italic: false,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            line_height: 0.0,
        }
    }
}

impl FontStyle {
    pub fn new(family: impl Into<String>, pixel_size: f32) -> Self {
        Self {
            family: family.into(),
            pixel_size,
            ..Self::default()
        }
    }

    pub fn bold(mut self) -> Self {
        self.weight = 700;
        self
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub fn with_letter_spacing(mut self, spacing: f32) -> Self {
        self.letter_spacing = spacing;
        self
    }

    pub fn with_line_height(mut self, line_height: f32) -> Self {
        self.line_height = line_height;
        self
    }
}

/// Vertical font metrics in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FontMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_height: f32,
}

impl FontMetrics {
    pub fn height(self) -> f32 {
        self.ascent + self.descent
    }
}

/// Line wrapping mode (`Text.wrapMode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextWrap {
    #[default]
    NoWrap,
    WordWrap,
    WrapAnywhere,
}

/// Elision mode (`Text.elide`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextElide {
    #[default]
    None,
    ElideLeft,
    ElideRight,
    ElideMiddle,
}

/// Horizontal text alignment (`Text.horizontalAlignment`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Vertical text alignment (`Text.verticalAlignment`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextVAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

/// Complete style for measuring/laying out text.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub font: FontStyle,
    pub wrap: TextWrap,
    pub elide: TextElide,
    pub horizontal_alignment: TextAlign,
    pub vertical_alignment: TextVAlign,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font: FontStyle::default(),
            wrap: TextWrap::NoWrap,
            elide: TextElide::None,
            horizontal_alignment: TextAlign::Left,
            vertical_alignment: TextVAlign::Top,
        }
    }
}

/// Input to a text layout pass: text, style and available box.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLayoutInput {
    pub text: String,
    pub style: TextStyle,
    pub available_width: Option<f32>,
    pub available_height: Option<f32>,
}

impl TextLayoutInput {
    pub fn new(text: impl Into<String>, style: TextStyle) -> Self {
        Self {
            text: text.into(),
            style,
            available_width: None,
            available_height: None,
        }
    }

    pub fn with_width(mut self, width: f32) -> Self {
        self.available_width = Some(width);
        self
    }

    pub fn with_height(mut self, height: f32) -> Self {
        self.available_height = Some(height);
        self
    }

    pub fn with_size(mut self, width: f32, height: f32) -> Self {
        self.available_width = Some(width);
        self.available_height = Some(height);
        self
    }
}

/// Metrics summary for measured text.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextMetrics {
    /// Width of the widest laid-out line.
    pub width: f32,
    /// Height of all visible lines.
    pub height: f32,
    pub line_count: usize,
    /// Baseline of the first line relative to the layout top.
    pub baseline: f32,
}

/// One laid-out line box.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub baseline: f32,
    pub elided: bool,
}

/// Result of laying out text.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLayout {
    pub lines: Vec<TextLine>,
    /// Layout content width (see `metrics.width` for the widest line).
    pub width: f32,
    pub height: f32,
    pub metrics: TextMetrics,
}

impl TextLayout {
    pub fn line_texts(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().map(|l| l.text.as_str())
    }

    /// Append the laid-out plain text (one string per line).
    pub fn joined_text(&self) -> String {
        self.lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Hook implemented by a real font shaper or by
/// [`ApproximateTextMeasurer`].
pub trait TextMeasurer {
    /// Vertical metrics for the given font.
    fn font_metrics(&self, font: &FontStyle) -> FontMetrics;

    /// Unwrapped width of a single run of text.
    fn measure_run(&self, text: &str, font: &FontStyle) -> f32;

    /// Lay out and measure text according to `style` and `max_width`.
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> TextMetrics {
        let mut input = TextLayoutInput::new(text, style.clone());
        input.available_width = max_width;
        layout_text(self, &input).metrics
    }

    /// Full layout (lines, alignment, elision).
    fn layout(&self, input: &TextLayoutInput) -> TextLayout {
        layout_text(self, input)
    }
}

/// Callback-based measurer for tests and bridge adapters.
pub struct CallbackMeasurer<F> {
    metrics: FontMetrics,
    measure_run: F,
}

impl<F: Fn(&str, &FontStyle) -> f32> CallbackMeasurer<F> {
    pub fn new(metrics: FontMetrics, measure_run: F) -> Self {
        Self {
            metrics,
            measure_run,
        }
    }
}

impl<F: Fn(&str, &FontStyle) -> f32> TextMeasurer for CallbackMeasurer<F> {
    fn font_metrics(&self, _font: &FontStyle) -> FontMetrics {
        self.metrics
    }

    fn measure_run(&self, text: &str, font: &FontStyle) -> f32 {
        (self.measure_run)(text, font)
    }
}

/// Deterministic approximate metrics for headless tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ApproximateTextMeasurer {
    /// Advance factor for regular characters, relative to `pixel_size`.
    pub factor: f32,
}

impl Default for ApproximateTextMeasurer {
    fn default() -> Self {
        Self { factor: 0.55 }
    }
}

impl ApproximateTextMeasurer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn char_factor(&self, family: &str) -> f32 {
        let lower = family.to_ascii_lowercase();
        if lower.contains("mono") {
            0.6
        } else {
            self.factor
        }
    }

    fn width_of_char(&self, ch: char, font: &FontStyle) -> f32 {
        let base = self.char_factor(&font.family);
        let relative = if ch == ' ' {
            0.28 / 0.55
        } else if ch == '\t' {
            1.12 / 0.55
        } else if matches!(
            ch,
            'i' | 'l' | 'I' | '.' | ',' | '\'' | '!' | '|' | ':' | ';' | '(' | ')' | '[' | ']'
        ) {
            0.3 / 0.55
        } else if (ch as u32) >= 0x2E80 || (ch as u32) >= 0x1F300 {
            1.0 / 0.55
        } else if ch.is_uppercase() {
            0.62 / 0.55
        } else {
            1.0
        };
        let mut width = font.pixel_size * base * relative;
        if font.weight >= 600 {
            width *= 1.04;
        }
        width
    }
}

impl TextMeasurer for ApproximateTextMeasurer {
    fn font_metrics(&self, font: &FontStyle) -> FontMetrics {
        let pixel = font.pixel_size.max(1.0);
        let line_height = if font.line_height > 0.0 {
            font.line_height
        } else {
            pixel * 1.2
        };
        let leading = (line_height - pixel).max(0.0) * 0.5;
        let ascent = leading + pixel * 0.8;
        let descent = (line_height - ascent).max(pixel * 0.2);
        FontMetrics {
            ascent,
            descent,
            line_height: line_height.max(ascent + descent),
        }
    }

    fn measure_run(&self, text: &str, font: &FontStyle) -> f32 {
        let mut total = 0.0f32;
        let chars: Vec<char> = text.chars().collect();
        let mut spaces = 0usize;
        for &ch in &chars {
            total += self.width_of_char(ch, font);
            if ch == ' ' {
                spaces += 1;
            }
        }
        if chars.len() > 1 {
            total += font.letter_spacing * (chars.len() - 1) as f32;
        }
        total += font.word_spacing * spaces as f32;
        total.max(0.0)
    }
}

/// Free-function convenience wrapper around [`TextMeasurer::measure`].
pub fn measure_text(
    measurer: &dyn TextMeasurer,
    text: &str,
    style: &TextStyle,
    max_width: Option<f32>,
) -> TextMetrics {
    measurer.measure(text, style, max_width)
}

/// Lay out text according to `input`.
pub fn layout_text<M: TextMeasurer + ?Sized>(measurer: &M, input: &TextLayoutInput) -> TextLayout {
    let style = &input.style;
    let font = &style.font;
    let fm = measurer.font_metrics(font);
    let line_height = fm.line_height.max(1.0);
    let max_width = input.available_width.filter(|w| *w > 0.0);

    // 1. Split paragraphs and wrap each one.
    let mut raw_lines: Vec<String> = Vec::new();
    for paragraph in input.text.split('\n') {
        match style.wrap {
            TextWrap::NoWrap => raw_lines.push(paragraph.to_string()),
            TextWrap::WordWrap => {
                wrap_words(measurer, paragraph, font, max_width, &mut raw_lines);
            }
            TextWrap::WrapAnywhere => {
                wrap_anywhere(measurer, paragraph, font, max_width, &mut raw_lines);
            }
        }
    }
    if raw_lines.is_empty() {
        raw_lines.push(String::new());
    }

    // 2. Truncate by available height and elide if requested.
    let mut elided_flags = vec![false; raw_lines.len()];
    if let Some(height) = input.available_height {
        let max_lines = ((height + 1.0e-3) / line_height).floor().max(0.0) as usize;
        if max_lines == 0 {
            raw_lines.clear();
        } else if raw_lines.len() > max_lines {
            raw_lines.truncate(max_lines);
            elided_flags.truncate(max_lines);
            if style.elide != TextElide::None {
                if let Some(last) = raw_lines.last_mut() {
                    let w = measurer.measure_run(last, font);
                    let ell_w = measurer.measure_run("…", font);
                    if let Some(max_w) = max_width {
                        if w + ell_w <= max_w + 1.0e-3 {
                            last.push('…');
                        } else {
                            let (new, _) =
                                elide_line(measurer, last, font, max_w, style.elide);
                            *last = new;
                        }
                    } else {
                        last.push('…');
                    }
                    if let Some(flag) = elided_flags.last_mut() {
                        *flag = true;
                    }
                }
            }
        }
    }
    if let Some(max_w) = max_width {
        if style.elide != TextElide::None {
            for (line, flag) in raw_lines.iter_mut().zip(elided_flags.iter_mut()) {
                if *flag {
                    continue;
                }
                let w = measurer.measure_run(line, font);
                if w > max_w + 1.0e-3 {
                    let (new, changed) = elide_line(measurer, line, font, max_w, style.elide);
                    *line = new;
                    *flag = changed;
                }
            }
        }
    }

    if raw_lines.is_empty() {
        return TextLayout {
            lines: Vec::new(),
            width: 0.0,
            height: 0.0,
            metrics: TextMetrics {
                width: 0.0,
                height: 0.0,
                line_count: 0,
                baseline: 0.0,
            },
        };
    }

    // 3. Measure lines and align them.
    let widths: Vec<f32> = raw_lines
        .iter()
        .map(|line| measurer.measure_run(line, font))
        .collect();
    let max_line_width = widths.iter().copied().fold(0.0f32, f32::max);
    let total_height = raw_lines.len() as f32 * line_height;
    let align_width = max_width.unwrap_or(max_line_width);
    let align_height = input.available_height.unwrap_or(total_height);
    let v_offset = match style.vertical_alignment {
        TextVAlign::Top => 0.0,
        TextVAlign::Middle => ((align_height - total_height) * 0.5).max(0.0),
        TextVAlign::Bottom => (align_height - total_height).max(0.0),
    };

    let mut lines = Vec::with_capacity(raw_lines.len());
    for (idx, (text, width)) in raw_lines.into_iter().zip(widths.into_iter()).enumerate() {
        let x = match style.horizontal_alignment {
            TextAlign::Left => 0.0,
            TextAlign::Center => (align_width - width) * 0.5,
            TextAlign::Right => align_width - width,
        };
        let y = v_offset + idx as f32 * line_height;
        lines.push(TextLine {
            text,
            x,
            y,
            width,
            height: line_height,
            baseline: y + fm.ascent,
            elided: elided_flags[idx],
        });
    }

    let layout_width = if style.wrap != TextWrap::NoWrap || style.elide != TextElide::None {
        max_width.unwrap_or(max_line_width)
    } else {
        max_line_width
    };
    let metrics = TextMetrics {
        width: max_line_width,
        height: total_height,
        line_count: lines.len(),
        baseline: fm.ascent,
    };
    TextLayout {
        lines,
        width: layout_width,
        height: total_height,
        metrics,
    }
}

fn wrap_words<M: TextMeasurer + ?Sized>(
    measurer: &M,
    paragraph: &str,
    font: &FontStyle,
    max_width: Option<f32>,
    out: &mut Vec<String>,
) {
    let Some(max_w) = max_width else {
        out.push(paragraph.to_string());
        return;
    };
    if paragraph.is_empty() {
        out.push(String::new());
        return;
    }
    let mut line = String::new();
    for word in paragraph.split(' ') {
        if word.is_empty() {
            if !line.is_empty() {
                // Keep a single space when it fits.
                let candidate = format!("{line} ");
                if measurer.measure_run(&candidate, font) <= max_w {
                    line = candidate;
                }
            }
            continue;
        }
        let candidate = if line.is_empty() {
            word.to_string()
        } else {
            format!("{line} {word}")
        };
        if measurer.measure_run(&candidate, font) <= max_w + 1.0e-3 || line.is_empty() {
            // Words wider than the line stay on their own line (WordWrap does
            // not split words; use WrapAnywhere for that).
            line = candidate;
        } else {
            out.push(line.trim_end().to_string());
            line = word.to_string();
        }
    }
    out.push(line.trim_end().to_string());
}

fn wrap_anywhere<M: TextMeasurer + ?Sized>(
    measurer: &M,
    paragraph: &str,
    font: &FontStyle,
    max_width: Option<f32>,
    out: &mut Vec<String>,
) {
    let Some(max_w) = max_width else {
        out.push(paragraph.to_string());
        return;
    };
    if paragraph.is_empty() {
        out.push(String::new());
        return;
    }
    let mut line = String::new();
    for ch in paragraph.chars() {
        let mut candidate = line.clone();
        candidate.push(ch);
        if !line.is_empty() && measurer.measure_run(&candidate, font) > max_w + 1.0e-3 {
            out.push(line);
            line = ch.to_string();
        } else {
            line = candidate;
        }
    }
    out.push(line);
}

fn elide_line<M: TextMeasurer + ?Sized>(
    measurer: &M,
    line: &str,
    font: &FontStyle,
    max_width: f32,
    mode: TextElide,
) -> (String, bool) {
    if measurer.measure_run(line, font) <= max_width + 1.0e-3 {
        return (line.to_string(), false);
    }
    let ell = '…';
    let ell_w = measurer.measure_run("…", font);
    if ell_w > max_width + 1.0e-3 {
        return (String::new(), true);
    }
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    let join = |slice: &[char]| -> String { slice.iter().collect() };

    match mode {
        TextElide::None => (line.to_string(), false),
        TextElide::ElideRight => {
            let mut best = String::new();
            for k in (0..n).rev() {
                let prefix: String = chars[..k].iter().collect();
                let candidate = format!("{prefix}{ell}");
                if measurer.measure_run(&candidate, font) <= max_width + 1.0e-3 {
                    best = candidate;
                    break;
                }
            }
            if best.is_empty() {
                best = ell.to_string();
            }
            (best, true)
        }
        TextElide::ElideLeft => {
            let mut best = String::new();
            for k in 1..=n {
                let suffix: String = chars[n - k..].iter().collect();
                let candidate = format!("{ell}{suffix}");
                if measurer.measure_run(&candidate, font) <= max_width + 1.0e-3 {
                    best = candidate;
                } else {
                    break;
                }
            }
            if best.is_empty() {
                best = ell.to_string();
            }
            (best, true)
        }
        TextElide::ElideMiddle => {
            let mut best = ell.to_string();
            let mut best_count = 0usize;
            for left in 0..=n {
                for right in 0..=(n - left) {
                    let prefix = join(&chars[..left]);
                    let suffix = join(&chars[n - right..]);
                    let candidate = format!("{prefix}{ell}{suffix}");
                    if measurer.measure_run(&candidate, font) <= max_width + 1.0e-3 {
                        if left + right > best_count {
                            best_count = left + right;
                            best = candidate;
                        }
                    }
                }
            }
            (best, true)
        }
    }
}

impl fmt::Display for TextLayout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.joined_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approximate_metrics_are_deterministic_and_scale_with_font() {
        let m = ApproximateTextMeasurer::new();
        let style = TextStyle::default();
        let a = m.measure("Hello", &style, None);
        let b = m.measure("Hello", &style, None);
        assert_eq!(a, b);
        assert!(a.width > 0.0);
        let mut bigger = style.clone();
        bigger.font.pixel_size = 32.0;
        let c = m.measure("Hello", &bigger, None);
        assert!(c.width > a.width * 1.8);
        assert!(c.height > a.height * 1.8);
        let mut bold = style.clone();
        bold.font.weight = 700;
        let d = m.measure("Hello", &bold, None);
        assert!(d.width >= a.width);
        let mono = TextStyle {
            font: FontStyle::new("monospace", 16.0),
            ..style
        };
        let e = m.measure("Hello", &mono, None);
        assert!(e.width > a.width);
    }

    #[test]
    fn word_wrap_respects_width_and_preserves_words() {
        let m = ApproximateTextMeasurer::new();
        let style = TextStyle {
            wrap: TextWrap::WordWrap,
            ..TextStyle::default()
        };
        let input = TextLayoutInput::new("alpha beta gamma delta", style).with_width(120.0);
        let layout = m.layout(&input);
        assert!(layout.lines.len() >= 2);
        for line in &layout.lines {
            assert!(line.width <= 120.0 + 1e-3, "line too wide: {line:?}");
        }
        assert_eq!(layout.joined_text().replace('\n', " "), "alpha beta gamma delta");
        assert_eq!(
            layout.height,
            layout.lines.len() as f32 * layout.lines[0].height
        );
    }

    #[test]
    fn wrap_anywhere_breaks_long_word() {
        let m = ApproximateTextMeasurer::new();
        let style = TextStyle {
            wrap: TextWrap::WrapAnywhere,
            ..TextStyle::default()
        };
        let input = TextLayoutInput::new("abcdefghijklmnop", style).with_width(30.0);
        let layout = m.layout(&input);
        assert!(layout.lines.len() > 1);
        for line in &layout.lines {
            assert!(line.width <= 30.0 + 1e-3);
        }
        assert_eq!(layout.joined_text().replace('\n', ""), "abcdefghijklmnop");
    }

    #[test]
    fn elide_modes_fit_available_width() {
        let m = ApproximateTextMeasurer::new();
        let mut style = TextStyle::default();
        style.elide = TextElide::ElideRight;
        let layout = m.layout(&TextLayoutInput::new("A very long sentence", style.clone()).with_width(80.0));
        assert_eq!(layout.lines.len(), 1);
        assert!(layout.lines[0].elided);
        assert!(layout.lines[0].text.ends_with('…'));
        assert!(layout.lines[0].width <= 80.0 + 1e-3);

        style.elide = TextElide::ElideLeft;
        let layout = m.layout(&TextLayoutInput::new("A very long sentence", style.clone()).with_width(80.0));
        assert!(layout.lines[0].text.starts_with('…'));
        assert!(layout.lines[0].width <= 80.0 + 1e-3);

        style.elide = TextElide::ElideMiddle;
        let layout = m.layout(&TextLayoutInput::new("A very long sentence", style).with_width(80.0));
        assert!(layout.lines[0].text.contains('…'));
        assert!(layout.lines[0].width <= 80.0 + 1e-3);
        assert!(layout.lines[0].text.starts_with('A'));
        assert!(layout.lines[0].text.ends_with('e'));
    }

    #[test]
    fn alignment_offsets_lines() {
        let m = ApproximateTextMeasurer::new();
        let style = TextStyle {
            horizontal_alignment: TextAlign::Center,
            vertical_alignment: TextVAlign::Middle,
            ..TextStyle::default()
        };
        let input = TextLayoutInput::new("hi", style).with_size(200.0, 100.0);
        let layout = m.layout(&input);
        let line = &layout.lines[0];
        assert!((line.x - (200.0 - line.width) * 0.5).abs() < 1e-3);
        assert!(line.y > 0.0);
    }

    #[test]
    fn height_constraint_truncates_and_elides_last_line() {
        let m = ApproximateTextMeasurer::new();
        let style = TextStyle {
            wrap: TextWrap::WordWrap,
            elide: TextElide::ElideRight,
            ..TextStyle::default()
        };
        let layout = m.layout(
            &TextLayoutInput::new("one two three four five six seven eight", style)
                .with_width(120.0)
                .with_height(45.0),
        );
        assert!(layout.lines.len() <= 3);
        assert!(layout.height <= 45.0 + 1e-3);
        assert!(layout.lines.last().unwrap().text.ends_with('…'));
    }

    #[test]
    fn callback_measurer_uses_custom_widths() {
        let metrics = FontMetrics {
            ascent: 10.0,
            descent: 4.0,
            line_height: 14.0,
        };
        let custom = CallbackMeasurer::new(metrics, |text: &str, _font: &FontStyle| {
            text.chars().count() as f32 * 10.0
        });
        let m = custom.measure("abc", &TextStyle::default(), None);
        assert_eq!(m.width, 30.0);
        assert_eq!(m.height, 14.0);
        assert_eq!(m.baseline, 10.0);
        let layout = custom.layout(&TextLayoutInput::new("ab", TextStyle::default()));
        assert_eq!(layout.lines[0].width, 20.0);
    }
}
