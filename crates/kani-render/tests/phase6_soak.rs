// SPDX-License-Identifier: AGPL-3.0-only
//! Phase 6 renderer churn/leak soak: repeated video frames, effects, shapes
//! and texture churn must keep GPU estimates, cache bytes and FDs bounded.

use kani_render::{
    Border, Color, Effect, FillRule, Gradient, GradientStop, ImageData, ImageFit, ImageSource,
    NodeKind, ReclaimMode, Renderer, Scene, ShapePath, Stroke,
};

fn fd_count() -> Option<usize> {
    std::fs::read_dir("/proc/self/fd")
        .ok()
        .map(|entries| entries.count())
}

fn png_tile(index: usize) -> Vec<u8> {
    let size = 32u32;
    let img = image::RgbaImage::from_fn(size, size, |x, y| {
        image::Rgba([
            ((x * 5 + index as u32 * 29) & 0xff) as u8,
            ((y * 3 + index as u32 * 11) & 0xff) as u8,
            ((x + y + index as u32 * 17) & 0xff) as u8,
            255,
        ])
    });
    let mut bytes = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut bytes),
        image::ImageFormat::Png,
    )
    .expect("png encode");
    bytes
}

fn video_frame(cycle: usize) -> ImageData {
    let mut rgba = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16u32 {
        for x in 0..16u32 {
            rgba.push(((x * 9 + cycle as u32 * 7) & 0xff) as u8);
            rgba.push(((y * 13 + cycle as u32) & 0xff) as u8);
            rgba.push(((x + y + cycle as u32 * 3) & 0xff) as u8);
            rgba.push(255);
        }
    }
    ImageData::new(16, 16, rgba)
}

fn soak_scene() -> (
    Scene,
    kani_render::NodeId,
    kani_render::NodeId,
    kani_render::NodeId,
) {
    let mut scene = Scene::new();
    let bg = scene.push_node(
        None,
        NodeKind::Rect {
            color: Color::rgb(12, 18, 32),
            radius: 0.0,
            border: None,
            gradient: Some(Gradient::Linear {
                start: [0.0, 0.0],
                end: [96.0, 64.0],
                stops: vec![
                    GradientStop::new(0.0, Color::rgb(12, 18, 32)),
                    GradientStop::new(1.0, Color::rgb(48, 24, 72)),
                ],
            }),
        },
    );
    scene.set_size(bg, 96.0, 64.0);
    let card = scene.push_node(
        None,
        NodeKind::Rect {
            color: Color::rgb(37, 99, 235),
            radius: 10.0,
            border: Some(Border::new(1.5, Color::rgb(191, 219, 254))),
            gradient: None,
        },
    );
    scene.set_translation(card, 8.0, 8.0);
    scene.set_size(card, 32.0, 24.0);
    scene.set_effect(
        card,
        Some(Effect {
            blur_enabled: true,
            blur: 0.2,
            blur_max: 8.0,
            shadow_enabled: true,
            shadow_color: Color::BLACK,
            shadow_opacity: 0.5,
            shadow_blur: 0.2,
            shadow_offset: [3.0, 3.0],
            brightness: 0.0,
            contrast: 0.0,
            saturation: 1.0,
            colorization: 0.0,
            colorization_color: Color::WHITE,
        }),
    );
    let shape = scene.push_node(
        None,
        NodeKind::Shape {
            paths: vec![
                ShapePath::new([44.0, 10.0])
                    .line_to([72.0, 16.0])
                    .line_to([62.0, 30.0])
                    .close()
                    .fill(Color::rgb(244, 114, 182))
                    .stroke(Stroke::new(2.0, Color::rgb(251, 191, 36)))
                    .fill_rule(FillRule::NonZero),
            ],
        },
    );
    scene.set_translation(shape, 0.0, 0.0);
    scene.set_size(shape, 80.0, 40.0);
    let video = scene.push_node(
        None,
        NodeKind::Video {
            key: "soak-clip".into(),
            frame: Some(video_frame(0)),
            sequence: 1,
            fit: ImageFit::Fill,
        },
    );
    scene.set_translation(video, 8.0, 36.0);
    scene.set_size(video, 24.0, 24.0);
    let churn = scene.push_node(
        None,
        NodeKind::Image {
            source: ImageSource::from_bytes("soak-tile-0", png_tile(0)),
            fit: ImageFit::Cover,
        },
    );
    scene.set_translation(churn, 66.0, 34.0);
    scene.set_size(churn, 24.0, 24.0);
    (scene, video, churn, shape)
}

