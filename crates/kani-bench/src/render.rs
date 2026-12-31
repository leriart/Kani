// SPDX-License-Identifier: AGPL-3.0-only
//! Headless wgpu offscreen rendering benchmark.

use std::io::Cursor;
use std::time::Instant;

use kani_render::{
    Border, Color, Effect, Gradient, GradientStop, HorizontalAlignment, ImageFit, ImageSource,
    NodeKind, RenderStats, Renderer, Scene, ShapePath, Stroke, TextStyle, VerticalAlignment,
};
use serde::{Deserialize, Serialize};

use crate::env::{median, AdapterInfoReport};

/// Serialized subset/all fields of [`RenderStats`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RenderStatsReport {
    pub nodes: usize,
    pub visible_nodes: usize,
    pub draw_calls: usize,
    pub textures: usize,
    pub texture_bytes: u64,
    pub vram_estimate_bytes: u64,
    pub glyph_cache_hits: u64,
    pub glyph_cache_misses: u64,
    pub glyph_cache_bytes: u64,
    pub glyph_cache_peak_bytes: u64,
    pub glyph_cache_evictions: u64,
    pub glyph_atlas_entries: usize,
    pub glyph_atlas_pages: u32,
    pub glyph_atlas_bytes: u64,
    pub glyph_atlas_peak_bytes: u64,
    pub glyph_atlas_evictions: u64,
    pub glyph_atlas_clears: u64,
    pub image_cache_hits: u64,
    pub image_cache_misses: u64,
    pub image_cache_entries: usize,
    pub image_cache_bytes: u64,
    pub image_cache_peak_bytes: u64,
    pub image_cache_evictions: u64,
    pub texture_cache_hits: u64,
    pub texture_cache_misses: u64,
    pub texture_cache_bytes: u64,
    pub texture_cache_entries: usize,
    pub texture_cache_evictions: u64,
    pub layers_acquired: u64,
    pub layers_recycled: u64,
    pub layer_pool_bytes: u64,
    pub video_frames_uploaded: u64,
    pub video_textures_released: u64,
    pub font_resolve_cache_entries: usize,
    pub font_resolve_cache_evictions: u64,
    pub rss_bytes: u64,
}

impl From<&RenderStats> for RenderStatsReport {
    fn from(stats: &RenderStats) -> Self {
        Self {
            nodes: stats.nodes,
            visible_nodes: stats.visible_nodes,
            draw_calls: stats.draw_calls,
            textures: stats.textures,
            texture_bytes: stats.texture_bytes,
            vram_estimate_bytes: stats.vram_estimate_bytes,
            glyph_cache_hits: stats.glyph_cache_hits,
            glyph_cache_misses: stats.glyph_cache_misses,
            glyph_cache_bytes: stats.glyph_cache_bytes,
            glyph_cache_peak_bytes: stats.glyph_cache_peak_bytes,
            glyph_cache_evictions: stats.glyph_cache_evictions,
            glyph_atlas_entries: stats.glyph_atlas_entries,
            glyph_atlas_pages: stats.glyph_atlas_pages,
            glyph_atlas_bytes: stats.glyph_atlas_bytes,
            glyph_atlas_peak_bytes: stats.glyph_atlas_peak_bytes,
            glyph_atlas_evictions: stats.glyph_atlas_evictions,
            glyph_atlas_clears: stats.glyph_atlas_clears,
            image_cache_hits: stats.image_cache_hits,
            image_cache_misses: stats.image_cache_misses,
            image_cache_entries: stats.image_cache_entries,
            image_cache_bytes: stats.image_cache_bytes,
            image_cache_peak_bytes: stats.image_cache_peak_bytes,
            image_cache_evictions: stats.image_cache_evictions,
            texture_cache_hits: stats.texture_cache_hits,
            texture_cache_misses: stats.texture_cache_misses,
            texture_cache_bytes: stats.texture_cache_bytes,
            texture_cache_entries: stats.texture_cache_entries,
            texture_cache_evictions: stats.texture_cache_evictions,
            layers_acquired: stats.layers_acquired,
            layers_recycled: stats.layers_recycled,
            layer_pool_bytes: stats.layer_pool_bytes,
            video_frames_uploaded: stats.video_frames_uploaded,
            video_textures_released: stats.video_textures_released,
            font_resolve_cache_entries: stats.font_resolve_cache_entries,
            font_resolve_cache_evictions: stats.font_resolve_cache_evictions,
            rss_bytes: stats.rss_bytes,
        }
    }
}

