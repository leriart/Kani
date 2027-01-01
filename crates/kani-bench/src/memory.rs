// SPDX-License-Identifier: AGPL-3.0-only
//! Renderer memory/cache stress, bounds and reclamation benchmark.

use kani_render::{
    current_rss_bytes, Border, CacheBudget, Color, Effect, Gradient, GradientStop, ImageData,
    ImageFit, ImageSource, NodeKind, ReclaimMode, Renderer, Scene, TextStyle,
};
use serde::{Deserialize, Serialize};

use crate::env::AdapterInfoReport;
use crate::render::{
    adapter_report, cache_report, push_image, push_text, tile_png, RenderCacheReport,
    RenderStatsReport,
};

/// Renderer stats plus cache totals at one point in time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MemorySnapshot {
    pub stats: RenderStatsReport,
    pub caches: RenderCacheReport,
}

/// Stress / reclaim results under default cache budgets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryStressReport {
    pub width: u32,
    pub height: u32,
    pub nodes: usize,
    pub frames: usize,
    pub before_reclaim: MemorySnapshot,
    pub after_reclaim: MemorySnapshot,
    pub reclaim_freed_bytes: u64,
    pub cached_bytes_delta: u64,
}

/// Tight limits applied for the bounds phase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheLimitsReport {
    pub glyph_cache_max_entries: usize,
    pub glyph_cache_max_bytes: usize,
    pub atlas_size: u32,
    pub atlas_max_bytes: usize,
    pub image_max_bytes: u64,
    pub image_max_entries: usize,
    pub image_max_texture_bytes: u64,
    pub layer_pool_max_layers: usize,
    pub layer_pool_max_bytes: u64,
}

/// Bounds validation results.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryBoundsReport {
    pub width: u32,
    pub height: u32,
    pub nodes: usize,
    pub frames: usize,
    pub limits: CacheLimitsReport,
    pub before_reclaim: MemorySnapshot,
    pub after_reclaim: MemorySnapshot,
    pub reclaim_freed_bytes: u64,
    pub glyph_cache_within: bool,
    pub glyph_atlas_within: bool,
    pub image_cache_within: bool,
    pub texture_cache_within: bool,
    pub layer_pool_within: bool,
    pub within_limits: bool,
}

/// Repeated video-frame/effect/image churn with periodic trim. Counts and
/// GPU estimates must stay stable across cycles; RSS is reported as a delta
/// without a wall-clock threshold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemorySoakReport {
    pub width: u32,
    pub height: u32,
    pub cycles: usize,
    pub frames_per_cycle: usize,
    pub nodes: usize,
    pub baseline_textures: usize,
    pub max_textures: usize,
    pub baseline_texture_bytes: u64,
    pub max_texture_bytes: u64,
    pub baseline_vram_estimate_bytes: u64,
    pub max_vram_estimate_bytes: u64,
    pub texture_growth: usize,
    pub texture_bytes_growth: u64,
    pub vram_estimate_growth: u64,
    pub video_textures: usize,
    pub video_texture_max: usize,
    pub video_frames_uploaded: u64,
    pub video_frames_skipped: u64,
    pub layer_pool_bytes: u64,
    pub glyph_cache_within: bool,
    pub glyph_atlas_within: bool,
    pub image_cache_within: bool,
    pub texture_cache_within: bool,
    pub layer_pool_within: bool,
    pub video_within: bool,
    pub stable_counts: bool,
    pub rss_before_bytes: u64,
    pub rss_after_bytes: u64,
    pub rss_growth_bytes: u64,
    pub within_bounds: bool,
}

/// Memory/cache benchmark section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemorySection {
    pub available: bool,
    pub skip_reason: Option<String>,
    pub adapter: Option<AdapterInfoReport>,
    pub stress: Option<MemoryStressReport>,
    pub bounds: Option<MemoryBoundsReport>,
    #[serde(default)]
    pub soak: Option<MemorySoakReport>,
}

impl MemorySection {
    fn unavailable(reason: String) -> Self {
        Self {
            available: false,
            skip_reason: Some(reason),
            adapter: None,
            stress: None,
            bounds: None,
            soak: None,
        }
    }
}