#[test]
fn renderer_churn_soak_keeps_textures_vram_fds_and_layers_bounded() {
    let mut renderer = match Renderer::new_headless(96, 64) {
        Ok(renderer) => renderer,
        Err(err) => {
            eprintln!("skipping GPU soak test: no wgpu adapter ({err})");
            return;
        }
    };
    let (mut scene, video, churn, shape) = soak_scene();
    let before_fds = fd_count();
    let mut baseline: Option<(usize, u64, u64)> = None;
    let mut max_textures = 0usize;
    let mut max_texture_bytes = 0u64;
    let mut max_vram = 0u64;
    for cycle in 0..24usize {
        scene.set_video_frame(video, Some(video_frame(cycle)), cycle as u64 + 2);
        let source = ImageSource::from_bytes(format!("soak-tile-{cycle}"), png_tile(cycle));
        scene.set_image_source(churn, source);
        scene.set_translation(shape, (cycle % 3) as f32, 0.0);
        let stats = renderer.render(&scene).expect("soak render");
        assert!(stats.draw_calls > 0);
        assert!(stats.layers_recycled > 0 || cycle == 0);
        let stats = renderer.stats().clone();
        if cycle == 1 {
            baseline = Some((
                stats.textures,
                stats.texture_bytes,
                stats.vram_estimate_bytes,
            ));
        }
        max_textures = max_textures.max(stats.textures);
        max_texture_bytes = max_texture_bytes.max(stats.texture_bytes);
        max_vram = max_vram.max(stats.vram_estimate_bytes);
        // Drop unused churn textures/layers at cycle boundaries.
        renderer.reclaim(ReclaimMode::Trim);
        assert!(renderer.layer_pool_bytes() <= kani_render::gpu::DEFAULT_LAYER_POOL_MAX_BYTES);
        assert!(renderer.layer_pool_len() <= kani_render::gpu::DEFAULT_LAYER_POOL_MAX_LAYERS);
        assert!(renderer.video_texture_count() <= kani_render::gpu::DEFAULT_VIDEO_TEXTURE_MAX);
        assert_eq!(renderer.video_texture_count(), 1);
    }
    let (base_tex, base_bytes, base_vram) = baseline.expect("warmup baseline");
    assert!(
        max_textures <= base_tex,
        "texture count grew: {base_tex} -> {max_textures}"
    );
    assert!(
        max_texture_bytes <= base_bytes,
        "texture bytes grew: {base_bytes} -> {max_texture_bytes}"
    );
    assert!(
        max_vram <= base_vram,
        "vram estimate grew: {base_vram} -> {max_vram}"
    );
    let stats = renderer.stats().clone();
    assert!(stats.video_frames_uploaded >= 24);
    assert!(stats.video_frames_skipped == 0);
    assert!(
        renderer.cached_bytes()
            <= kani_render::gpu::DEFAULT_LAYER_POOL_MAX_BYTES
                + kani_render::image::CacheBudget::default().max_bytes as u64
                + 16 * 1024 * 1024
                + 4 * 1024 * 1024
    );
    // Hidden reclaim releases all GPU textures and pooled layers.
    renderer.on_hidden();
    let _ = renderer.render(&Scene::new());
    assert_eq!(renderer.image_texture_count(), 0);
    assert_eq!(renderer.video_texture_count(), 0);
    assert_eq!(renderer.layer_pool_len(), 0);
    drop(renderer);
    if let (Some(before), Some(after)) = (before_fds, fd_count()) {
        assert!(
            after <= before + 2,
            "renderer soak churn leaked fds: {before} -> {after}"
        );
    }
}
