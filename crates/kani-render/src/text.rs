// SPDX-License-Identifier: AGPL-3.0-only
//! Text shaping, font metrics, glyph rasterization and atlas caching via
//! `swash` + `fontdb`.
//!
//! Text is rasterized to 8-bit alpha masks. Fractional pen positions are
//! quantized to quarter-pixel bins and passed to swash as subpixel offsets so
//! glyphs stay crisp while moving smoothly; the cache key includes the
//! quantized subpixel offset. Each glyph is stored in [`GlyphCache`] and can
//! be packed into a [`GlyphAtlas`] (RGBA8, white RGB with coverage in alpha)
//! that the wgpu renderer uploads as a texture.
//!
//! Limits: shaping uses a single resolved font per text node (no per-script
//! fallback chain), and complex scripts use swash's default script inference;
//! Latin text is shaped with full kerning/ligatures from the selected face.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

/// Horizontal text alignment inside the node's box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HorizontalAlignment {
    #[default]
    Left,
    Center,
    Right,
}

/// Vertical text alignment inside the node's box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VerticalAlignment {
    #[default]
    Top,
    Center,
    Bottom,
}

/// QML `Text.wrapMode` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextWrapMode {
    #[default]
    NoWrap,
    WordWrap,
    WrapAnywhere,
    Wrap,
}

/// QML `Text.elide` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextElideMode {
    #[default]
    None,
    ElideLeft,
    ElideRight,
    ElideMiddle,
}

/// Text style of a [`crate::scene::NodeKind::Text`] node.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    /// Font family name, or a generic family (`sans-serif`, `serif`,
    /// `monospace`). Case-insensitive.
    pub font_family: String,
    /// Size in pixels (em size).
    pub font_size: f32,
    /// CSS-style numeric weight (100..=900).
    pub weight: u16,
    pub italic: bool,
    /// Extra advance added after every glyph, in pixels.
    pub letter_spacing: f32,
    /// Optional explicit line height in pixels; defaults to the font's
    /// `ascent + descent + leading`.
    pub line_height: Option<f32>,
    /// Quantize glyph pen positions to quarter pixels for subpixel-crisp
    /// glyph rasterization.
    pub subpixel: bool,
    pub horizontal_alignment: HorizontalAlignment,
    pub vertical_alignment: VerticalAlignment,
    pub wrap_mode: TextWrapMode,
    pub elide: TextElideMode,
    /// Maximum number of lines kept after wrapping; `None` means unlimited.
    pub max_lines: Option<usize>,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_family: "sans-serif".to_string(),
            font_size: 16.0,
            weight: 400,
            italic: false,
            letter_spacing: 0.0,
            line_height: None,
            subpixel: true,
            horizontal_alignment: HorizontalAlignment::Left,
            vertical_alignment: VerticalAlignment::Top,
            wrap_mode: TextWrapMode::NoWrap,
            elide: TextElideMode::None,
            max_lines: None,
        }
    }
}

impl TextStyle {
    pub fn new(size: f32) -> Self {
        Self {
            font_size: size,
            ..Self::default()
        }
    }

    pub fn family(mut self, family: impl Into<String>) -> Self {
        self.font_family = family.into();
        self
    }

    pub fn weight(mut self, weight: u16) -> Self {
        self.weight = weight;
        self
    }

    pub fn italic(mut self, italic: bool) -> Self {
        self.italic = italic;
        self
    }

    pub fn letter_spacing(mut self, spacing: f32) -> Self {
        self.letter_spacing = spacing;
        self
    }

    pub fn line_height(mut self, height: f32) -> Self {
        self.line_height = Some(height);
        self
    }

    pub fn align(mut self, horizontal: HorizontalAlignment, vertical: VerticalAlignment) -> Self {
        self.horizontal_alignment = horizontal;
        self.vertical_alignment = vertical;
        self
    }

    pub fn wrap(mut self, mode: TextWrapMode) -> Self {
        self.wrap_mode = mode;
        self
    }

    pub fn elide(mut self, mode: TextElideMode) -> Self {
        self.elide = mode;
        self
    }
}

/// Scaled font metrics in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub leading: f32,
    /// Default line height (`ascent + descent + leading`).
    pub line_height: f32,
    pub units_per_em: u16,
}

impl FontMetrics {
    /// Reasonable fallback metrics when no font is available: 80 % ascent,
    /// 20 % descent.
    pub fn fallback(size: f32) -> Self {
        let ascent = size * 0.8;
        let descent = size * 0.2;
        Self {
            ascent,
            descent,
            leading: 0.0,
            line_height: ascent + descent,
            units_per_em: 1000,
        }
    }
}

/// A positioned glyph produced by shaping. `x` and `y` are relative to the
/// text origin; `y` is the baseline of the glyph's line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PositionedGlyph {
    pub glyph_id: u16,
    pub x: f32,
    pub y: f32,
    pub advance: f32,
    pub cluster: u32,
    pub font: fontdb::ID,
}

/// Result of shaping a text string.
#[derive(Clone, Debug, Default)]
pub struct TextLayout {
    pub width: f32,
    pub height: f32,
    pub lines: usize,
    /// Width of each shaped line, used by alignment.
    pub line_widths: Vec<f32>,
    /// Effective line height in pixels.
    pub line_height: f32,
    pub glyphs: Vec<PositionedGlyph>,
    pub metrics: Option<FontMetrics>,
    pub font: Option<fontdb::ID>,
}

/// Font database + bounded resolution cache.
///
/// The font database is reference-counted so multiple renderers/windows can
/// share the parsed system-font metadata without re-scanning and re-parsing
/// every install font. Registering new in-memory font bytes uses copy-on-write
/// (`Arc::make_mut`) so one window's private faces never leak into another.
pub struct FontStore {
    db: Arc<fontdb::Database>,
    resolve_cache: HashMap<(String, u16, bool), Option<fontdb::ID>>,
    resolve_order: VecDeque<(String, u16, bool)>,
    resolve_limit: usize,
    resolve_evictions: u64,
    resolve_hits: u64,
    resolve_misses: u64,
}

/// Default maximum number of entries in the font-resolution cache.
pub const DEFAULT_FONT_RESOLVE_CACHE: usize = 256;

impl Default for FontStore {
    fn default() -> Self {
        Self::new()
    }
}

impl FontStore {
    /// Creates a store populated with system fonts.
    pub fn new() -> Self {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        Self {
            db: Arc::new(db),
            resolve_cache: HashMap::new(),
            resolve_order: VecDeque::new(),
            resolve_limit: DEFAULT_FONT_RESOLVE_CACHE,
            resolve_evictions: 0,
            resolve_hits: 0,
            resolve_misses: 0,
        }
    }

