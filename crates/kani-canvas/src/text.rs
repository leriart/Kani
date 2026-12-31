// SPDX-License-Identifier: AGPL-3.0-only
//! Font lookup, basic shaping, measurement and outline extraction.
//!
//! Fonts are resolved through `fontdb` (system fonts or explicitly registered
//! data) and shaped with `swash`. Glyph outlines are converted to tiny-skia
//! paths so text participates in the same transforms, clips, gradients,
//! strokes and shadows as every other path.
//!
//! If no font face is available (for example [`FontStore::empty`]) a
//! deterministic fallback is used: advance is `0.5 * size` per non-space
//! character (`0.25 * size` for spaces) and characters render as simple tofu
//! boxes. This keeps headless tests reproducible without depending on system
//! fonts; complex scripts are shaped by swash's default inference without a
//! per-script fallback chain.

use std::collections::HashMap;
use std::sync::Arc;

use tiny_skia::{Path, PathBuilder};
use swash::zeno::Verb;

use crate::types::CanvasFont;

/// Scaled font metrics in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub leading: f32,
    pub line_height: f32,
    pub units_per_em: u16,
}

impl FontMetrics {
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

/// One shaped glyph. `x`/`y` are pen-relative offsets to the baseline origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapedGlyph {
    pub glyph_id: u16,
    pub x: f32,
    pub y: f32,
    pub advance: f32,
    pub cluster: u32,
    pub font: Option<fontdb::ID>,
}

/// Result of shaping a single line of text.
#[derive(Clone, Debug, Default)]
pub struct TextLayout {
    pub width: f32,
    pub height: f32,
    pub glyphs: Vec<ShapedGlyph>,
    pub metrics: FontMetrics,
    pub face: Option<fontdb::ID>,
    pub fallback: bool,
}

impl Default for FontMetrics {
    fn default() -> Self {
        Self::fallback(10.0)
    }
}

