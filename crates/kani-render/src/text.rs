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

mod bidi;
mod rich;

pub use rich::{
    parse_rich_text, parse_rich_text_styled, rich_text_plain, RichTextSpan, SpanStyle,
};

use crate::color::Color;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use swash::text::{Codepoint, Script};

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

/// Formatting mode of a text node. PlainText never interprets markup;
/// RichText parses the basic HTML-like subset (bold/italic/underline/color/
/// size/family, `<br>`, entities).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextFormat {
    #[default]
    PlainText,
    RichText,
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
    /// Interpret the text as basic rich text markup.
    pub rich_text: bool,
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
            rich_text: false,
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

    pub fn rich_text(mut self, enabled: bool) -> Self {
        self.rich_text = enabled;
        self
    }

    pub fn text_format(mut self, format: TextFormat) -> Self {
        self.rich_text = format == TextFormat::RichText;
        self
    }

    pub fn format(&self) -> TextFormat {
        if self.rich_text {
            TextFormat::RichText
        } else {
            TextFormat::PlainText
        }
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
    /// Optional rich-text color override (the node color is used if `None`).
    pub color: Option<Color>,
    /// Draw an underline beneath this glyph.
    pub underline: bool,
    /// Draw a strikethrough line through this glyph.
    pub strike: bool,
    /// Optional rich-text background fill painted behind this glyph.
    pub background: Option<Color>,
    /// Index of the shaped line this glyph belongs to.
    pub line_index: usize,
    /// Effective font size for this glyph (rich spans may override the base).
    pub font_size: f32,
}

/// Result of shaping a text string.
#[derive(Clone, Debug, Default)]
pub struct TextLayout {
    pub width: f32,
    pub height: f32,
    pub lines: usize,
    /// Width of each shaped line, used by alignment.
    pub line_widths: Vec<f32>,
    /// Per-line horizontal alignment (rich text `text-align` / `<p align>`).
    pub line_alignments: Vec<HorizontalAlignment>,
    /// Effective line height in pixels.
    pub line_height: f32,
    pub glyphs: Vec<PositionedGlyph>,
    pub metrics: Option<FontMetrics>,
    pub font: Option<fontdb::ID>,
    /// Parsed/normalised style spans in logical order.
    pub spans: Vec<RichTextSpan>,
    /// True when the first strong character is right-to-left.
    pub rtl: bool,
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
    /// Ordered fallback families tried when the requested base face lacks a
    /// glyph (for example `Noto Color Emoji`, `Noto Sans CJK`).
    fallback_families: Vec<String>,
    char_cache: HashMap<(String, u16, bool, char), Option<fontdb::ID>>,
    char_order: VecDeque<(String, u16, bool, char)>,
    char_limit: usize,
    char_hits: u64,
    char_misses: u64,
}

/// Default maximum number of entries in the font-resolution cache.
pub const DEFAULT_FONT_RESOLVE_CACHE: usize = 256;