    /// Creates an empty store; register fonts with [`FontStore::register_font_data`].
    pub fn empty() -> Self {
        Self {
            db: Arc::new(fontdb::Database::new()),
            resolve_cache: HashMap::new(),
            resolve_order: VecDeque::new(),
            resolve_limit: DEFAULT_FONT_RESOLVE_CACHE,
            resolve_evictions: 0,
            resolve_hits: 0,
            resolve_misses: 0,
        }
    }

    /// Creates a store that shares this store's font database and starts with
    /// an empty resolution cache. Both stores can still register private fonts
    /// independently because registration is copy-on-write.
    pub fn shared(&self) -> Self {
        Self {
            db: Arc::clone(&self.db),
            resolve_cache: HashMap::new(),
            resolve_order: VecDeque::new(),
            resolve_limit: DEFAULT_FONT_RESOLVE_CACHE,
            resolve_evictions: 0,
            resolve_hits: 0,
            resolve_misses: 0,
        }
    }

    /// Returns true when both stores currently point at the same font
    /// database allocation (before any copy-on-write registration).
    pub fn shares_database_with(&self, other: &FontStore) -> bool {
        Arc::ptr_eq(&self.db, &other.db)
    }

    /// Registers an in-memory font and returns the first face id.
    pub fn register_font_data(&mut self, data: Vec<u8>) -> Option<fontdb::ID> {
        let source = fontdb::Source::Binary(Arc::new(data));
        let ids = Arc::make_mut(&mut self.db).load_font_source(source);
        self.clear_resolve_cache();
        ids.into_iter().next()
    }

    pub fn face_count(&self) -> usize {
        self.db.len()
    }

    pub fn is_empty(&self) -> bool {
        self.db.is_empty()
    }

    pub fn resolve_hits(&self) -> u64 {
        self.resolve_hits
    }

    pub fn resolve_misses(&self) -> u64 {
        self.resolve_misses
    }

    /// Number of entries currently cached by [`FontStore::resolve_face`].
    pub fn resolve_cache_len(&self) -> usize {
        self.resolve_cache.len()
    }

    /// Cumulative resolution cache evictions.
    pub fn resolve_cache_evictions(&self) -> u64 {
        self.resolve_evictions
    }

    /// Maximum number of cached style resolutions (bounded against large CJK
    /// style matrices). At least 1.
    pub fn resolve_cache_limit(&self) -> usize {
        self.resolve_limit
    }

    pub fn set_resolve_cache_limit(&mut self, limit: usize) {
        self.resolve_limit = limit.max(1);
        self.trim_resolve_cache();
    }

    /// Drops all cached style -> face resolutions.
    pub fn clear_resolve_cache(&mut self) {
        self.resolve_cache.clear();
        self.resolve_order.clear();
    }

    fn trim_resolve_cache(&mut self) {
        while self.resolve_cache.len() > self.resolve_limit {
            let Some(old) = self.resolve_order.pop_front() else {
                break;
            };
            if self.resolve_cache.remove(&old).is_some() {
                self.resolve_evictions += 1;
            }
        }
    }

    /// Resolves a style to a face id, caching the result.
    pub fn resolve_face(&mut self, style: &TextStyle) -> Option<fontdb::ID> {
        let key = (
            style.font_family.to_ascii_lowercase(),
            style.weight,
            style.italic,
        );
        if let Some(cached) = self.resolve_cache.get(&key) {
            self.resolve_hits += 1;
            if let Some(pos) = self.resolve_order.iter().position(|k| k == &key) {
                if let Some(k) = self.resolve_order.remove(pos) {
                    self.resolve_order.push_back(k);
                }
            }
            return *cached;
        }
        self.resolve_misses += 1;
        let family = match key.0.as_str() {
            "" | "sans-serif" | "system-ui" => fontdb::Family::SansSerif,
            "serif" => fontdb::Family::Serif,
            "monospace" | "mono" => fontdb::Family::Monospace,
            "cursive" => fontdb::Family::Cursive,
            "fantasy" => fontdb::Family::Fantasy,
            _ => fontdb::Family::Name(style.font_family.as_str()),
        };
        let query = fontdb::Query {
            families: &[family],
            weight: fontdb::Weight(style.weight),
            stretch: fontdb::Stretch::Normal,
            style: if style.italic {
                fontdb::Style::Italic
            } else {
                fontdb::Style::Normal
            },
        };
        let mut id = self.db.query(&query);
        // If the requested family is missing, fall back to any face.
        if id.is_none() && !matches!(family, fontdb::Family::SansSerif) {
            let fallback = fontdb::Query {
                families: &[fontdb::Family::SansSerif],
                weight: fontdb::Weight(style.weight),
                stretch: fontdb::Stretch::Normal,
                style: if style.italic {
                    fontdb::Style::Italic
                } else {
                    fontdb::Style::Normal
                },
            };
            id = self.db.query(&fallback).or_else(|| self.db.faces().next().map(|f| f.id));
        }
        if id.is_none() {
            id = self.db.faces().next().map(|f| f.id);
        }
        if !self.resolve_cache.contains_key(&key) {
            while self.resolve_cache.len() >= self.resolve_limit {
                let Some(old) = self.resolve_order.pop_front() else {
                    break;
                };
                if self.resolve_cache.remove(&old).is_some() {
                    self.resolve_evictions += 1;
                }
            }
            self.resolve_order.push_back(key.clone());
        }
        self.resolve_cache.insert(key, id);
        id
    }

    /// Metrics of a face scaled to `size` pixels.
    pub fn metrics(&self, face: fontdb::ID, size: f32) -> Option<FontMetrics> {
        self.db.with_face_data(face, |data, index| {
            let font = swash::FontRef::from_index(data, index as usize)?;
            let m = font.metrics(&[]);
            let scale = if m.units_per_em != 0 {
                size / m.units_per_em as f32
            } else {
                1.0
            };
            let ascent = m.ascent * scale;
            let descent = m.descent * scale;
            let leading = m.leading * scale;
            Some(FontMetrics {
                ascent,
                descent,
                leading,
                line_height: ascent + descent + leading,
                units_per_em: m.units_per_em,
            })
        })?
    }