/// Font database and resolution cache.
pub struct FontStore {
    db: fontdb::Database,
    resolve_cache: HashMap<(String, u16, bool), Option<fontdb::ID>>,
    resolve_hits: u64,
    resolve_misses: u64,
}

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
            db,
            resolve_cache: HashMap::new(),
            resolve_hits: 0,
            resolve_misses: 0,
        }
    }

    /// Creates an empty store: text measurement and rendering use the
    /// deterministic built-in fallback until a font is registered.
    pub fn empty() -> Self {
        Self {
            db: fontdb::Database::new(),
            resolve_cache: HashMap::new(),
            resolve_hits: 0,
            resolve_misses: 0,
        }
    }

    /// Registers an in-memory font.
    pub fn register_font_data(&mut self, data: Vec<u8>) -> Option<fontdb::ID> {
        let source = fontdb::Source::Binary(Arc::new(data));
        let ids = self.db.load_font_source(source);
        self.resolve_cache.clear();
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

    /// Resolves a font style to a face, cached by family/weight/italic.
    pub fn resolve_face(&mut self, font: &CanvasFont) -> Option<fontdb::ID> {
        let key = (
            font.family.to_ascii_lowercase(),
            font.weight,
            font.italic,
        );
        if let Some(cached) = self.resolve_cache.get(&key) {
            self.resolve_hits += 1;
            return *cached;
        }
        self.resolve_misses += 1;
        let family = match key.0.as_str() {
            "" | "sans-serif" | "system-ui" => fontdb::Family::SansSerif,
            "serif" => fontdb::Family::Serif,
            "monospace" | "mono" => fontdb::Family::Monospace,
            "cursive" => fontdb::Family::Cursive,
            "fantasy" => fontdb::Family::Fantasy,
            _ => fontdb::Family::Name(font.family.as_str()),
        };
        let weight = fontdb::Weight(font.weight.clamp(100, 900));
        let style = if font.italic {
            fontdb::Style::Italic
        } else {
            fontdb::Style::Normal
        };
        let mut id = self.db.query(&fontdb::Query {
            families: &[family.clone()],
            weight,
            stretch: fontdb::Stretch::Normal,
            style,
        });
        if id.is_none() && !matches!(family, fontdb::Family::SansSerif) {
            id = self.db.query(&fontdb::Query {
                families: &[fontdb::Family::SansSerif],
                weight,
                stretch: fontdb::Stretch::Normal,
                style,
            });
        }
        if id.is_none() {
            id = self.db.faces().next().map(|f| f.id);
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

    /// Shapes and measures a single line of text.
    pub fn layout(&mut self, font: &CanvasFont, text: &str) -> TextLayout {
        let size = font.size.max(0.0);
        let sanitized: String = text
            .chars()
            .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
            .collect();
        let Some(face) = self.resolve_face(font) else {
            return self.fallback_layout(size, &sanitized);
        };
        let metrics = self
            .metrics(face, size)
            .unwrap_or_else(|| FontMetrics::fallback(size));
        let mut glyphs = Vec::new();
        let mut width = 0.0f32;
        if !sanitized.is_empty() {
            self.db.with_face_data(face, |data, index| {
                let Some(font_ref) = swash::FontRef::from_index(data, index as usize) else {
                    return;
                };
                let mut ctx = swash::shape::ShapeContext::new();
                let mut shaper = ctx
                    .builder(font_ref)
                    .script(swash::text::Script::Latin)
                    .direction(swash::shape::Direction::LeftToRight)
                    .size(size)
                    .build();
                shaper.add_str(&sanitized);
                shaper.shape_with(|cluster| {
                    let cluster_start = cluster.source.start;
                    for g in cluster.glyphs {
                        glyphs.push(ShapedGlyph {
                            glyph_id: g.id,
                            x: width + g.x,
                            y: g.y,
                            advance: g.advance,
                            cluster: cluster_start,
                            font: Some(face),
                        });
                        width += g.advance;
                    }
                });
            });
        }
        TextLayout {
            width: width.max(0.0),
            height: metrics.ascent + metrics.descent,
            glyphs,
            metrics,
            face: Some(face),
            fallback: false,
        }
    }

    fn fallback_layout(&self, size: f32, text: &str) -> TextLayout {
        let metrics = FontMetrics::fallback(size);
        let mut glyphs = Vec::new();
        let mut pen = 0.0f32;
        for (cluster, ch) in text.chars().enumerate() {
            let advance = if ch == ' ' { size * 0.25 } else { size * 0.5 };
            glyphs.push(ShapedGlyph {
                glyph_id: ch as u16,
                x: pen,
                y: 0.0,
                advance,
                cluster: cluster as u32,
                font: None,
            });
            pen += advance;
        }
        TextLayout {
            width: pen,
            height: metrics.ascent + metrics.descent,
            glyphs,
            metrics,
            face: None,
            fallback: true,
        }
    }

    /// Converts a shaped layout into a tiny-skia path relative to the text
    /// origin (baseline start at `0, 0`). `x_scale` condenses/stretches the
    /// glyphs horizontally (`fillText`/`strokeText` `maxWidth` argument).
    pub fn text_to_path(
        &self,
        layout: &TextLayout,
        font_size: f32,
        x_scale: f32,
    ) -> Option<Path> {
        if layout.glyphs.is_empty() {
            return None;
        }
        let mut builder = PathBuilder::new();
        if layout.fallback || layout.face.is_none() {
            let metrics = layout.metrics;
            for glyph in &layout.glyphs {
                let ch = char::from_u32(glyph.glyph_id as u32).unwrap_or(' ');
                if ch == ' ' {
                    continue;
                }
                let x0 = glyph.x * x_scale;
                let x1 = (glyph.x + glyph.advance * 0.72) * x_scale;
                let top = -metrics.ascent * 0.85;
                let bottom = -metrics.descent * 0.2;
                builder.move_to(x0, top);
                builder.line_to(x1, top);
                builder.line_to(x1, bottom);
                builder.line_to(x0, bottom);
                builder.close();
            }
            return builder.finish();
        }
        self.build_outlines(layout, x_scale, font_size.max(0.0), &mut builder);
        builder.finish()
    }

    fn build_outlines(
        &self,
        layout: &TextLayout,
        x_scale: f32,
        size: f32,
        builder: &mut PathBuilder,
    ) {
        let Some(face) = layout.face else {
            return;
        };
        let _ = self.db.with_face_data(face, |data, index| {
            let Some(font_ref) = swash::FontRef::from_index(data, index as usize) else {
                return;
            };
            let mut scale_ctx = swash::scale::ScaleContext::new();
            let mut scaler = scale_ctx.builder(font_ref).hint(true).size(size).build();
            let mut outline = swash::scale::outline::Outline::new();
            for glyph in &layout.glyphs {
                if !scaler.scale_outline_into(glyph.glyph_id, &mut outline) {
                    continue;
                }
                let ox = glyph.x * x_scale;
                let oy = glyph.y;
                for layer_index in 0..outline.len() {
                    let Some(layer) = outline.get(layer_index) else {
                        continue;
                    };
                    let points = layer.points();
                    let verbs = layer.verbs();
                    let mut pi = 0usize;
                    for verb in verbs {
                        match *verb {
                            Verb::MoveTo => {
                                if let Some(p) = points.get(pi) {
                                    builder.move_to(ox + p.x * x_scale, oy - p.y);
                                }
                                pi += 1;
                            }
                            Verb::LineTo => {
                                if let Some(p) = points.get(pi) {
                                    builder.line_to(ox + p.x * x_scale, oy - p.y);
                                }
                                pi += 1;
                            }
                            Verb::QuadTo => {
                                if let (Some(c), Some(p)) = (points.get(pi), points.get(pi + 1)) {
                                    builder.quad_to(
                                        ox + c.x * x_scale,
                                        oy - c.y,
                                        ox + p.x * x_scale,
                                        oy - p.y,
                                    );
                                }
                                pi += 2;
                            }
                            Verb::CurveTo => {
                                if let (Some(c1), Some(c2), Some(p)) = (
                                    points.get(pi),
                                    points.get(pi + 1),
                                    points.get(pi + 2),
                                ) {
                                    builder.cubic_to(
                                        ox + c1.x * x_scale,
                                        oy - c1.y,
                                        ox + c2.x * x_scale,
                                        oy - c2.y,
                                        ox + p.x * x_scale,
                                        oy - p.y,
                                    );
                                }
                                pi += 3;
                            }
                            Verb::Close => builder.close(),
                        }
                    }
                }
            }
        });
    }
}

/// Computes Canvas 2D text metrics from a shaped layout.
pub fn metrics_from_layout(layout: &TextLayout, font_size: f32) -> crate::types::CanvasTextMetrics {
    let ascent = layout.metrics.ascent;
    let descent = layout.metrics.descent;
    let width = layout.width;
    let _ = font_size;
    crate::types::CanvasTextMetrics {
        width,
        actual_bounding_box_left: 0.0,
        actual_bounding_box_right: width,
        actual_bounding_box_ascent: ascent,
        actual_bounding_box_descent: descent,
        font_bounding_box_ascent: ascent,
        font_bounding_box_descent: descent,
    }
}