fn build_stress_scene(width: u32, height: u32, quick: bool) -> Scene {
    let mut scene = Scene::new();
    let w = width as f32;
    let h = height as f32;
    let bg = scene.push_node(
        None,
        NodeKind::Rect {
            color: Color::rgb(10, 12, 20),
            radius: 0.0,
            border: None,
            gradient: Some(Gradient::Linear {
                start: [0.0, 0.0],
                end: [w, h],
                stops: vec![
                    GradientStop::new(0.0, Color::rgb(10, 12, 20)),
                    GradientStop::new(1.0, Color::rgb(35, 20, 60)),
                ],
            }),
        },
    );
    scene.set_size(bg, w, h);

    let text_nodes = if quick { 24 } else { 90 };
    for index in 0..text_nodes {
        let size = 9.0 + (index % 11) as f32 * 1.75;
        let line = format!(
            "glyph stress {index:03} ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz 0123456789 !@#$%^&*()[]{{}}"
        );
        let x = 16.0 + (index % 3) as f32 * 40.0;
        let y = 18.0 + (index % 24) as f32 * 24.0;
        push_text(
            &mut scene,
            &line,
            x,
            y,
            size,
            Color::rgb(226, 232, 240),
        );
    }

    for index in 0..4 {
        push_image(
            &mut scene,
            index,
            16.0 + index as f32 * 104.0,
            h - 112.0,
            96.0,
        );
    }

    let group = scene.push_group(None);
    scene.set_size(group, 280.0, 140.0);
    scene.set_translation(group, w - 320.0, h - 170.0);
    let card = scene.push_node(
        Some(group),
        NodeKind::Rect {
            color: Color::rgb(37, 99, 235),
            radius: 18.0,
            border: Some(Border::new(2.0, Color::rgb(191, 219, 254))),
            gradient: None,
        },
    );
    scene.set_size(card, 240.0, 100.0);
    scene.set_translation(card, 16.0, 16.0);
    let label = scene.push_node(
        Some(group),
        NodeKind::Text {
            text: "cache stress effect".to_string(),
            style: TextStyle::new(18.0),
            color: Color::rgb(248, 250, 252),
        },
    );
    scene.set_size(label, 230.0, 36.0);
    scene.set_translation(label, 28.0, 44.0);
    scene.set_effect(
        group,
        Some(Effect {
            blur_enabled: true,
            blur: 0.2,
            blur_max: 16.0,
            shadow_enabled: true,
            shadow_color: Color::BLACK,
            shadow_opacity: 0.6,
            shadow_blur: 0.2,
            shadow_offset: [5.0, 5.0],
            brightness: 0.0,
            contrast: 0.0,
            saturation: 1.05,
            colorization: 0.0,
            colorization_color: Color::WHITE,
        }),
    );
    scene
}

fn soak_video_frame(cycle: usize) -> ImageData {
    let mut rgba = Vec::with_capacity(32 * 24 * 4);
    for y in 0..24u32 {
        for x in 0..32u32 {
            rgba.push(((x * 7 + cycle as u32 * 13) & 0xff) as u8);
            rgba.push(((y * 11 + cycle as u32 * 5) & 0xff) as u8);
            rgba.push(((x + y + cycle as u32 * 17) & 0xff) as u8);
            rgba.push(255);
        }
    }
    ImageData {
        width: 32,
        height: 24,
        rgba,
    }
}

fn build_soak_scene(width: u32, height: u32, quick: bool) -> (Scene, kani_render::NodeId, kani_render::NodeId) {
    let mut scene = build_stress_scene(width, height, quick);
    let video = scene.push_node(
        None,
        NodeKind::Video {
            key: "soak-video".into(),
            frame: Some(soak_video_frame(0)),
            sequence: 1,
            fit: ImageFit::Fill,
        },
    );
    scene.set_size(video, 160.0, 120.0);
    scene.set_translation(video, 16.0, 16.0);
    let churn = scene.push_node(
        None,
        NodeKind::Image {
            source: ImageSource::from_bytes("soak-tile-0", tile_png(0, 64)),
            fit: ImageFit::Cover,
        },
    );
    scene.set_size(churn, 64.0, 64.0);
    scene.set_translation(churn, width.saturating_sub(84) as f32, 16.0);
    (scene, video, churn)
}

fn snapshot(renderer: &Renderer) -> MemorySnapshot {
    MemorySnapshot {
        stats: RenderStatsReport::from(renderer.stats()),
        caches: cache_report(renderer),
    }
}