    /// Measures `text` with `style`, returning `(width, height)` in pixels.
    /// Returns `(0.0, 0.0)` for empty text.
    pub fn measure(&mut self, style: &TextStyle, text: &str) -> (f32, f32) {
        if text.is_empty() {
            return (0.0, 0.0);
        }
        let layout = self.layout(style, text);
        (layout.width, layout.height)
    }

    /// Shapes `text` into positioned glyphs.
    pub fn layout(&mut self, style: &TextStyle, text: &str) -> TextLayout {
        self.layout_with_options(style, text, None, None)
    }

    /// Shapes `text` with optional width constraint (wrap/elide) and maximum
    /// line count. When `max_width` is `None`, explicit newlines only.
    pub fn layout_with_options(
        &mut self,
        style: &TextStyle,
        text: &str,
        max_width: Option<f32>,
        max_lines: Option<usize>,
    ) -> TextLayout {
        let size = style.font_size.max(0.0);
        let lines = prepare_lines(self, style, text, max_width, max_lines);
        let line_count = lines.len().max(1);
        let Some(face) = self.resolve_face(style) else {
            let metrics = FontMetrics::fallback(size);
            let line_height = style.line_height.unwrap_or(metrics.line_height);
            return TextLayout {
                width: 0.0,
                height: if text.is_empty() {
                    0.0
                } else {
                    metrics.ascent.max(0.0)
                        + (line_count - 1) as f32 * line_height
                        + metrics.descent
                },
                lines: line_count,
                line_widths: Vec::new(),
                line_height,
                glyphs: Vec::new(),
                metrics: Some(metrics),
                font: None,
            };
        };
        let metrics = self.metrics(face, size).unwrap_or_else(|| FontMetrics::fallback(size));
        let line_height = style.line_height.unwrap_or(metrics.line_height).max(0.0);
        let mut glyphs = Vec::new();
        let mut line_widths = Vec::with_capacity(lines.len());
        let mut max_line_width = 0.0f32;
        for (line_index, line) in lines.iter().enumerate() {
            let baseline = metrics.ascent + line_index as f32 * line_height;
            let mut pen_x = 0.0f32;
            self.db.with_face_data(face, |data, index| {
                let Some(font) = swash::FontRef::from_index(data, index as usize) else {
                    return;
                };
                let mut ctx = swash::shape::ShapeContext::new();
                let mut shaper = ctx
                    .builder(font)
                    .script(swash::text::Script::Latin)
                    .direction(swash::shape::Direction::LeftToRight)
                    .size(size)
                    .build();
                shaper.add_str(line);
                shaper.shape_with(|cluster| {
                    let cluster_start = cluster.source.start;
                    for g in cluster.glyphs {
                        let gx = pen_x + g.x;
                        glyphs.push(PositionedGlyph {
                            glyph_id: g.id,
                            x: gx,
                            y: baseline + g.y,
                            advance: g.advance,
                            cluster: cluster_start,
                            font: face,
                        });
                        pen_x += g.advance + style.letter_spacing;
                    }
                });
            });
            line_widths.push(pen_x);
            max_line_width = max_line_width.max(pen_x);
        }
        TextLayout {
            width: max_line_width,
            height: metrics.ascent + (line_count.max(1) - 1) as f32 * line_height + metrics.descent,
            lines: line_count,
            line_widths,
            line_height,
            glyphs,
            metrics: Some(metrics),
            font: Some(face),
        }
    }

    /// Width of a single line with `style`, shaping without caching glyphs.
    fn measure_line(&self, face: fontdb::ID, style: &TextStyle, line: &str) -> f32 {
        let size = style.font_size.max(0.0);
        if line.is_empty() {
            return 0.0;
        }
        self.db
            .with_face_data(face, |data, index| {
                let Some(font) = swash::FontRef::from_index(data, index as usize) else {
                    return 0.0;
                };
                let mut ctx = swash::shape::ShapeContext::new();
                let mut shaper = ctx
                    .builder(font)
                    .script(swash::text::Script::Latin)
                    .direction(swash::shape::Direction::LeftToRight)
                    .size(size)
                    .build();
                shaper.add_str(line);
                let mut width = 0.0f32;
                shaper.shape_with(|cluster| {
                    for g in cluster.glyphs {
                        width += g.advance + style.letter_spacing;
                    }
                });
                width
            })
            .unwrap_or(0.0)
    }