/// Renderer-side cache resident/peak bytes summary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderCacheReport {
    pub cached_bytes: u64,
    pub image_texture_count: usize,
    pub image_texture_bytes: u64,
    pub layer_pool_len: usize,
    pub layer_pool_bytes: u64,
}

/// Headless rendering benchmark result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderSection {
    pub available: bool,
    pub skip_reason: Option<String>,
    pub adapter: Option<AdapterInfoReport>,
    pub width: u32,
    pub height: u32,
    pub frames_per_run: usize,
    pub runs: usize,
    pub scene_nodes: usize,
    pub first_frame_ms: f64,
    pub runs_ms_per_frame: Vec<f64>,
    pub ms_per_frame_median: f64,
    pub fps: f64,
    pub draw_calls: usize,
    pub textures: usize,
    pub texture_bytes: u64,
    pub vram_estimate_bytes: u64,
    pub rss_bytes: u64,
    pub stats: RenderStatsReport,
    pub caches: RenderCacheReport,
}

impl RenderSection {
    fn unavailable(reason: String, width: u32, height: u32, frames: usize, runs: usize) -> Self {
        Self {
            available: false,
            skip_reason: Some(reason),
            adapter: None,
            width,
            height,
            frames_per_run: frames,
            runs,
            scene_nodes: 0,
            first_frame_ms: 0.0,
            runs_ms_per_frame: Vec::new(),
            ms_per_frame_median: 0.0,
            fps: 0.0,
            draw_calls: 0,
            textures: 0,
            texture_bytes: 0,
            vram_estimate_bytes: 0,
            rss_bytes: 0,
            stats: RenderStatsReport::default(),
            caches: RenderCacheReport::default(),
        }
    }
}

pub(crate) fn adapter_report(renderer: &Renderer) -> AdapterInfoReport {
    let info = renderer.adapter_info();
    AdapterInfoReport {
        name: info.name.clone(),
        vendor: info.vendor,
        device: info.device,
        backend: format!("{:?}", info.backend),
        device_type: format!("{:?}", info.device_type),
        driver: info.driver.clone(),
        driver_info: info.driver_info.clone(),
    }
}

pub(crate) fn cache_report(renderer: &Renderer) -> RenderCacheReport {
    RenderCacheReport {
        cached_bytes: renderer.cached_bytes(),
        image_texture_count: renderer.image_texture_count(),
        image_texture_bytes: renderer.image_texture_bytes(),
        layer_pool_len: renderer.layer_pool_len(),
        layer_pool_bytes: renderer.layer_pool_bytes(),
    }
}

/// Deterministic encoded PNG tile used by image nodes in the scene.
pub(crate) fn tile_png(index: usize, size: u32) -> Vec<u8> {
    use image::{ImageFormat, Rgba, RgbaImage};
    let img = RgbaImage::from_fn(size, size, |x, y| {
        let r = ((x * 255 / size.max(1)) as u8).wrapping_add((index * 31) as u8);
        let g = ((y * 255 / size.max(1)) as u8).wrapping_add((index * 17) as u8);
        let b = (60 + index as u8 * 37).wrapping_add(((x + y) % 64) as u8);
        Rgba([r, g, b, 255])
    });
    let mut bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .expect("in-memory PNG encoding succeeds");
    bytes
}