/// Benchmark glyph/image/texture/layer cache stress, bounds and reclaim.
pub fn run_memory(width: u32, height: u32, quick: bool) -> Result<MemorySection, String> {
    let width = width.max(1);
    let height = height.max(1);
    let stress_frames = if quick { 1 } else { 2 };
    let bounds_frames = if quick { 1 } else { 2 };

    // Phase 1: default budgets, stress then hidden reclaim.
    let mut renderer = match Renderer::new_headless(width, height) {
        Ok(renderer) => renderer,
        Err(error) => return Ok(MemorySection::unavailable(error.to_string())),
    };
    let adapter = adapter_report(&renderer);
    let scene = build_stress_scene(width, height, quick);
    let nodes = scene.len();
    for _ in 0..stress_frames {
        if let Err(error) = renderer.render(&scene) {
            return Ok(MemorySection::unavailable(format!(
                "memory stress render failed: {error}"
            )));
        }
    }
    let before_reclaim = snapshot(&renderer);
    let reclaim_freed_bytes = renderer.reclaim(ReclaimMode::Hidden);
    let _ = renderer.render(&Scene::new());
    let after_reclaim = snapshot(&renderer);
    let cached_bytes_delta = before_reclaim
        .caches
        .cached_bytes
        .saturating_sub(after_reclaim.caches.cached_bytes);
    let stress = MemoryStressReport {
        width,
        height,
        nodes,
        frames: stress_frames,
        before_reclaim,
        after_reclaim,
        reclaim_freed_bytes,
        cached_bytes_delta,
    };

    // Phase 2: tight cache budgets should bound resident bytes and evict.
    let mut bounded = match Renderer::new_headless(width, height) {
        Ok(renderer) => renderer,
        Err(error) => return Ok(MemorySection::unavailable(error.to_string())),
    };
    let mut config = bounded.cache_config();
    config.glyph_cache_max_entries = 32;
    config.glyph_cache_max_bytes = 4 * 1024;
    config.atlas_size = 128;
    config.atlas_max_bytes = 128 * 128 * 4;
    config.image_budget = CacheBudget {
        max_bytes: 32 * 1024,
        max_entries: 2,
        max_texture_bytes: 64 * 1024,
    };
    config.layer_pool_max_layers = 2;
    config.layer_pool_max_bytes = 2 * 512 * 1024;
    bounded.configure_caches(config.clone());
    let limits = CacheLimitsReport {
        glyph_cache_max_entries: config.glyph_cache_max_entries,
        glyph_cache_max_bytes: config.glyph_cache_max_bytes,
        atlas_size: config.atlas_size,
        atlas_max_bytes: config.atlas_max_bytes,
        image_max_bytes: config.image_budget.max_bytes as u64,
        image_max_entries: config.image_budget.max_entries,
        image_max_texture_bytes: config.image_budget.max_texture_bytes,
        layer_pool_max_layers: config.layer_pool_max_layers,
        layer_pool_max_bytes: config.layer_pool_max_bytes,
    };
    let bounds_scene = build_stress_scene(width, height, quick);
    let bounds_nodes = bounds_scene.len();
    for _ in 0..bounds_frames {
        if let Err(error) = bounded.render(&bounds_scene) {
            return Ok(MemorySection::unavailable(format!(
                "cache bounds render failed: {error}"
            )));
        }
    }
    let bounds_before = snapshot(&bounded);
    let bounds_freed = bounded.reclaim(ReclaimMode::Hidden);
    let _ = bounded.render(&Scene::new());
    let bounds_after = snapshot(&bounded);
    let glyph_cache_within =
        bounds_before.stats.glyph_cache_bytes <= limits.glyph_cache_max_bytes as u64;
    let glyph_atlas_within =
        bounds_before.stats.glyph_atlas_bytes <= limits.atlas_max_bytes as u64;
    let image_cache_within = bounds_before.stats.image_cache_bytes <= limits.image_max_bytes;
    let texture_cache_within =
        bounds_before.stats.texture_cache_bytes <= limits.image_max_texture_bytes;
    let layer_pool_within = bounds_before.stats.layer_pool_bytes <= limits.layer_pool_max_bytes;
    let within_limits = glyph_cache_within
        && glyph_atlas_within
        && image_cache_within
        && texture_cache_within
        && layer_pool_within;
    let bounds = MemoryBoundsReport {
        width,
        height,
        nodes: bounds_nodes,
        frames: bounds_frames,
        limits,
        before_reclaim: bounds_before,
        after_reclaim: bounds_after,
        reclaim_freed_bytes: bounds_freed,
        glyph_cache_within,
        glyph_atlas_within,
        image_cache_within,
        texture_cache_within,
        layer_pool_within,
        within_limits,
    };

    // Phase 3: repeated video/image/effect churn with bounded caches.
    let mut soak_renderer = match Renderer::new_headless(width, height) {
        Ok(renderer) => renderer,
        Err(error) => return Ok(MemorySection::unavailable(error.to_string())),
    };
    let soak_config = soak_renderer.cache_config();
    let cycles = if quick { 3 } else { 6 };
    let frames_per_cycle = if quick { 2 } else { 3 };
    let (mut soak_scene, soak_video, soak_churn) =
        build_soak_scene(width, height, quick);
    let soak_nodes = soak_scene.len();
    let rss_before_bytes = current_rss_bytes();
    let mut baseline_textures = 0usize;
    let mut baseline_texture_bytes = 0u64;
    let mut baseline_vram_estimate_bytes = 0u64;
    let mut max_textures = 0usize;
    let mut max_texture_bytes = 0u64;
    let mut max_vram_estimate_bytes = 0u64;
    let mut final_stats = None;
    for cycle in 0..cycles {
        let source = ImageSource::from_bytes(
            format!("soak-tile-{}", cycle + 1),
            tile_png(cycle + 1, 64),
        );
        soak_scene.set_image_source(soak_churn, source);
        for frame in 0..frames_per_cycle {
            let sequence = (cycle * frames_per_cycle + frame + 2) as u64;
            soak_scene.set_video_frame(
                soak_video,
                Some(soak_video_frame(cycle * frames_per_cycle + frame)),
                sequence,
            );
            if let Err(error) = soak_renderer.render(&soak_scene) {
                return Ok(MemorySection::unavailable(format!(
                    "soak render failed: {error}"
                )));
            }
        }
        soak_renderer.reclaim(ReclaimMode::Trim);
        // Refresh the public stats snapshot after reclaim (render an empty
        // frame so the snapshot reflects only retained resources).
        let stats = match soak_renderer.render(&Scene::new()) {
            Ok(stats) => stats,
            Err(error) => {
                return Ok(MemorySection::unavailable(format!(
                    "soak trim render failed: {error}"
                )));
            }
        };
        if cycle == 0 {
            baseline_textures = stats.textures;
            baseline_texture_bytes = stats.texture_bytes;
            baseline_vram_estimate_bytes = stats.vram_estimate_bytes;
        }
        max_textures = max_textures.max(stats.textures);
        max_texture_bytes = max_texture_bytes.max(stats.texture_bytes);
        max_vram_estimate_bytes = max_vram_estimate_bytes.max(stats.vram_estimate_bytes);
        final_stats = Some(stats);
    }
    let rss_after_bytes = current_rss_bytes();
    let final_stats = final_stats.unwrap_or_default();
    let texture_growth = max_textures.saturating_sub(baseline_textures);
    let texture_bytes_growth = max_texture_bytes.saturating_sub(baseline_texture_bytes);
    let vram_estimate_growth =
        max_vram_estimate_bytes.saturating_sub(baseline_vram_estimate_bytes);
    let glyph_cache_within =
        final_stats.glyph_cache_bytes <= soak_config.glyph_cache_max_bytes as u64;
    let glyph_atlas_within =
        final_stats.glyph_atlas_bytes <= soak_config.atlas_max_bytes as u64;
    let image_cache_within =
        final_stats.image_cache_bytes <= soak_config.image_budget.max_bytes as u64;
    let texture_cache_within =
        final_stats.texture_cache_bytes <= soak_config.image_budget.max_texture_bytes;
    let layer_pool_within =
        final_stats.layer_pool_bytes <= soak_config.layer_pool_max_bytes;
    let video_textures = soak_renderer.video_texture_count();
    let video_within = video_textures <= soak_config.video_texture_max;
    let stable_counts =
        texture_growth == 0 && texture_bytes_growth == 0 && vram_estimate_growth == 0;
    let within_bounds = glyph_cache_within
        && glyph_atlas_within
        && image_cache_within
        && texture_cache_within
        && layer_pool_within
        && video_within
        && stable_counts;
    let soak = MemorySoakReport {
        width,
        height,
        cycles,
        frames_per_cycle,
        nodes: soak_nodes,
        baseline_textures,
        max_textures,
        baseline_texture_bytes,
        max_texture_bytes,
        baseline_vram_estimate_bytes,
        max_vram_estimate_bytes,
        texture_growth,
        texture_bytes_growth,
        vram_estimate_growth,
        video_textures,
        video_texture_max: soak_config.video_texture_max,
        video_frames_uploaded: final_stats.video_frames_uploaded,
        video_frames_skipped: final_stats.video_frames_skipped,
        layer_pool_bytes: final_stats.layer_pool_bytes,
        glyph_cache_within,
        glyph_atlas_within,
        image_cache_within,
        texture_cache_within,
        layer_pool_within,
        video_within,
        stable_counts,
        rss_before_bytes,
        rss_after_bytes,
        rss_growth_bytes: rss_after_bytes.saturating_sub(rss_before_bytes),
        within_bounds,
    };

    Ok(MemorySection {
        available: true,
        skip_reason: None,
        adapter: Some(adapter),
        stress: Some(stress),
        bounds: Some(bounds),
        soak: Some(soak),
    })
}