    /// Runs `f` with the raw swash font data for `face`.
    pub fn with_font<T>(
        &self,
        face: fontdb::ID,
        f: impl FnOnce(swash::FontRef<'_>) -> T,
    ) -> Option<T> {
        self.db.with_face_data(face, |data, index| {
            swash::FontRef::from_index(data, index as usize).map(f)
        })?
    }
}

fn prepare_lines(
    store: &mut FontStore,
    style: &TextStyle,
    text: &str,
    max_width: Option<f32>,
    max_lines: Option<usize>,
) -> Vec<String> {
    if text.is_empty() {
        return vec![String::new()];
    }
    let width_limit = max_width.filter(|w| *w > 0.0);
    let mut lines: Vec<String> = Vec::new();
    for paragraph in text.split('\n') {
        if width_limit.is_none() || style.wrap_mode == TextWrapMode::NoWrap {
            lines.push(paragraph.to_string());
            continue;
        }
        let max_w = width_limit.unwrap();
        let Some(face) = store.resolve_face(style) else {
            lines.push(paragraph.to_string());
            continue;
        };
        match style.wrap_mode {
            TextWrapMode::WrapAnywhere | TextWrapMode::Wrap => {
                let mut current = String::new();
                for ch in paragraph.chars() {
                    let mut candidate = current.clone();
                    candidate.push(ch);
                    let w = store.measure_line(face, style, &candidate);
                    if w > max_w && !current.is_empty() {
                        lines.push(std::mem::take(&mut current));
                        current.push(ch);
                    } else {
                        current = candidate;
                    }
                }
                lines.push(current);
            }
            TextWrapMode::WordWrap => {
                let mut current = String::new();
                for word in paragraph.split(' ') {
                    if word.is_empty() {
                        if !current.is_empty() {
                            current.push(' ');
                        }
                        continue;
                    }
                    let candidate = if current.is_empty() {
                        word.to_string()
                    } else {
                        format!("{current} {word}")
                    };
                    if store.measure_line(face, style, &candidate) <= max_w {
                        current = candidate;
                    } else if current.is_empty() {
                        let mut chunk = String::new();
                        for ch in word.chars() {
                            let mut next = chunk.clone();
                            next.push(ch);
                            if store.measure_line(face, style, &next) > max_w
                                && !chunk.is_empty()
                            {
                                lines.push(std::mem::take(&mut chunk));
                            }
                            chunk.push(ch);
                        }
                        current = chunk;
                    } else {
                        lines.push(std::mem::take(&mut current));
                        current = word.to_string();
                    }
                }
                lines.push(current);
            }
            TextWrapMode::NoWrap => lines.push(paragraph.to_string()),
        }
    }
    let mut truncated = false;
    if let Some(max_lines) = max_lines {
        if max_lines > 0 && lines.len() > max_lines {
            lines.truncate(max_lines);
            truncated = true;
        }
    }
    if style.elide != TextElideMode::None {
        if let Some(max_w) = width_limit {
            if let Some(face) = store.resolve_face(style) {
                let last_index = lines.len().saturating_sub(1);
                for (index, line) in lines.iter_mut().enumerate() {
                    let over_limit = store.measure_line(face, style, line) > max_w;
                    let needs_tail_elide = truncated && index == last_index;
                    if over_limit || needs_tail_elide {
                        *line = elide_line(store, face, style, line, max_w, style.elide);
                    }
                }
            }
        }
    }
    lines
}

fn elide_line(
    store: &FontStore,
    face: fontdb::ID,
    style: &TextStyle,
    line: &str,
    max_w: f32,
    mode: TextElideMode,
) -> String {
    const ELLIPSIS: char = '\u{2026}';
    let fits = |text: &str| store.measure_line(face, style, text) <= max_w;
    let mut candidate = format!("{line}{ELLIPSIS}");
    if fits(&candidate) {
        return candidate;
    }
    let mut chars: Vec<char> = line.chars().collect();
    // If even the ellipsis alone does not fit, return an empty string.
    if !fits(&ELLIPSIS.to_string()) {
        return String::new();
    }
    while !chars.is_empty() {
        match mode {
            TextElideMode::ElideLeft => {
                chars.remove(0);
            }
            TextElideMode::ElideRight => {
                chars.pop();
            }
            TextElideMode::ElideMiddle => {
                if chars.len() > 1 {
                    chars.remove(chars.len() / 2);
                } else {
                    chars.clear();
                }
            }
            TextElideMode::None => break,
        }
        let text: String = chars.iter().collect();
        candidate = match mode {
            TextElideMode::ElideLeft => format!("{ELLIPSIS}{text}"),
            TextElideMode::ElideMiddle => {
                let mid = text.chars().count() / 2;
                let left: String = text.chars().take(mid).collect();
                let right: String = text.chars().skip(mid).collect();
                format!("{left}{ELLIPSIS}{right}")
            }
            _ => format!("{text}{ELLIPSIS}"),
        };
        if fits(&candidate) {
            return candidate;
        }
    }
    ELLIPSIS.to_string()
}

/// Rasterized glyph mask. `left`/`top` are swash placement offsets relative
/// to the pen origin on the baseline (`top` is positive above the baseline).
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphBitmap {
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub advance: f32,
    /// Coverage values, `width * height` bytes, row-major.
    pub alpha: Vec<u8>,
}

impl GlyphBitmap {
    /// Heap bytes held by the coverage mask.
    pub fn byte_len(&self) -> usize {
        self.alpha.len()
    }

    pub fn pixel(&self, x: u32, y: u32) -> u8 {
        if x < self.width && y < self.height {
            self.alpha[(y * self.width + x) as usize]
        } else {
            0
        }
    }
}

/// Cache key for rasterized glyphs. Sizes are quantized to 1/64 px and
/// fractional offsets to quarter-pixel bins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphCacheKey {
    pub font: fontdb::ID,
    pub glyph_id: u16,
    pub size_q: u32,
    pub subpixel_x: u8,
    pub subpixel_y: u8,
}

impl GlyphCacheKey {
    pub fn new(font: fontdb::ID, glyph_id: u16, size: f32, subpixel_x: u8, subpixel_y: u8) -> Self {
        Self {
            font,
            glyph_id,
            size_q: (size.max(0.0) * 64.0).round() as u32,
            subpixel_x: subpixel_x % 4,
            subpixel_y: subpixel_y % 4,
        }
    }

    pub fn size(&self) -> f32 {
        self.size_q as f32 / 64.0
    }

    /// Fractional offset represented by the subpixel bin (0, 0.25, 0.5, 0.75).
    pub fn subpixel_offset(&self) -> [f32; 2] {
        [
            self.subpixel_x as f32 / 4.0,
            self.subpixel_y as f32 / 4.0,
        ]
    }
}

/// Rasterizes a glyph into an alpha mask using swash.
pub fn rasterize_glyph(
    fonts: &FontStore,
    face: fontdb::ID,
    glyph_id: u16,
    size: f32,
    subpixel_offset: [f32; 2],
    advance: f32,
) -> Option<GlyphBitmap> {
    let mut scale_ctx = swash::scale::ScaleContext::new();
    fonts.with_font(face, |font| {
        let mut scaler = scale_ctx
            .builder(font)
            .hint(true)
            .size(size)
            .build();
        let mut render = swash::scale::Render::new(&[swash::scale::Source::Outline]);
        render.format(swash::zeno::Format::Alpha);
        render.offset(swash::zeno::Vector::new(
            subpixel_offset[0],
            subpixel_offset[1],
        ));
        let mut image = swash::scale::image::Image::new();
        if !render.render_into(&mut scaler, glyph_id, &mut image) {
            return None;
        }
        let width = image.placement.width;
        let height = image.placement.height;
        let mut alpha = match image.content {
            swash::scale::image::Content::Mask => image.data,
            swash::scale::image::Content::SubpixelMask
            | swash::scale::image::Content::Color => {
                // Average RGBA down to coverage for non-alpha formats.
                image
                    .data
                    .chunks_exact(4)
                    .map(|px| ((px[0] as u16 + px[1] as u16 + px[2] as u16) / 3) as u8)
                    .collect()
            }
        };
        alpha.resize((width * height) as usize, 0);
        Some(GlyphBitmap {
            width,
            height,
            left: image.placement.left,
            top: image.placement.top,
            advance,
            alpha,
        })
    })?
}

/// CPU glyph bitmap cache with hit/miss counters, an entry limit and a byte
/// budget. Eviction is least-recently-used.
pub struct GlyphCache {
    entries: HashMap<GlyphCacheKey, Arc<GlyphBitmap>>,
    order: VecDeque<GlyphCacheKey>,
    max_entries: usize,
    max_bytes: usize,
    bytes: usize,
    peak_bytes: usize,
    hits: u64,
    misses: u64,
    evictions: u64,
}