pub(crate) fn push_text(scene: &mut Scene, text: &str, x: f32, y: f32, size: f32, color: Color) {
    let style = TextStyle::new(size)
        .family("sans-serif")
        .align(HorizontalAlignment::Left, VerticalAlignment::Top);
    let node = scene.push_node(
        None,
        NodeKind::Text {
            text: text.to_string(),
            style,
            color,
        },
    );
    scene.set_size(node, 520.0, size * 1.5);
    scene.set_translation(node, x, y);
}

pub(crate) fn push_image(scene: &mut Scene, index: usize, x: f32, y: f32, size: f32) {
    let png = tile_png(index, 64);
    let node = scene.push_node(
        None,
        NodeKind::Image {
            source: ImageSource::from_bytes(format!("bench-tile-{index}"), png),
            fit: ImageFit::Cover,
        },
    );
    scene.set_size(node, size, size);
    scene.set_translation(node, x, y);
}

/// Build a representative shell-like scene with rects, gradients, text, images,
/// shapes and an offscreen effect.
pub(crate) fn representative_scene(width: u32, height: u32) -> Scene {
    let mut scene = Scene::new();
    let w = width as f32;
    let h = height as f32;
    let bg = scene.push_node(
        None,
        NodeKind::Rect {
            color: Color::rgb(15, 23, 42),
            radius: 0.0,
            border: None,
            gradient: Some(Gradient::Linear {
                start: [0.0, 0.0],
                end: [w, h],
                stops: vec![
                    GradientStop::new(0.0, Color::rgb(15, 23, 42)),
                    GradientStop::new(0.5, Color::rgb(30, 41, 80)),
                    GradientStop::new(1.0, Color::rgb(8, 47, 73)),
                ],
            }),
        },
    );
    scene.set_size(bg, w, h);

    // Panel cards / bars: solid, rounded, bordered and gradient rects.
    for row in 0..4 {
        for col in 0..10 {
            if row == 3 && col > 6 {
                continue;
            }
            let gradient = (row + col) % 3 == 0;
            let border = if (row + col) % 4 == 0 {
                Some(Border::new(1.5, Color::rgb(148, 163, 184)))
            } else {
                None
            };
            let color = Color::rgb(
                (59 + col * 13) as u8,
                (130 + row * 19) as u8,
                (246u16.saturating_sub((row * 17 + col * 9) as u16)) as u8,
            );
            let node = scene.push_node(
                None,
                NodeKind::Rect {
                    color,
                    radius: if (row + col) % 2 == 0 { 10.0 } else { 4.0 },
                    border,
                    gradient: gradient.then(|| Gradient::Linear {
                        start: [0.0, 0.0],
                        end: [120.0, 48.0],
                        stops: vec![
                            GradientStop::new(0.0, Color::rgb(56, 189, 248)),
                            GradientStop::new(1.0, Color::rgb(139, 92, 246)),
                        ],
                    }),
                },
            );
            scene.set_size(node, 108.0, 44.0);
            scene.set_translation(node, 24.0 + col as f32 * 122.0, 72.0 + row as f32 * 58.0);
        }
    }

    push_text(
        &mut scene,
        "Kani benchmark scene — wgpu / QML / Rust",
        28.0,
        22.0,
        24.0,
        Color::rgb(241, 245, 249),
    );
    for index in 0..10 {
        push_text(
            &mut scene,
            &format!(
                "Text row {:02}: the quick brown fox jumps over 13 lazy dogs.",
                index
            ),
            28.0,
            330.0 + index as f32 * 26.0,
            14.0 + (index % 3) as f32 * 2.0,
            Color::rgb(203, 213, 225),
        );
    }

    for index in 0..4 {
        push_image(
            &mut scene,
            index,
            860.0 + index as f32 * 96.0,
            330.0,
            84.0,
        );
    }

    let shape_path = ShapePath::new([20.0, 100.0])
        .line_to([130.0, 48.0])
        .line_to([150.0, 126.0])
        .line_to([64.0, 142.0])
        .close()
        .fill(Color::rgb(244, 114, 182))
        .stroke(Stroke::new(3.0, Color::rgb(251, 191, 36)));
    let shape = scene.push_node(
        None,
        NodeKind::Shape {
            paths: vec![shape_path],
        },
    );
    scene.set_size(shape, 160.0, 150.0);
    scene.set_translation(shape, 820.0, 520.0);

    // Effect node: wraps a small card and uses blur+shadow+composite layers.
    let group = scene.push_group(None);
    scene.set_size(group, 260.0, 130.0);
    scene.set_translation(group, 1020.0, 540.0);
    let card = scene.push_node(
        Some(group),
        NodeKind::Rect {
            color: Color::rgb(30, 64, 175),
            radius: 16.0,
            border: Some(Border::new(2.0, Color::rgb(191, 219, 254))),
            gradient: None,
        },
    );
    scene.set_size(card, 220.0, 92.0);
    scene.set_translation(card, 16.0, 14.0);
    let effect_text = scene.push_node(
        Some(group),
        NodeKind::Text {
            text: "MultiEffect shadow".to_string(),
            style: TextStyle::new(18.0),
            color: Color::rgb(248, 250, 252),
        },
    );
    scene.set_size(effect_text, 220.0, 40.0);
    scene.set_translation(effect_text, 28.0, 38.0);
    scene.set_effect(
        group,
        Some(Effect {
            blur_enabled: true,
            blur: 0.15,
            blur_max: 16.0,
            shadow_enabled: true,
            shadow_color: Color::BLACK,
            shadow_opacity: 0.65,
            shadow_blur: 0.15,
            shadow_offset: [6.0, 6.0],
            brightness: 0.0,
            contrast: 0.0,
            saturation: 1.1,
            colorization: 0.0,
            colorization_color: Color::WHITE,
        }),
    );

    scene
}