/// Default maximum number of per-character fallback resolutions cached.
pub const DEFAULT_FONT_CHAR_CACHE: usize = 4096;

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
            fallback_families: Vec::new(),
            char_cache: HashMap::new(),
            char_order: VecDeque::new(),
            char_limit: DEFAULT_FONT_CHAR_CACHE,
            char_hits: 0,
            char_misses: 0,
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
            fallback_families: Vec::new(),
            char_cache: HashMap::new(),
            char_order: VecDeque::new(),
            char_limit: DEFAULT_FONT_CHAR_CACHE,
            char_hits: 0,
            char_misses: 0,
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
            fallback_families: self.fallback_families.clone(),
            char_cache: HashMap::new(),
            char_order: VecDeque::new(),
            char_limit: DEFAULT_FONT_CHAR_CACHE,
            char_hits: 0,
            char_misses: 0,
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
        self.char_cache.clear();
        self.char_order.clear();
        ids.into_iter().next()
    }

    /// Loads a font file from disk into the database and returns its first
    /// face id.
    pub fn load_font_file(&mut self, path: impl AsRef<std::path::Path>) -> Result<fontdb::ID, String> {
        let path = path.as_ref();
        let bytes = std::fs::read(path)
            .map_err(|err| format!("failed to read font {}: {err}", path.display()))?;
        self.register_font_data(bytes)
            .ok_or_else(|| format!("no font face found in {}", path.display()))
    }

    /// Alias for [`FontStore::load_font_file`] returning `None` on error.
    pub fn register_font_file(&mut self, path: impl AsRef<std::path::Path>) -> Option<fontdb::ID> {
        self.load_font_file(path).ok()
    }

    /// Configures ordered fallback families used when the requested face does
    /// not contain a glyph.
    pub fn set_fallback_families<I, S>(&mut self, families: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.fallback_families = families
            .into_iter()
            .map(Into::into)
            .map(|family| family.trim().to_string())
            .filter(|family| !family.is_empty())
            .collect();
        self.clear_resolve_cache();
        self.char_cache.clear();
        self.char_order.clear();
    }

    pub fn add_fallback_family(&mut self, family: impl Into<String>) {
        let family = family.into().trim().to_string();
        if !family.is_empty()
            && !self
                .fallback_families
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&family))
        {
            self.fallback_families.push(family);
            self.char_cache.clear();
            self.char_order.clear();
        }
    }

    pub fn clear_fallback_families(&mut self) {
        self.fallback_families.clear();
        self.char_cache.clear();
        self.char_order.clear();
    }

    pub fn fallback_families(&self) -> &[String] {
        &self.fallback_families
    }

    pub fn face_count(&self) -> usize {
        self.db.len()
    }

    pub fn is_empty(&self) -> bool {
        self.db.is_empty()
    }

    pub fn face_family(&self, face: fontdb::ID) -> Option<String> {
        self.db
            .face(face)
            .and_then(|info| info.families.first().map(|(name, _)| name.clone()))
    }

    pub fn face_families(&self, face: fontdb::ID) -> Vec<String> {
        self.db
            .face(face)
            .map(|info| info.families.iter().map(|(name, _)| name.clone()).collect())
            .unwrap_or_default()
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
        self.char_cache.clear();
        self.char_order.clear();
    }

    pub fn char_cache_len(&self) -> usize {
        self.char_cache.len()
    }

    pub fn char_cache_hits(&self) -> u64 {
        self.char_hits
    }

    pub fn char_cache_misses(&self) -> u64 {
        self.char_misses
    }

    pub fn char_cache_limit(&self) -> usize {
        self.char_limit
    }

    pub fn set_char_cache_limit(&mut self, limit: usize) {
        self.char_limit = limit.max(1);
        while self.char_cache.len() > self.char_limit {
            let Some(old) = self.char_order.pop_front() else {
                break;
            };
            self.char_cache.remove(&old);
        }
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

    fn query_face(&self, family_name: &str, weight: u16, italic: bool) -> Option<fontdb::ID> {
        let named = family_name.trim();
        let family = match named.to_ascii_lowercase().as_str() {
            "" | "sans-serif" | "system-ui" => fontdb::Family::SansSerif,
            "serif" => fontdb::Family::Serif,
            "monospace" | "mono" => fontdb::Family::Monospace,
            "cursive" => fontdb::Family::Cursive,
            "fantasy" => fontdb::Family::Fantasy,
            _ => fontdb::Family::Name(named),
        };
        self.db.query(&fontdb::Query {
            families: &[family],
            weight: fontdb::Weight(weight),
            stretch: fontdb::Stretch::Normal,
            style: if italic {
                fontdb::Style::Italic
            } else {
                fontdb::Style::Normal
            },
        })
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
        let mut id = self.query_face(&style.font_family, style.weight, style.italic);
        // If the requested family is missing, fall back to a generic sans or
        // any face.
        if id.is_none() && !style.font_family.eq_ignore_ascii_case("sans-serif") {
            id = self.query_face("sans-serif", style.weight, style.italic)
                .or_else(|| self.db.faces().next().map(|f| f.id));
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

    /// Returns true when `face` maps `ch` to a non-zero glyph.
    pub fn has_glyph(&self, face: fontdb::ID, ch: char) -> bool {
        if is_invisible_char(ch) {
            return true;
        }
        self.with_font(face, |font| font.charmap().map(ch) != 0)
            .unwrap_or(false)
    }

    /// Returns true when a face contains color glyphs (COLR/CPAL or color
    /// bitmap strikes such as Noto Color Emoji / Twemoji).
    pub fn is_color_face(&self, face: fontdb::ID) -> bool {
        self.with_font(face, |font| {
            let mut palettes = font.color_palettes();
            let has_palettes = palettes.next().is_some();
            let mut strikes = font.color_strikes();
            has_palettes || strikes.next().is_some()
        })
        .unwrap_or(false)
    }

    fn find_fallback_face(&self, style: &TextStyle, ch: char) -> Option<fontdb::ID> {
        // Explicitly configured families take priority.
        for family in &self.fallback_families {
            if let Some(face) = self.query_face(family, style.weight, style.italic) {
                if self.has_glyph(face, ch) {
                    return Some(face);
                }
            }
        }
        let is_emoji = ch.properties().is_extended_pictographic() || (ch as u32) >= 0x1F000;
        let script = ch.script();
        let script_name = script.name().to_ascii_lowercase();
        let script_hints: &[&str] = match script {
            Script::Han | Script::Hiragana | Script::Katakana => &["cjk", "han", "japanese"],
            Script::Hangul => &["cjk", "korean", "hangul"],
            Script::Devanagari => &["devanagari"],
            Script::Arabic => &["arabic"],
            Script::Hebrew => &["hebrew"],
            Script::Thai => &["thai"],
            Script::Bengali => &["bengali"],
            Script::Tamil => &["tamil"],
            Script::Telugu => &["telugu"],
            Script::Kannada => &["kannada"],
            Script::Malayalam => &["malayalam"],
            Script::Gujarati => &["gujarati"],
            Script::Gurmukhi => &["gurmukhi"],
            Script::Oriya => &["oriya"],
            Script::Sinhala => &["sinhala"],
            Script::Khmer => &["khmer"],
            Script::Lao => &["lao"],
            Script::Myanmar => &["myanmar"],
            Script::Georgian => &["georgian"],
            Script::Armenian => &["armenian"],
            Script::Ethiopic => &["ethiopic"],
            Script::Tibetan => &["tibetan"],
            _ => &[],
        };
        let mut candidates: Vec<(i32, fontdb::ID)> = Vec::new();
        for face in self.db.faces() {
            let families = face
                .families
                .iter()
                .map(|(name, _)| name.to_ascii_lowercase())
                .collect::<Vec<_>>();
            let mut score = 0i32;
            if is_emoji {
                if families.iter().any(|f| f.contains("emoji")) {
                    score += 1000;
                }
                if families.iter().any(|f| f.contains("symbol")) {
                    score += 200;
                }
                if self.is_color_face(face.id) {
                    score += 500;
                }
            } else {
                if script.is_real() {
                    if families.iter().any(|f| f.contains(&script_name)) {
                        score += 600;
                    }
                }
                if script_hints
                    .iter()
                    .any(|hint| families.iter().any(|f| f.contains(hint)))
                {
                    score += 400;
                }
                if families.iter().any(|f| f.contains("noto")) {
                    score += 20;
                }
                if face.weight == fontdb::Weight(style.weight) {
                    score += 8;
                }
            }
            candidates.push((score, face.id));
        }
        candidates.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, face) in candidates {
            if self.has_glyph(face, ch) {
                return Some(face);
            }
        }
        None
    }

    fn resolve_char_face_cached(
        &mut self,
        style: &TextStyle,
        base_face: Option<fontdb::ID>,
        ch: char,
    ) -> Option<fontdb::ID> {
        if is_invisible_char(ch) {
            return base_face;
        }
        let key = (
            style.font_family.to_ascii_lowercase(),
            style.weight,
            style.italic,
            ch,
        );
        if let Some(cached) = self.char_cache.get(&key) {
            self.char_hits += 1;
            if let Some(pos) = self.char_order.iter().position(|k| k == &key) {
                if let Some(k) = self.char_order.remove(pos) {
                    self.char_order.push_back(k);
                }
            }
            return *cached;
        }
        self.char_misses += 1;
        let mut resolved = base_face.filter(|face| self.has_glyph(*face, ch));
        if resolved.is_none() {
            resolved = self.find_fallback_face(style, ch);
        }
        if resolved.is_none() {
            resolved = base_face;
        }
        while self.char_cache.len() >= self.char_limit {
            let Some(old) = self.char_order.pop_front() else {
                break;
            };
            self.char_cache.remove(&old);
        }
        self.char_order.push_back(key.clone());
        self.char_cache.insert(key, resolved);
        resolved
    }

    fn resolve_cluster_face(
        &mut self,
        style: &TextStyle,
        base_face: Option<fontdb::ID>,
        cluster: &str,
    ) -> Option<fontdb::ID> {
        let base_char = cluster
            .chars()
            .find(|ch| !is_grapheme_extend(*ch))
            .or_else(|| cluster.chars().next());
        let Some(base_char) = base_char else {
            return base_face;
        };
        let emojiish = cluster.contains('\u{FE0F}')
            || base_char.properties().is_extended_pictographic()
            || (base_char as u32) >= 0x1F000;
        if emojiish && base_char != '\u{FE0F}' {
            if let Some(face) = base_face {
                if self.is_color_face(face) && self.has_glyph(face, base_char) {
                    return Some(face);
                }
            }
            for family in &self.fallback_families {
                if let Some(face) = self.query_face(family, style.weight, style.italic) {
                    if self.has_glyph(face, base_char) {
                        return Some(face);
                    }
                }
            }
            for face in self.db.faces() {
                if self.is_color_face(face.id) && self.has_glyph(face.id, base_char) {
                    return Some(face.id);
                }
            }
        }
        if let Some(face) = base_face {
            if self.has_glyph(face, base_char) {
                return Some(face);
            }
        }
        self.resolve_char_face_cached(style, base_face, base_char)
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

    /// Shapes rich text markup (or plain text when `style.rich_text` is false)
    /// with optional width constraint (wrap/elide) and maximum line count.
    pub fn layout_rich(
        &mut self,
        style: &TextStyle,
        markup: &str,
        max_width: Option<f32>,
        max_lines: Option<usize>,
    ) -> TextLayout {
        let mut rich = style.clone();
        rich.rich_text = true;
        self.layout_with_options(&rich, markup, max_width, max_lines)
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
        let (paragraphs, spans) = build_paragraphs(style, text);
        let rtl = paragraphs
            .first()
            .map(|p| bidi::is_rtl_paragraph(&p.text))
            .unwrap_or(false);
        let lines_units = prepare_styled_lines(self, style, &paragraphs, max_width, max_lines);
        let line_count = lines_units.len().max(1);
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
                line_alignments: vec![style.horizontal_alignment; line_count],
                line_height,
                glyphs: Vec::new(),
                metrics: Some(metrics),
                font: None,
                spans,
                rtl,
            };
        };
        let metrics = self
            .metrics(face, size)
            .unwrap_or_else(|| FontMetrics::fallback(size));
        let line_height = style.line_height.unwrap_or(metrics.line_height).max(0.0);
        let mut glyphs = Vec::new();
        let mut line_widths = Vec::with_capacity(lines_units.len());
        let mut line_alignments = Vec::with_capacity(lines_units.len());
        let mut max_line_width = 0.0f32;
        for (line_index, units) in lines_units.iter().enumerate() {
            let line = line_from_units(units);
            let baseline = metrics.ascent + line_index as f32 * line_height;
            let width = shape_styled_line(
                self,
                style,
                &line,
                baseline,
                line_index,
                Some(&mut glyphs),
            );
            let alignment = units
                .iter()
                .find_map(|u| u.style.text_align)
                .unwrap_or(style.horizontal_alignment);
            line_alignments.push(alignment);
            line_widths.push(width);
            max_line_width = max_line_width.max(width);
        }
        TextLayout {
            width: max_line_width,
            height: metrics.ascent
                + (line_count.max(1) - 1) as f32 * line_height
                + metrics.descent,
            lines: line_count,
            line_widths,
            line_alignments,
            line_height,
            glyphs,
            metrics: Some(metrics),
            font: Some(face),
            spans,
            rtl,
        }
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

#[derive(Clone, Debug, PartialEq)]
struct LineRun {
    start: usize,
    end: usize,
    style: SpanStyle,
}

#[derive(Clone, Debug)]
struct StyledUnit {
    text: String,
    style: SpanStyle,
}

#[derive(Clone, Debug, Default)]
struct StyledParagraph {
    text: String,
    units: Vec<StyledUnit>,
}

#[derive(Clone, Debug, Default)]
struct StyledLine {
    text: String,
    runs: Vec<LineRun>,
}

fn is_grapheme_extend(ch: char) -> bool {
    let code = ch as u32;
    matches!(
        ch.category(),
        swash::text::Category::NonspacingMark
            | swash::text::Category::EnclosingMark
            | swash::text::Category::SpacingMark
            | swash::text::Category::Format
    ) || ch == '\u{200D}'
        || (0xFE00..=0xFE0F).contains(&code)
        || (0xE0100..=0xE01EF).contains(&code)
        || (0x1F3FB..=0x1F3FF).contains(&code)
        || (0xE0020..=0xE007F).contains(&code)
}

fn is_invisible_char(ch: char) -> bool {
    ch.is_whitespace()
        || ch.is_control()
        || is_grapheme_extend(ch)
        || matches!(ch, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}')
}

fn grapheme_ranges(text: &str) -> Vec<(usize, usize)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut start = chars[0].0;
    let mut prev_ch = chars[0].1;
    let mut ri_count = if prev_ch == '\u{1F1E6}' || ('\u{1F1E6}'..='\u{1F1FF}').contains(&prev_ch) {
        1u8
    } else {
        0u8
    };
    for idx in 1..chars.len() {
        let (byte, ch) = chars[idx];
        let prev_cb = prev_ch.cluster_break();
        let cur_cb = ch.cluster_break();
        let is_ri = ('\u{1F1E6}'..='\u{1F1FF}').contains(&ch);
        let mut join = false;
        if prev_ch == '\r' && ch == '\n' {
            join = true;
        } else if is_grapheme_extend(ch) || prev_ch == '\u{200D}' {
            join = true;
        } else if prev_ch.combining_class() == 9 {
            // Virama joins the following consonant (Indic conjuncts).
            join = true;
        } else if is_ri {
            if ri_count % 2 == 1 {
                join = true;
                ri_count = ri_count.saturating_add(1);
            } else {
                ri_count = 1;
            }
        } else {
            ri_count = 0;
        }
        if !join {
            use swash::text::ClusterBreak::*;
            join = matches!(
                (prev_cb, cur_cb),
                (CR, LF)
                    | (L, L | V | LV | LVT)
                    | (LV | V, V | T)
                    | (LVT | T, T)
            );
        }
        if !join && !is_ri {
            ri_count = 0;
        }
        if !join {
            ranges.push((start, byte));
            start = byte;
        }
        prev_ch = ch;
    }
    ranges.push((start, text.len()));
    ranges
}

fn build_paragraphs(style: &TextStyle, text: &str) -> (Vec<StyledParagraph>, Vec<RichTextSpan>) {
    let spans = if style.rich_text {
        parse_rich_text_styled(text, style)
    } else {
        vec![RichTextSpan {
            text: text.to_string(),
            start: 0,
            end: text.len(),
            style: SpanStyle::from_text_style(style),
        }]
    };
    let mut raw_paragraphs: Vec<Vec<(String, SpanStyle)>> = vec![Vec::new()];
    for span in &spans {
        let mut parts = span.text.split('\n');
        let mut first = true;
        while let Some(part) = parts.next() {
            if !first {
                raw_paragraphs.push(Vec::new());
            }
            first = false;
            if !part.is_empty() {
                raw_paragraphs
                    .last_mut()
                    .unwrap()
                    .push((part.to_string(), span.style.clone()));
            }
        }
    }
    let base_style = SpanStyle::from_text_style(style);
    let mut paragraphs = Vec::with_capacity(raw_paragraphs.len());
    for pieces in raw_paragraphs {
        let mut ptext = String::new();
        let mut pruns: Vec<LineRun> = Vec::new();
        for (part, st) in pieces {
            let start = ptext.len();
            ptext.push_str(&part);
            let end = ptext.len();
            if let Some(last) = pruns.last_mut() {
                if last.style == st && last.end == start {
                    last.end = end;
                    continue;
                }
            }
            pruns.push(LineRun {
                start,
                end,
                style: st,
            });
        }
        let mut units = Vec::new();
        for (s, e) in grapheme_ranges(&ptext) {
            let st = pruns
                .iter()
                .find(|run| run.start <= s && s < run.end)
                .map(|run| run.style.clone())
                .unwrap_or_else(|| base_style.clone());
            units.push(StyledUnit {
                text: ptext[s..e].to_string(),
                style: st,
            });
        }
        paragraphs.push(StyledParagraph { text: ptext, units });
    }
    (paragraphs, spans)
}

fn line_from_units(units: &[StyledUnit]) -> StyledLine {
    let mut text = String::new();
    let mut runs: Vec<LineRun> = Vec::new();
    for unit in units {
        let start = text.len();
        text.push_str(&unit.text);
        let end = text.len();
        if start == end {
            continue;
        }
        if let Some(last) = runs.last_mut() {
            if last.style == unit.style && last.end == start {
                last.end = end;
                continue;
            }
        }
        runs.push(LineRun {
            start,
            end,
            style: unit.style.clone(),
        });
    }
    StyledLine { text, runs }
}

fn effective_span_style(base: &TextStyle, span: &SpanStyle) -> TextStyle {
    let mut style = base.clone();
    style.weight = span.weight;
    style.italic = span.italic;
    if let Some(size) = span.font_size {
        style.font_size = size;
    }
    if let Some(family) = &span.font_family {
        style.font_family = family.clone();
    }
    style.rich_text = false;
    style
}

#[derive(Clone, Copy)]
struct RawGlyph {
    id: u16,
    x: f32,
    y: f32,
    advance: f32,
}

struct RawCluster {
    start: u32,
    glyphs: Vec<RawGlyph>,
}

fn script_for_cluster(text: &str) -> Script {
    for ch in text.chars() {
        let script = ch.script();
        if script.is_real() {
            return script;
        }
    }
    Script::Latin
}

fn shape_chunk(
    store: &FontStore,
    face: fontdb::ID,
    script: Script,
    rtl: bool,
    size: f32,
    text: &str,
) -> Vec<RawCluster> {
    let Some(mut clusters) = store.with_font(face, |font| {
        let mut ctx = swash::shape::ShapeContext::new();
        let mut shaper = ctx
            .builder(font)
            .script(script)
            .direction(if rtl {
                swash::shape::Direction::RightToLeft
            } else {
                swash::shape::Direction::LeftToRight
            })
            .size(size)
            .build();
        shaper.add_str(text);
        let mut clusters: Vec<RawCluster> = Vec::new();
        shaper.shape_with(|cluster| {
            let start = cluster.source.start;
            let glyphs = cluster
                .glyphs
                .iter()
                .map(|g| RawGlyph {
                    id: g.id,
                    x: g.x,
                    y: g.y,
                    advance: g.advance,
                })
                .collect();
            clusters.push(RawCluster { start, glyphs });
        });
        clusters
    }) else {
        return Vec::new();
    };
    if rtl {
        clusters.reverse();
    }
    clusters
}

fn shape_styled_line(
    store: &mut FontStore,
    base: &TextStyle,
    line: &StyledLine,
    baseline: f32,
    line_index: usize,
    mut out: Option<&mut Vec<PositionedGlyph>>,
) -> f32 {
    if line.text.is_empty() {
        return 0.0;
    }
    let bidi_runs = bidi::visual_runs(&line.text);
    let mut pen_x = 0.0f32;
    for bidi_run in bidi_runs {
        let mut pieces: Vec<(usize, usize, SpanStyle)> = Vec::new();
        for run in &line.runs {
            let start = run.start.max(bidi_run.start);
            let end = run.end.min(bidi_run.end);
            if start < end {
                pieces.push((start, end, run.style.clone()));
            }
        }
        if bidi_run.rtl {
            pieces.reverse();
        }
        for (piece_start, piece_end, span_style) in pieces {
            let piece_text = &line.text[piece_start..piece_end];
            let effective = effective_span_style(base, &span_style);
            let size = effective.font_size.max(0.0);
            let base_face = store.resolve_face(&effective);
            struct ChunkGroup {
                start: usize,
                text: String,
                face: Option<fontdb::ID>,
                script: Script,
            }
            let mut groups: Vec<ChunkGroup> = Vec::new();
            for (s, e) in grapheme_ranges(piece_text) {
                let cluster = &piece_text[s..e];
                let face = store.resolve_cluster_face(&effective, base_face, cluster);
                let script = script_for_cluster(cluster);
                let abs_start = piece_start + s;
                let same = groups
                    .last()
                    .map(|g| g.face == face && g.script == script)
                    .unwrap_or(false);
                if same {
                    groups.last_mut().unwrap().text.push_str(cluster);
                } else {
                    groups.push(ChunkGroup {
                        start: abs_start,
                        text: cluster.to_string(),
                        face,
                        script,
                    });
                }
            }
            if bidi_run.rtl {
                groups.reverse();
            }
            let spacing = effective.letter_spacing;
            for group in groups {
                let Some(face) = group.face else {
                    continue;
                };
                let clusters =
                    shape_chunk(store, face, group.script, bidi_run.rtl, size, &group.text);
                for cluster in clusters {
                    let cluster_start_x = pen_x;
                    let mut local_cursor = 0.0f32;
                    for glyph in &cluster.glyphs {
                        let gx = cluster_start_x + local_cursor + glyph.x;
                        if let Some(out) = out.as_deref_mut() {
                            out.push(PositionedGlyph {
                                glyph_id: glyph.id,
                                x: gx,
                                y: baseline + glyph.y,
                                advance: glyph.advance,
                                cluster: (group.start + cluster.start as usize) as u32,
                                font: face,
                                color: span_style.color,
                                underline: span_style.underline,
                                strike: span_style.strike,
                                background: span_style.background,
                                line_index,
                                font_size: size,
                            });
                        }
                        local_cursor += glyph.advance + spacing;
                    }
                    pen_x += local_cursor;
                }
            }
        }
    }
    pen_x
}

fn measure_styled_line(store: &mut FontStore, base: &TextStyle, line: &StyledLine) -> f32 {
    shape_styled_line(store, base, line, 0.0, 0, None)
}

fn is_break_after_unit(unit: &StyledUnit) -> bool {
    match unit.text.chars().last() {
        None => false,
        Some(ch) => {
            ch.is_whitespace()
                || matches!(ch, '-' | '\u{2010}' | '\u{2013}' | '\u{2014}' | '/')
                || ((ch as u32) >= 0x2E80 && (ch as u32) <= 0x9FFF)
                || ((ch as u32) >= 0x3040 && (ch as u32) <= 0x30FF)
                || ((ch as u32) >= 0xAC00 && (ch as u32) <= 0xD7AF)
        }
    }
}

fn trim_trailing_whitespace(units: &[StyledUnit]) -> &[StyledUnit] {
    let mut end = units.len();
    while end > 0 && units[end - 1].text.chars().all(|c| c.is_whitespace()) {
        end -= 1;
    }
    &units[..end]
}

fn elide_styled_units(
    store: &mut FontStore,
    base: &TextStyle,
    units: &[StyledUnit],
    max_w: f32,
    mode: TextElideMode,
    tail_only: bool,
) -> Vec<StyledUnit> {
    let ell_style = units
        .last()
        .map(|u| u.style.clone())
        .unwrap_or_else(|| SpanStyle::from_text_style(base));
    let ellipsis = StyledUnit {
        text: "\u{2026}".to_string(),
        style: ell_style,
    };
    let ell_line = line_from_units(std::slice::from_ref(&ellipsis));
    if measure_styled_line(store, base, &ell_line) > max_w {
        return Vec::new();
    }
    if tail_only {
        let mut candidate = units.to_vec();
        candidate.push(ellipsis.clone());
        let line = line_from_units(&candidate);
        if measure_styled_line(store, base, &line) <= max_w + 1.0e-3 {
            return candidate;
        }
    }
    let fits = |store: &mut FontStore, candidate: &[StyledUnit]| -> bool {
        let line = line_from_units(candidate);
        measure_styled_line(store, base, &line) <= max_w + 1.0e-3
    };
    match mode {
        TextElideMode::None => units.to_vec(),
        TextElideMode::ElideRight => {
            for keep in (0..units.len()).rev() {
                let mut candidate = units[..keep].to_vec();
                candidate.push(ellipsis.clone());
                if fits(store, &candidate) {
                    return candidate;
                }
            }
            vec![ellipsis]
        }
        TextElideMode::ElideLeft => {
            for drop in 1..=units.len() {
                let mut candidate = vec![ellipsis.clone()];
                candidate.extend_from_slice(&units[drop..]);
                if fits(store, &candidate) {
                    return candidate;
                }
            }
            vec![ellipsis]
        }
        TextElideMode::ElideMiddle => {
            for keep in (0..=units.len()).rev() {
                let left_count = keep / 2;
                let right_count = keep - left_count;
                let mut candidate = units[..left_count].to_vec();
                candidate.push(ellipsis.clone());
                candidate.extend_from_slice(&units[units.len() - right_count..]);
                if fits(store, &candidate) {
                    return candidate;
                }
            }
            vec![ellipsis]
        }
    }
}

fn prepare_styled_lines(
    store: &mut FontStore,
    style: &TextStyle,
    paragraphs: &[StyledParagraph],
    max_width: Option<f32>,
    max_lines: Option<usize>,
) -> Vec<Vec<StyledUnit>> {
    let width_limit = max_width.filter(|w| *w > 0.0);
    let mut lines: Vec<Vec<StyledUnit>> = Vec::new();
    for paragraph in paragraphs {
        let units = &paragraph.units;
        if units.is_empty() {
            lines.push(Vec::new());
            continue;
        }
        if width_limit.is_none() || style.wrap_mode == TextWrapMode::NoWrap {
            lines.push(units.clone());
            continue;
        }
        let max_w = width_limit.unwrap();
        match style.wrap_mode {
            TextWrapMode::NoWrap => lines.push(units.clone()),
            TextWrapMode::WrapAnywhere | TextWrapMode::Wrap => {
                let mut start = 0usize;
                while start < units.len() {
                    let mut end = start + 1;
                    while end < units.len() {
                        let candidate_units = &units[start..=end];
                        let line = line_from_units(candidate_units);
                        if measure_styled_line(store, style, &line) > max_w + 1.0e-3 {
                            break;
                        }
                        end += 1;
                    }
                    lines.push(units[start..end].to_vec());
                    start = end;
                }
            }
            TextWrapMode::WordWrap => {
                let mut line_start = 0usize;
                let mut idx = 0usize;
                let mut last_break: Option<usize> = None;
                while idx < units.len() {
                    let candidate = line_from_units(&units[line_start..=idx]);
                    let width = measure_styled_line(store, style, &candidate);
                    if idx > line_start && width > max_w + 1.0e-3 {
                        if let Some(break_at) = last_break.filter(|b| *b > line_start) {
                            let trimmed = trim_trailing_whitespace(&units[line_start..break_at]);
                            lines.push(trimmed.to_vec());
                            line_start = break_at;
                            last_break = None;
                            idx = line_start;
                            continue;
                        }
                        lines.push(units[line_start..idx].to_vec());
                        line_start = idx;
                        last_break = None;
                        continue;
                    }
                    if is_break_after_unit(&units[idx]) {
                        last_break = Some(idx + 1);
                    }
                    idx += 1;
                }
                if line_start < units.len() {
                    let trimmed = trim_trailing_whitespace(&units[line_start..]);
                    lines.push(trimmed.to_vec());
                }
            }
        }
    }
    if lines.is_empty() {
        lines.push(Vec::new());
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
            let last_index = lines.len().saturating_sub(1);
            for (index, units) in lines.iter_mut().enumerate() {
                let line = line_from_units(units);
                let width = measure_styled_line(store, style, &line);
                let needs_tail = truncated && index == last_index;
                if width > max_w || needs_tail {
                    *units = elide_styled_units(
                        store,
                        style,
                        units,
                        max_w,
                        style.elide,
                        needs_tail && width <= max_w,
                    );
                }
            }
        }
    }
    lines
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
        const SOURCES: &[swash::scale::Source] = &[
            swash::scale::Source::ColorOutline(0),
            swash::scale::Source::ColorBitmap(swash::scale::StrikeWith::BestFit),
            swash::scale::Source::Outline,
        ];
        let mut render = swash::scale::Render::new(SOURCES);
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

/// Rasterized color glyph (RGBA8, e.g. emoji from Noto Color Emoji or COLR
/// fonts). Kept separate from [`GlyphBitmap`] so alpha-only masks remain
/// compact.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorGlyphBitmap {
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub advance: f32,
    /// Tightly packed straight RGBA8 pixels, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

impl ColorGlyphBitmap {
    pub fn byte_len(&self) -> usize {
        self.rgba.len()
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let idx = ((y * self.width + x) * 4) as usize;
        Some([
            self.rgba[idx],
            self.rgba[idx + 1],
            self.rgba[idx + 2],
            self.rgba[idx + 3],
        ])
    }
}

/// Rasterizes a glyph preserving RGBA color layers/bitmaps when the face has
/// them, falling back to an alpha outline converted to white RGBA.
pub fn rasterize_color_glyph(
    fonts: &FontStore,
    face: fontdb::ID,
    glyph_id: u16,
    size: f32,
    subpixel_offset: [f32; 2],
    advance: f32,
) -> Option<ColorGlyphBitmap> {
    let mut scale_ctx = swash::scale::ScaleContext::new();
    fonts.with_font(face, |font| {
        let mut scaler = scale_ctx
            .builder(font)
            .hint(true)
            .size(size)
            .build();
        const SOURCES: &[swash::scale::Source] = &[
            swash::scale::Source::ColorOutline(0),
            swash::scale::Source::ColorBitmap(swash::scale::StrikeWith::BestFit),
            swash::scale::Source::Outline,
        ];
        let mut render = swash::scale::Render::new(SOURCES);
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
        let rgba = match image.content {
            swash::scale::image::Content::Color => {
                let mut data = image.data;
                data.resize((width * height * 4) as usize, 0);
                data
            }
            swash::scale::image::Content::Mask => {
                let mut data = Vec::with_capacity((width * height * 4) as usize);
                for cov in image.data.iter().chain(std::iter::repeat(&0)) {
                    data.extend_from_slice(&[255, 255, 255, *cov]);
                    if data.len() >= (width * height * 4) as usize {
                        break;
                    }
                }
                data.resize((width * height * 4) as usize, 0);
                data
            }
            swash::scale::image::Content::SubpixelMask => {
                let mut data = Vec::with_capacity((width * height * 4) as usize);
                for px in image.data.chunks_exact(4) {
                    let a = ((px[0] as u16 + px[1] as u16 + px[2] as u16) / 3) as u8;
                    data.extend_from_slice(&[255, 255, 255, a]);
                }
                data.resize((width * height * 4) as usize, 0);
                data
            }
        };
        Some(ColorGlyphBitmap {
            width,
            height,
            left: image.placement.left,
            top: image.placement.top,
            advance,
            rgba,
        })
    })?
}

/// Bounded LRU cache for color glyph bitmaps.
pub struct ColorGlyphCache {
    entries: HashMap<GlyphCacheKey, Arc<ColorGlyphBitmap>>,
    order: VecDeque<GlyphCacheKey>,
    max_entries: usize,
    max_bytes: usize,
    bytes: usize,
    peak_bytes: usize,
    hits: u64,
    misses: u64,
    evictions: u64,
}

/// Default CPU color glyph cache byte budget (8 MiB).
pub const DEFAULT_COLOR_GLYPH_CACHE_BYTES: usize = 8 * 1024 * 1024;

impl Default for ColorGlyphCache {
    fn default() -> Self {
        Self::with_budget(1024, DEFAULT_COLOR_GLYPH_CACHE_BYTES)
    }
}

impl ColorGlyphCache {
    pub fn new(max_entries: usize) -> Self {
        Self::with_budget(max_entries, DEFAULT_COLOR_GLYPH_CACHE_BYTES)
    }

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

    pub fn cached_bytes(&self) -> usize {
        self.bytes
    }

    pub fn peak_bytes(&self) -> usize {
        self.peak_bytes
    }

    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    pub fn set_budget(&mut self, max_entries: usize, max_bytes: usize) {
        self.max_entries = max_entries.max(1);
        self.max_bytes = max_bytes;
        self.evict_to_fit(0);
    }

    fn touch(&mut self, key: &GlyphCacheKey) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            if let Some(k) = self.order.remove(pos) {
                self.order.push_back(k);
            }
        }
    }

    pub fn get(&mut self, key: &GlyphCacheKey) -> Option<Arc<ColorGlyphBitmap>> {
        if let Some(bitmap) = self.entries.get(key) {
            self.hits += 1;
            let bitmap = bitmap.clone();
            self.touch(key);
            Some(bitmap)
        } else {
            None
        }
    }

    pub fn get_or_insert_with(
        &mut self,
        key: GlyphCacheKey,
        rasterize: impl FnOnce() -> Option<ColorGlyphBitmap>,
    ) -> Option<Arc<ColorGlyphBitmap>> {
        if let Some(bitmap) = self.get(&key) {
            return Some(bitmap);
        }
        self.misses += 1;
        let bitmap = Arc::new(rasterize()?);
        self.insert_arc(key, bitmap.clone());
        Some(bitmap)
    }

    pub fn insert(
        &mut self,
        key: GlyphCacheKey,
        bitmap: ColorGlyphBitmap,
    ) -> (Arc<ColorGlyphBitmap>, bool) {
        let bitmap = Arc::new(bitmap);
        let cached = self.insert_arc(key, bitmap.clone());
        (bitmap, cached)
    }

    fn insert_arc(&mut self, key: GlyphCacheKey, bitmap: Arc<ColorGlyphBitmap>) -> bool {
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
    color_keys: HashSet<GlyphCacheKey>,
    shelf_x: u32,
    shelf_y: u32,
    shelf_h: u32,
    dirty: bool,
    /// Bounding box `(x, y, width, height)` of pixels dirtied since the last
    /// upload, or `None` when clean. `dirty_full` marks a whole-page update.
    dirty_rect: Option<(u32, u32, u32, u32)>,
    dirty_full: bool,
    max_bytes: usize,
    peak_bytes: usize,
    evictions: u64,
    clears: u64,
    uploaded_pixels: u64,
    upload_count: u64,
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
            color_keys: HashSet::new(),
            shelf_x: 0,
            shelf_y: 0,
            shelf_h: 0,
            dirty: false,
            dirty_rect: None,
            dirty_full: false,
            max_bytes,
            peak_bytes: 0,
            evictions: 0,
            clears: 0,
            uploaded_pixels: 0,
            upload_count: 0,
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

    /// Bounding box of the pixels changed since the last upload, or `None`
    /// when the atlas is clean. The renderer uploads only this sub-rectangle
    /// so inserting one new glyph does not re-upload the whole page.
    pub fn pending_dirty_bounds(&self) -> Option<(u32, u32, u32, u32)> {
        if !self.dirty {
            return None;
        }
        if self.dirty_full {
            return Some((0, 0, self.width, self.height));
        }
        self.dirty_rect
    }

    /// Cumulative atlas pixels uploaded (area of dirty rectangles passed to
    /// [`GlyphAtlas::mark_uploaded`]).
    pub fn uploaded_pixels(&self) -> u64 {
        self.uploaded_pixels
    }

    /// Cumulative number of uploads/flushes.
    pub fn upload_count(&self) -> u64 {
        self.upload_count
    }

    fn mark_region_dirty(&mut self, x: u32, y: u32, w: u32, h: u32) {
        if w == 0 || h == 0 {
            return;
        }
        self.dirty = true;
        if self.dirty_full {
            return;
        }
        let (x0, y0, x1, y1) = match self.dirty_rect {
            Some((rx, ry, rw, rh)) => (
                rx.min(x),
                ry.min(y),
                (rx + rw).max(x + w),
                (ry + rh).max(y + h),
            ),
            None => (x, y, x + w, y + h),
        };
        self.dirty_rect = Some((x0, y0, x1 - x0, y1 - y0));
    }

    fn mark_full_dirty(&mut self) {
        self.dirty = true;
        self.dirty_full = true;
        self.dirty_rect = Some((0, 0, self.width, self.height));
    }

    pub fn mark_uploaded(&mut self) {
        if self.dirty {
            let (x, y, w, h) = if self.dirty_full {
                (0, 0, self.width, self.height)
            } else {
                self.dirty_rect.unwrap_or((0, 0, 0, 0))
            };
            self.uploaded_pixels = self.uploaded_pixels.saturating_add(w as u64 * h as u64);
            let _ = (x, y);
            self.upload_count = self.upload_count.saturating_add(1);
        }
        self.dirty = false;
        self.dirty_full = false;
        self.dirty_rect = None;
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
            self.dirty_full = false;
            self.dirty_rect = None;
            return;
        }
        self.pixels.fill(0);
        self.evict_all_entries();
        self.clears += 1;
        self.mark_full_dirty();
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
        self.dirty_full = false;
        self.dirty_rect = None;
        self.clears += 1;
    }

    fn evict_all_entries(&mut self) {
        self.evictions += self.entries.len() as u64;
        self.entries.clear();
        self.color_keys.clear();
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
        self.mark_region_dirty(x, y, w, h);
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
        self.color_keys.remove(&key);
        Some(region)
    }

    /// Returns whether `key` was uploaded as an RGBA color glyph.
    pub fn is_color_region(&self, key: &GlyphCacheKey) -> bool {
        self.color_keys.contains(key)
    }

    /// Inserts an RGBA color glyph into the atlas (preserving pixel colors).
    pub fn insert_color(
        &mut self,
        key: GlyphCacheKey,
        bitmap: &ColorGlyphBitmap,
    ) -> Option<AtlasRegion> {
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
        for gy in 0..bitmap.height {
            for gx in 0..bitmap.width {
                let src = ((gy * bitmap.width + gx) * 4) as usize;
                let px = x + gx;
                let py = y + gy;
                let idx = ((py * self.width + px) * 4) as usize;
                if let Some(pixel) = bitmap.rgba.get(src..src + 4) {
                    self.pixels[idx..idx + 4].copy_from_slice(pixel);
                }
            }
        }
        self.shelf_x += w + PAD;
        self.shelf_h = self.shelf_h.max(h + PAD);
        self.mark_region_dirty(x, y, w, h);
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
        self.color_keys.insert(key);
        Some(region)
    }

    pub fn insert_color_with_reclaim(
        &mut self,
        key: GlyphCacheKey,
        bitmap: &ColorGlyphBitmap,
    ) -> Option<AtlasRegion> {
        if let Some(region) = self.insert_color(key, bitmap) {
            return Some(region);
        }
        if self.entries.is_empty() && self.shelf_y == 0 && self.shelf_x == 0 {
            return None;
        }
        self.clear();
        self.insert_color(key, bitmap)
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