/// Default CPU glyph bitmap cache byte budget (16 MiB).
pub const DEFAULT_GLYPH_CACHE_BYTES: usize = 16 * 1024 * 1024;

impl Default for GlyphCache {
    fn default() -> Self {
        Self::new(4096)
    }
}

impl GlyphCache {
    pub fn new(max_entries: usize) -> Self {
        Self::with_budget(max_entries, DEFAULT_GLYPH_CACHE_BYTES)
    }

    /// Creates a cache bounded by both entry count and RGBA/mask byte budget.
    pub fn with_budget(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            max_entries: max_entries.max(1),
            max_bytes,
            bytes: 0,
            peak_bytes: 0,
            hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn hits(&self) -> u64 {
        self.hits
    }

    pub fn misses(&self) -> u64 {
        self.misses
    }

    pub fn max_entries(&self) -> usize {
        self.max_entries
    }

    pub fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// Current heap bytes held by cached glyph bitmaps.
    pub fn cached_bytes(&self) -> usize {
        self.bytes
    }

    pub fn peak_bytes(&self) -> usize {
        self.peak_bytes
    }

    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    /// Reconfigures the entry and byte limits, evicting LRU entries as needed.
    pub fn set_budget(&mut self, max_entries: usize, max_bytes: usize) {
        self.max_entries = max_entries.max(1);
        self.max_bytes = max_bytes;
        self.evict_to_fit(0);
    }

    pub fn get(&mut self, key: &GlyphCacheKey) -> Option<Arc<GlyphBitmap>> {
        if let Some(bitmap) = self.entries.get(key) {
            self.hits += 1;
            if let Some(pos) = self.order.iter().position(|k| k == key) {
                if let Some(k) = self.order.remove(pos) {
                    self.order.push_back(k);
                }
            }
            Some(bitmap.clone())
        } else {
            None
        }
    }

    /// Returns a cached bitmap or rasterizes it with `rasterize`. Misses are
    /// counted even when rasterization fails.
    pub fn get_or_insert_with(
        &mut self,
        key: GlyphCacheKey,
        rasterize: impl FnOnce() -> Option<GlyphBitmap>,
    ) -> Option<Arc<GlyphBitmap>> {
        if let Some(bitmap) = self.get(&key) {
            return Some(bitmap);
        }
        self.misses += 1;
        let bitmap = Arc::new(rasterize()?);
        self.insert_arc(key, bitmap.clone());
        Some(bitmap)
    }

    /// Inserts a pre-rasterized bitmap, evicting LRU entries to respect both
    /// budgets. Returns whether the bitmap was cached; oversized bitmaps are
    /// returned to the caller but not retained.
    pub fn insert(&mut self, key: GlyphCacheKey, bitmap: GlyphBitmap) -> (Arc<GlyphBitmap>, bool) {
        let bitmap = Arc::new(bitmap);
        let cached = self.insert_arc(key, bitmap.clone());
        (bitmap, cached)
    }

    fn insert_arc(&mut self, key: GlyphCacheKey, bitmap: Arc<GlyphBitmap>) -> bool {
        if let Some(prev) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(prev.byte_len());
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
        }
        let size = bitmap.byte_len();
        if size > self.max_bytes {
            return false;
        }
        self.evict_to_fit(size);
        self.bytes += size;
        self.peak_bytes = self.peak_bytes.max(self.bytes);
        self.order.push_back(key);
        self.entries.insert(key, bitmap);
        true
    }

    fn evict_to_fit(&mut self, incoming: usize) {
        while !self.entries.is_empty()
            && (self.entries.len() >= self.max_entries || self.bytes + incoming > self.max_bytes)
        {
            let Some(victim) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&victim) {
                self.bytes = self.bytes.saturating_sub(removed.byte_len());
                self.evictions += 1;
            }
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }
}

/// Packed glyph atlas (RGBA8: RGB = 255, A = coverage).
///
/// The atlas is a single shelf-packed page with a hard pixel-byte budget
/// (`width * height * 4 <= max_bytes`). When a glyph cannot fit the caller can
/// use [`GlyphAtlas::insert_with_reclaim`] to reset the page and retry, or
/// call [`GlyphAtlas::reclaim_memory`] to drop the CPU pixel allocation.
pub struct GlyphAtlas {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    entries: HashMap<GlyphCacheKey, AtlasRegion>,
    shelf_x: u32,
    shelf_y: u32,
    shelf_h: u32,
    dirty: bool,
    max_bytes: usize,
    peak_bytes: usize,
    evictions: u64,
    clears: u64,
}

/// Placement of a glyph inside the atlas plus texture coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtlasRegion {
    /// UV rectangle `[u0, v0, u1, v1]` in `0.0..=1.0`.
    pub uv: [f32; 4],
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Default glyph atlas pixel budget (2048 x 2048 RGBA8 = 16 MiB).
pub const DEFAULT_GLYPH_ATLAS_BYTES: usize = 2048 * 2048 * 4;

impl GlyphAtlas {
    pub fn new(width: u32, height: u32) -> Self {
        Self::with_budget(width, height, DEFAULT_GLYPH_ATLAS_BYTES.max(
            (width.max(1) as usize) * (height.max(1) as usize) * 4,
        ))
    }