/// Benchmark offscreen rendering of the representative scene.
pub fn run_render(
    width: u32,
    height: u32,
    frames: usize,
    runs: usize,
) -> Result<RenderSection, String> {
    let width = width.max(1);
    let height = height.max(1);
    let frames = frames.max(1);
    let runs = runs.max(1);
    let mut renderer = match Renderer::new_headless(width, height) {
        Ok(renderer) => renderer,
        Err(error) => {
            return Ok(RenderSection::unavailable(
                error.to_string(),
                width,
                height,
                frames,
                runs,
            ));
        }
    };
    let adapter = adapter_report(&renderer);
    let scene = representative_scene(width, height);
    let scene_nodes = scene.len();

    let started = Instant::now();
    if let Err(error) = renderer.render(&scene) {
        return Ok(RenderSection::unavailable(
            format!("first frame failed: {error}"),
            width,
            height,
            frames,
            runs,
        ));
    }
    let first_frame_ms = started.elapsed().as_secs_f64() * 1000.0;

    let mut runs_ms_per_frame = Vec::with_capacity(runs);
    for _ in 0..runs {
        let started = Instant::now();
        for _ in 0..frames {
            if let Err(error) = renderer.render(&scene) {
                return Ok(RenderSection::unavailable(
                    format!("frame failed: {error}"),
                    width,
                    height,
                    frames,
                    runs,
                ));
            }
        }
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        runs_ms_per_frame.push(elapsed_ms / frames as f64);
    }
    let ms_per_frame_median = median(&runs_ms_per_frame);
    let fps = if ms_per_frame_median > 0.0 {
        1000.0 / ms_per_frame_median
    } else {
        0.0
    };
    let stats = renderer.stats().clone();
    let caches = cache_report(&renderer);
    let stats_report = RenderStatsReport::from(&stats);

    Ok(RenderSection {
        available: true,
        skip_reason: None,
        adapter: Some(adapter),
        width,
        height,
        frames_per_run: frames,
        runs,
        scene_nodes,
        first_frame_ms,
        runs_ms_per_frame,
        ms_per_frame_median,
        fps,
        draw_calls: stats.draw_calls,
        textures: stats.textures,
        texture_bytes: stats.texture_bytes,
        vram_estimate_bytes: stats.vram_estimate_bytes,
        rss_bytes: stats.rss_bytes,
        stats: stats_report,
        caches,
    })
}