    /// Creates an atlas whose pixel allocation is bounded by `max_bytes`.
    /// Dimensions are clamped down (keeping at least 1x1) so the allocation
    /// never exceeds the byte budget.
    pub fn with_budget(width: u32, height: u32, max_bytes: usize) -> Self {
        let max_bytes = max_bytes.max(4);
        let mut w = width.max(1);
        let mut h = height.max(1);
        while (w as usize) * (h as usize) * 4 > max_bytes {
            if w >= h && w > 1 {
                w /= 2;
            } else if h > 1 {
                h /= 2;
            } else {
                break;
            }
        }
        // CPU pixel storage is allocated lazily on the first inserted glyph.
        // Windows with no text never pay the 16 MiB default atlas allocation,
        // and multiple renderers on a shared GPU device avoid duplicating it
        // until they actually paint text.
        Self {
            width: w,
            height: h,
            pixels: Vec::new(),
            entries: HashMap::new(),
            shelf_x: 0,
            shelf_y: 0,
            shelf_h: 0,
            dirty: false,
            max_bytes,
            peak_bytes: 0,
            evictions: 0,
            clears: 0,
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub fn entries(&self) -> usize {
        self.entries.len()
    }

    /// Number of atlas pages (currently always one shelf page).
    pub fn pages(&self) -> u32 {
        1
    }

    pub fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// Resident pixel bytes (0 after [`GlyphAtlas::reclaim_memory`] until the
    /// next insertion reallocates storage).
    pub fn bytes(&self) -> usize {
        self.pixels.len()
    }

    /// Peak resident pixel bytes requested by this atlas.
    pub fn peak_bytes(&self) -> usize {
        self.peak_bytes
    }

    /// Cumulative entries dropped by resets/reclaims.
    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    /// Cumulative page clears (including reclaims) since creation.
    pub fn clears(&self) -> u64 {
        self.clears
    }

    pub fn get(&self, key: &GlyphCacheKey) -> Option<AtlasRegion> {
        self.entries.get(key).copied()
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn mark_uploaded(&mut self) {
        self.dirty = false;
    }

    fn ensure_storage(&mut self) {
        let expected = (self.width as usize) * (self.height as usize) * 4;
        if self.pixels.len() != expected {
            // `vec![0; n]` uses zeroed/calloc allocation, so untouched pages
            // stay uncommitted until glyph rows are actually written.
            self.pixels = vec![0; expected];
            self.peak_bytes = self.peak_bytes.max(self.pixels.len());
            self.dirty = true;
        }
    }

    /// Clears all entries and pixels, keeping the pixel allocation, and marks
    /// the atlas dirty so the next frame re-uploads the zeroed texture.
    pub fn clear(&mut self) {
        if self.pixels.is_empty() {
            self.evict_all_entries();
            self.clears += 1;
            self.dirty = true;
            return;
        }
        self.pixels.fill(0);
        self.evict_all_entries();
        self.clears += 1;
        self.dirty = true;
    }

    /// Clears all entries and releases the CPU pixel allocation back to the
    /// allocator. The GPU texture is unaffected; the next insertion
    /// reallocates zeroed pixels and dirties the atlas.
    pub fn reclaim_memory(&mut self) {
        self.evict_all_entries();
        self.pixels = Vec::new();
        self.shelf_x = 0;
        self.shelf_y = 0;
        self.shelf_h = 0;
        self.dirty = false;
        self.clears += 1;
    }

    fn evict_all_entries(&mut self) {
        self.evictions += self.entries.len() as u64;
        self.entries.clear();
        self.shelf_x = 0;
        self.shelf_y = 0;
        self.shelf_h = 0;
    }

    /// Inserts a glyph, resetting the page once and retrying when full.
    /// Returns `None` if the glyph is still too large for the atlas.
    pub fn insert_with_reclaim(
        &mut self,
        key: GlyphCacheKey,
        bitmap: &GlyphBitmap,
    ) -> Option<AtlasRegion> {
        if let Some(region) = self.insert(key, bitmap) {
            return Some(region);
        }
        if self.entries.is_empty() && self.shelf_y == 0 && self.shelf_x == 0 {
            return None;
        }
        self.clear();
        self.insert(key, bitmap)
    }

    /// Inserts a glyph bitmap into the atlas. Returns `None` if it does not
    /// fit in the remaining space (caller may clear and retry or skip).
    pub fn insert(&mut self, key: GlyphCacheKey, bitmap: &GlyphBitmap) -> Option<AtlasRegion> {
        if let Some(region) = self.entries.get(&key) {
            return Some(*region);
        }
        let w = bitmap.width.max(1);
        let h = bitmap.height.max(1);
        if (self.width as usize) * (self.height as usize) * 4 > self.max_bytes {
            return None;
        }
        const PAD: u32 = 1;
        if w + PAD > self.width || h + PAD > self.height {
            return None;
        }
        if self.shelf_x + w + PAD > self.width {
            self.shelf_y += self.shelf_h;
            self.shelf_x = 0;
            self.shelf_h = 0;
        }
        if self.shelf_y + h + PAD > self.height {
            return None;
        }
        self.ensure_storage();
        let x = self.shelf_x;
        let y = self.shelf_y;
        // Copy coverage into RGBA pixels.
        for gy in 0..bitmap.height {
            for gx in 0..bitmap.width {
                let cov = bitmap.alpha[(gy * bitmap.width + gx) as usize];
                let px = x + gx;
                let py = y + gy;
                let idx = ((py * self.width + px) * 4) as usize;
                self.pixels[idx] = 255;
                self.pixels[idx + 1] = 255;
                self.pixels[idx + 2] = 255;
                self.pixels[idx + 3] = cov;
            }
        }
        self.shelf_x += w + PAD;
        self.shelf_h = self.shelf_h.max(h + PAD);
        self.dirty = true;
        let region = AtlasRegion {
            uv: [
                x as f32 / self.width as f32,
                y as f32 / self.height as f32,
                (x + w) as f32 / self.width as f32,
                (y + h) as f32 / self.height as f32,
            ],
            x,
            y,
            width: w,
            height: h,
        };
        self.entries.insert(key, region);
        Some(region)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::OnceLock;

    fn store() -> Option<FontStore> {
        let store = FontStore::new();
        if store.is_empty() {
            return None;
        }
        Some(store)
    }

    #[test]
    fn metrics_and_measure_scale_linearly() {
        let Some(mut store) = store() else {
            eprintln!("kani-render: no system fonts, skipping text metrics test");
            return;
        };
        let style16 = TextStyle::new(16.0);
        let style32 = TextStyle::new(32.0);
        let (w16, h16) = store.measure(&style16, "Hello");
        let (w32, h32) = store.measure(&style32, "Hello");
        assert!(w16 > 0.0 && h16 > 0.0, "measured {w16}x{h16}");
        // Twice the size should roughly double the metrics.
        assert!((w32 / w16 - 2.0).abs() < 0.25, "w16={w16} w32={w32}");
        assert!((h32 / h16 - 2.0).abs() < 0.25, "h16={h16} h32={h32}");
        assert_eq!(store.measure(&style16, ""), (0.0, 0.0));
    }

    #[test]
    fn layout_handles_newlines_and_letter_spacing() {
        let Some(mut store) = store() else {
            eprintln!("kani-render: no system fonts, skipping text layout test");
            return;
        };
        let style = TextStyle::new(18.0);
        let one = store.layout(&style, "abc");
        let multi = store.layout(&style, "abc\ndefgh");
        assert_eq!(one.lines, 1);
        assert_eq!(multi.lines, 2);
        assert!(multi.height > one.height);
        assert!(multi.width > one.width);
        assert!(!one.glyphs.is_empty());
        // Newline glyphs are not present; second line baseline is lower.
        assert!(one.glyphs[0].x < multi.glyphs[one.glyphs.len() - 1].x);
        let mut spaced = style.clone();
        spaced.letter_spacing = 10.0;
        let s = store.layout(&spaced, "abc");
        assert!(s.width > one.width + 15.0, "{} vs {}", s.width, one.width);
    }

    #[test]
    fn font_resolution_cache_counts_hits() {
        let Some(mut store) = store() else {
            eprintln!("kani-render: no system fonts, skipping font cache test");
            return;
        };
        let style = TextStyle::new(14.0);
        let a = store.resolve_face(&style);
        let b = store.resolve_face(&style);
        assert_eq!(a, b);
        assert_eq!(store.resolve_hits(), 1);
        assert_eq!(store.resolve_misses(), 1);
    }

    #[test]
    fn glyph_rasterization_and_cache() {
        let Some(mut store) = store() else {
            eprintln!("kani-render: no system fonts, skipping glyph rasterization test");
            return;
        };
        let style = TextStyle::new(24.0);
        let layout = store.layout(&style, "Ag");
        assert!(layout.glyphs.len() >= 2);
        let g = layout.glyphs[0];
        let key = GlyphCacheKey::new(g.font, g.glyph_id, 24.0, 0, 0);
        let mut cache = GlyphCache::new(16);
        let bitmap = cache
            .get_or_insert_with(key, || {
                rasterize_glyph(&store, g.font, g.glyph_id, 24.0, [0.0, 0.0], g.advance)
            })
            .expect("rasterize glyph");
        assert!(bitmap.width > 0 && bitmap.height > 0);
        assert_eq!(bitmap.alpha.len(), (bitmap.width * bitmap.height) as usize);
        assert!(bitmap.alpha.iter().any(|&a| a > 0), "glyph mask is empty");
        // Second lookup is a cache hit.
        let again = cache.get_or_insert_with(key, || panic!("must not rasterize twice"));
        assert!(again.is_some());
        assert_eq!(cache.hits(), 1);
        assert_eq!(cache.misses(), 1);
        assert_eq!(cache.len(), 1);

        // Subpixel variants produce distinct keys.
        let k2 = GlyphCacheKey::new(g.font, g.glyph_id, 24.0, 1, 0);
        assert_ne!(key, k2);
    }

    #[test]
    fn glyph_atlas_packs_and_marks_dirty() {
        let mut atlas = GlyphAtlas::new(64, 64);
        let bitmap = GlyphBitmap {
            width: 8,
            height: 8,
            left: 0,
            top: 0,
            advance: 8.0,
            alpha: vec![200; 64],
        };
        let key = GlyphCacheKey {
            font: fontdb::ID::default(),
            glyph_id: 7,
            size_q: 16 * 64,
            subpixel_x: 0,
            subpixel_y: 0,
        };
        assert!(!atlas.is_dirty());
        let region = atlas.insert(key, &bitmap).unwrap();
        assert!(atlas.is_dirty());
        assert_eq!(region.width, 8);
        assert_eq!(atlas.get(&key), Some(region));
        assert_eq!(region.uv[0], 0.0);
        // Coverage copied into alpha with white RGB.
        let idx = ((region.y * atlas.width() + region.x) * 4) as usize;
        assert_eq!(&atlas.pixels()[idx..idx + 4], &[255, 255, 255, 200]);
        atlas.mark_uploaded();
        assert!(!atlas.is_dirty());
        // Second insert returns the cached region without dirtying.
        assert_eq!(atlas.insert(key, &bitmap), Some(region));
        assert!(!atlas.is_dirty());
        // Oversized glyph does not fit.
        let huge = GlyphBitmap {
            width: 100,
            height: 100,
            left: 0,
            top: 0,
            advance: 0.0,
            alpha: vec![0; 10000],
        };
        let key2 = GlyphCacheKey { glyph_id: 8, ..key };
        assert!(atlas.insert(key2, &huge).is_none());
    }

    #[test]
    fn wrap_and_elide_respect_constraints() {
        let Some(mut store) = store() else {
            eprintln!("kani-render: no system fonts, skipping wrap/elide test");
            return;
        };
        let style = TextStyle::new(14.0).wrap(TextWrapMode::WordWrap);
        let full = store.layout(&style, "alpha beta gamma delta");
        assert_eq!(full.lines, 1);
        let limit = full.width * 0.5;
        let wrapped = store.layout_with_options(
            &style,
            "alpha beta gamma delta",
            Some(limit),
            None,
        );
        assert!(wrapped.lines > 1, "expected wrapping, got {}", wrapped.lines);
        assert!(
            wrapped.width <= limit + 1.0,
            "wrapped width {} exceeds limit {}",
            wrapped.width,
            limit
        );
        assert_eq!(wrapped.line_widths.len(), wrapped.lines);

        let mut elide_style = TextStyle::new(14.0);
        elide_style.elide = TextElideMode::ElideRight;
        let elided = store.layout_with_options(
            &elide_style,
            "a very long line of text that will not fit",
            Some(limit),
            None,
        );
        assert!(elided.width <= limit + 1.0);
        assert_eq!(elided.lines, 1);

        let capped = store.layout_with_options(
            &style,
            "alpha beta gamma delta epsilon zeta",
            Some(limit),
            Some(2),
        );
        assert_eq!(capped.lines, 2);
    }

    fn synthetic_key(glyph_id: u16) -> GlyphCacheKey {
        GlyphCacheKey {
            font: fontdb::ID::default(),
            glyph_id,
            size_q: 16 * 64,
            subpixel_x: 0,
            subpixel_y: 0,
        }
    }

    fn synthetic_bitmap(width: u32, height: u32, fill: u8) -> GlyphBitmap {
        GlyphBitmap {
            width,
            height,
            left: 0,
            top: 0,
            advance: width as f32,
            alpha: vec![fill; (width * height) as usize],
        }
    }

    #[test]
    fn glyph_cache_lru_byte_budget_and_oversize() {
        // Each 4x1 bitmap is 4 bytes.
        let mut cache = GlyphCache::with_budget(2, 8);
        let a = synthetic_key(1);
        let b = synthetic_key(2);
        let c = synthetic_key(3);
        cache.get_or_insert_with(a, || Some(synthetic_bitmap(4, 1, 10))).unwrap();
        cache.get_or_insert_with(b, || Some(synthetic_bitmap(4, 1, 20))).unwrap();
        // Touch `a` so `b` becomes least recently used.
        assert!(cache.get(&a).is_some());
        cache.get_or_insert_with(c, || Some(synthetic_bitmap(4, 1, 30))).unwrap();
        assert!(cache.get(&b).is_none());
        assert!(cache.get(&a).is_some());
        assert!(cache.get(&c).is_some());
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.cached_bytes(), 8);
        assert_eq!(cache.peak_bytes(), 8);
        assert!(cache.evictions() >= 1);

        // Byte budget evicts even below the entry count.
        cache.set_budget(16, 4);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.cached_bytes(), 4);

        // A bitmap larger than the whole budget is returned but not cached.
        let huge = synthetic_key(4);
        let bitmap = cache
            .get_or_insert_with(huge, || Some(synthetic_bitmap(8, 8, 1)))
            .unwrap();
        assert_eq!(bitmap.width, 8);
        assert!(cache.get(&huge).is_none());
        assert!(cache.cached_bytes() <= cache.max_bytes());
        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.cached_bytes(), 0);
    }

    #[test]
    fn glyph_atlas_budget_reclaim_and_reset() {
        let mut atlas = GlyphAtlas::with_budget(1024, 1024, 4096);
        assert!((atlas.width() as usize) * (atlas.height() as usize) * 4 <= 4096);
        // Storage is allocated lazily on first insertion.
        assert_eq!(atlas.bytes(), 0);
        assert_eq!(atlas.peak_bytes(), 0);
        assert_eq!(atlas.pages(), 1);
        let bitmap = synthetic_bitmap(8, 8, 99);
        let first = atlas.insert(synthetic_key(1), &bitmap).unwrap();
        assert_eq!(atlas.bytes(), (atlas.width() as usize) * (atlas.height() as usize) * 4);
        assert_eq!(atlas.peak_bytes(), atlas.bytes());
        let idx = ((first.y * atlas.width() + first.x) * 4) as usize;
        assert_eq!(&atlas.pixels()[idx..idx + 4], &[255, 255, 255, 99]);

        // Fill the atlas until insert fails, then reset+retry via reclaim.
        let mut key_id = 2u16;
        while atlas.insert(synthetic_key(key_id), &bitmap).is_some() {
            key_id += 1;
            if key_id > 1000 {
                break;
            }
        }
        assert!(atlas.insert(synthetic_key(key_id), &bitmap).is_none());
        let entries_before = atlas.entries();
        let region = atlas
            .insert_with_reclaim(synthetic_key(key_id), &bitmap)
            .unwrap();
        assert!(region.width >= 8);
        assert_eq!(atlas.entries(), 1);
        assert!(atlas.clears() >= 1);
        assert!(atlas.evictions() >= entries_before as u64);
        assert!((atlas.width() as usize) * (atlas.height() as usize) * 4 <= atlas.max_bytes());
        assert!(atlas.is_dirty());

        let released = atlas.bytes();
        atlas.reclaim_memory();
        assert_eq!(atlas.bytes(), 0);
        assert_eq!(atlas.entries(), 0);
        assert!(!atlas.is_dirty());
        assert!(released > 0);
        // Reinsertion reallocates storage and dirties the atlas again.
        assert!(atlas.insert(synthetic_key(1), &bitmap).is_some());
        assert_eq!(atlas.pixels().len(), released);
        assert!(atlas.is_dirty());
        let clears = atlas.clears();
        atlas.clear();
        assert!(atlas.clears() > clears);
        assert_eq!(atlas.entries(), 0);
        assert!(atlas.is_dirty());
        assert!(atlas.peak_bytes() <= atlas.max_bytes());
    }

    #[test]
    fn synthetic_cjk_glyph_sets_stay_bounded() {
        // Stress synthetic CJK-like glyph bursts without requiring system fonts.
        let mut cache = GlyphCache::with_budget(64, 4096);
        let mut atlas = GlyphAtlas::with_budget(64, 64, 16 * 1024);
        let glyph = synthetic_bitmap(12, 12, 128);
        let mut inserts = 0usize;
        for gid in 0u16..2048 {
            let key = synthetic_key(gid);
            let _ = cache.get_or_insert_with(key, || Some(glyph.clone()));
            if let Some(_region) = atlas.insert_with_reclaim(key, &glyph) {
                inserts += 1;
            }
            assert!(cache.len() <= 64);
            assert!(cache.cached_bytes() <= 4096);
            assert!(atlas.entries() <= 64 * 64);
            assert!((atlas.width() as usize) * (atlas.height() as usize) * 4 <= 16 * 1024);
        }
        assert!(inserts > 100, "expected repeated atlas reclaims to keep inserting");
        assert!(cache.evictions() > 0);
        assert!(atlas.clears() > 0);
        assert!(cache.peak_bytes() <= 4096);
    }

    #[test]
    fn font_resolution_cache_is_bounded() {
        let mut store = FontStore::empty();
        store.set_resolve_cache_limit(4);
        for i in 0..40 {
            let style = TextStyle::new(14.0).family(format!("missing-family-{i}"));
            let _ = store.resolve_face(&style);
            assert!(store.resolve_cache_len() <= 4);
        }
        assert!(store.resolve_cache_evictions() >= 30);
        // Same style hits the bounded cache.
        let style = TextStyle::new(14.0).family("missing-family-39");
        let before_hits = store.resolve_hits();
        let _ = store.resolve_face(&style);
        let _ = store.resolve_face(&style);
        assert!(store.resolve_hits() > before_hits);
        store.clear_resolve_cache();
        assert_eq!(store.resolve_cache_len(), 0);
    }

    #[test]
    fn shared_font_store_reuses_database() {
        let Some(mut store) = store() else {
            eprintln!("kani-render: no system fonts, skipping shared font store test");
            return;
        };
        let mut shared = store.shared();
        assert!(store.shares_database_with(&shared));
        assert_eq!(store.face_count(), shared.face_count());
        let style = TextStyle::new(16.0);
        assert_eq!(
            store.layout(&style, "Kani").glyphs.len(),
            shared.layout(&style, "Kani").glyphs.len()
        );
        // An independent store points at its own database allocation.
        let other = FontStore::empty();
        assert!(!store.shares_database_with(&other));
    }

    #[test]
    fn empty_font_store_uses_fallback_metrics() {
        let mut store = FontStore::empty();
        let style = TextStyle::new(20.0);
        let (w, h) = store.measure(&style, "abc");
        assert_eq!(w, 0.0);
        assert!((h - 20.0).abs() < 1e-4);
        assert_eq!(store.face_count(), 0);
        let _ = OnceLock::<()>::new(); // keep import used across configurations
    }
}
