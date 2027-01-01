// SPDX-License-Identifier: AGPL-3.0-only
//! Phase 2 GPU composition, layer recycling, shared context and video-path
//! snapshot tests.

use kani_render::{
    Border, ClipRect, Color, Effect, GpuShared, Gradient, ImageData, ImageFit, MaskDef, NodeKind,
    Renderer, Scene, Transform,
};
use std::sync::{Arc, Mutex};

static GPU_LOCK: Mutex<()> = Mutex::new(());

fn gpu_guard() -> std::sync::MutexGuard<'static, ()> {
    GPU_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn pixel(px: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [px[i], px[i + 1], px[i + 2], px[i + 3]]
}

fn headless(width: u32, height: u32) -> Option<Renderer> {
    match Renderer::new_headless(width, height) {
        Ok(renderer) => Some(renderer),
        Err(err) => {
            eprintln!("kani-render phase2: skipping GPU test ({err})");
            None
        }
    }
}

fn solid_rect(color: Color, radius: f32) -> NodeKind {
    NodeKind::Rect {
        color,
        radius,
        border: None,
        gradient: None,
    }
}

#[test]
fn rounded_clip_and_rounded_mask_snapshot() {
    let _g = gpu_guard();
    let Some(mut renderer) = headless(80, 80) else {
        return;
    };
    let mut scene = Scene::new();
    let group = scene.push_group(None);
    scene.set_size(group, 40.0, 40.0);
    assert!(scene.set_rounded_clip(group, Some(ClipRect::full(40.0, 40.0)), 16.0));
    let red = scene.push_node(Some(group), solid_rect(Color::rgb(255, 0, 0), 0.0));
    scene.set_size(red, 60.0, 60.0);

    let px = renderer.render_to_rgba(&scene).unwrap();
    assert!(
        renderer.diagnostics().is_empty(),
        "{:?}",
        renderer.diagnostics()
    );
    let center = pixel(&px, 80, 20, 20);
    assert!(center[0] > 240 && center[3] > 240, "center red: {center:?}");
    let corner = pixel(&px, 80, 1, 1);
    assert!(
        corner[3] < 16,
        "rounded clip top-left corner must be transparent: {corner:?}"
    );
    let inside_top = pixel(&px, 80, 20, 2);
    assert!(
        inside_top[0] > 200 && inside_top[3] > 200,
        "top edge red: {inside_top:?}"
    );
    let outside = pixel(&px, 80, 50, 20);
    assert_eq!(
        outside,
        [0, 0, 0, 0],
        "outside clip AABB must be transparent"
    );

    // Rounded alpha mask on a node.
    let mut masked_scene = Scene::new();
    let content = masked_scene.push_node(None, solid_rect(Color::rgb(0, 255, 0), 0.0));
    masked_scene.set_translation(content, 40.0, 40.0);
    masked_scene.set_size(content, 36.0, 36.0);
    let mut mask_scene = Scene::new();
    let mask_rect = mask_scene.push_node(None, solid_rect(Color::WHITE, 16.0));
    mask_scene.set_translation(mask_rect, 40.0, 40.0);
    mask_scene.set_size(mask_rect, 36.0, 36.0);
    assert!(masked_scene.set_mask(
        content,
        Some(MaskDef {
            scene: mask_scene,
            invert: false,
        })
    ));
    let mpx = renderer.render_to_rgba(&masked_scene).unwrap();
    let mcenter = pixel(&mpx, 80, 58, 58);
    assert!(
        mcenter[1] > 230 && mcenter[3] > 230,
        "mask center green: {mcenter:?}"
    );
    let mcorner = pixel(&mpx, 80, 41, 41);
    assert!(
        mcorner[3] < 24,
        "rounded mask corner should be clipped: {mcorner:?}"
    );
    let medge = pixel(&mpx, 80, 58, 41);
    assert!(
        medge[1] > 200 && medge[3] > 200,
        "mask top middle green: {medge:?}"
    );
    assert!(renderer.stats().layers_acquired >= 2);
}

#[test]
fn opacity_group_compositing_snapshot() {
    let _g = gpu_guard();
    let Some(mut renderer) = headless(60, 40) else {
        return;
    };
    let mut scene = Scene::new();
    let group = scene.push_group(None);
    scene.set_size(group, 60.0, 40.0);
    scene.set_opacity(group, 0.5);
    let red = scene.push_node(Some(group), solid_rect(Color::rgb(255, 0, 0), 0.0));
    scene.set_size(red, 36.0, 40.0);
    let blue = scene.push_node(Some(group), solid_rect(Color::rgb(0, 0, 255), 0.0));
    scene.set_translation(blue, 12.0, 0.0);
    scene.set_size(blue, 36.0, 40.0);

    let px = renderer.render_to_rgba(&scene).unwrap();
    // The transparent offscreen target stores premultiplied RGB, so a 0.5
    // opacity red rect has R=128, A=128.
    let left = pixel(&px, 60, 4, 20);
    assert!(
        left[0] > 118 && left[0] < 140 && left[2] < 12,
        "left red: {left:?}"
    );
    assert!(
        (left[3] as i32 - 128).abs() <= 4,
        "group opacity should give alpha ~128, got {left:?}"
    );
    let overlap = pixel(&px, 60, 20, 20);
    assert!(
        overlap[2] > 118 && overlap[2] < 140 && overlap[0] < 12,
        "overlap blue: {overlap:?}"
    );
    assert!(
        (overlap[3] as i32 - 128).abs() <= 4,
        "overlapping children must composite once under group opacity: {overlap:?}"
    );
    let right = pixel(&px, 60, 44, 20);
    assert!(
        right[2] > 118 && right[2] < 140 && (right[3] as i32 - 128).abs() <= 4,
        "right blue: {right:?}"
    );
    assert!(renderer.stats().layers_recycled + renderer.stats().layers_acquired >= 1);
}

#[test]
fn z_order_and_nested_transforms_snapshot() {
    let _g = gpu_guard();
    let Some(mut renderer) = headless(80, 80) else {
        return;
    };
    let mut scene = Scene::new();
    let root = scene.push_group(None);
    scene.set_translation(root, 10.0, 10.0);
    scene.set_scale(root, 2.0, 2.0);
    let low = scene.push_node(Some(root), solid_rect(Color::rgb(255, 0, 0), 0.0));
    scene.set_translation(low, 5.0, 5.0);
    scene.set_size(low, 10.0, 10.0);
    scene.set_z(low, 0);
    let high = scene.push_node(Some(root), solid_rect(Color::rgb(0, 255, 0), 0.0));
    scene.set_size(high, 10.0, 10.0);
    scene.set_z(high, 5);

    let px = renderer.render_to_rgba(&scene).unwrap();
    let overlap = pixel(&px, 80, 21, 21);
    assert!(
        overlap[1] > 220 && overlap[0] < 20,
        "higher z should win: {overlap:?}"
    );
    let low_only = pixel(&px, 80, 35, 35);
    assert!(
        low_only[0] > 220 && low_only[1] < 20,
        "lower z visible outside: {low_only:?}"
    );

    // Nested transforms: root T(5,5)S(2), child T(5,5)S(1.5) => world
    // origin (15,15), scale 3; leaf 4x4 covers 15..27 on both axes.
    let mut nested = Scene::new();
    let outer = nested.push_group(None);
    nested.set_translation(outer, 5.0, 5.0);
    nested.set_scale(outer, 2.0, 2.0);
    let inner = nested.push_group(Some(outer));
    nested.set_translation(inner, 5.0, 5.0);
    nested.set_scale(inner, 1.5, 1.5);
    let leaf = nested.push_node(Some(inner), solid_rect(Color::rgb(0, 200, 255), 0.0));
    nested.set_size(leaf, 4.0, 4.0);
    let npx = renderer.render_to_rgba(&nested).unwrap();
    let inside = pixel(&npx, 80, 20, 20);
    assert!(
        inside[1] > 150 && inside[2] > 200 && inside[3] > 230,
        "nested inside: {inside:?}"
    );
    let before = pixel(&npx, 80, 13, 13);
    assert_eq!(
        before,
        [0, 0, 0, 0],
        "before nested transform must be transparent"
    );
    let after = pixel(&npx, 80, 29, 29);
    assert_eq!(
        after,
        [0, 0, 0, 0],
        "after nested transform must be transparent"
    );
}

#[test]
fn fractional_scale_scene_snapshot_dpr_125_150() {
    let _g = gpu_guard();
    for (scale, target) in [(1.25_f32, 50_u32), (1.5_f32, 60_u32)] {
        let Some(mut renderer) = headless(target, target) else {
            return;
        };
        let mut scene = Scene::new();
        let rect = scene.push_node(None, solid_rect(Color::rgb(0, 255, 0), 0.0));
        scene.set_translation(rect, 10.0, 10.0);
        scene.set_size(rect, 20.0, 20.0);
        let scaled = scene.scaled(scale);
        let resolved = scaled.resolve();
        let bounds = resolved[0].world_bounds();
        assert!((bounds.x - 10.0 * scale).abs() < 0.01);
        assert!((bounds.width - 20.0 * scale).abs() < 0.01);

        let px = renderer.render_to_rgba(&scaled).unwrap();
        let center = pixel(&px, target, target / 2, target / 2);
        assert!(
            center[1] > 230 && center[3] > 230,
            "scale {scale} center: {center:?}"
        );
        let left = (10.0 * scale).floor() as u32;
        let top = (10.0 * scale).floor() as u32;
        let outside_left = pixel(&px, target, left.saturating_sub(2), target / 2);
        assert_eq!(outside_left, [0, 0, 0, 0], "scale {scale} left outside");
        let right = ((30.0 * scale).ceil() as u32).min(target - 1);
        let outside_right = pixel(&px, target, right, target / 2);
        assert_eq!(outside_right, [0, 0, 0, 0], "scale {scale} right outside");
        let inside_corner = pixel(&px, target, left + 2, top + 2);
        assert!(
            inside_corner[1] > 200 && inside_corner[3] > 200,
            "scale {scale} inside corner: {inside_corner:?}"
        );
    }
}

#[test]
fn shared_gpu_layers_pool_is_bounded_and_reused_across_windows() {
    let _g = gpu_guard();
    let shared = match GpuShared::new() {
        Ok(shared) => shared,
        Err(err) => {
            eprintln!("kani-render phase2: skipping shared pool test ({err})");
            return;
        }
    };
    let mut a = Renderer::new_headless_with_shared(&shared, 48, 48).unwrap();
    let mut b = Renderer::new_headless_with_shared(&shared, 48, 48).unwrap();
    assert!(std::ptr::eq(shared.sampler(), a.gpu_shared().sampler()));
    shared.set_layer_pool_limits(2, 2 * 48 * 48 * 4);

    let mut scene = Scene::new();
    let rect = scene.push_node(None, solid_rect(Color::rgb(255, 0, 0), 4.0));
    scene.set_size(rect, 32.0, 32.0);
    scene.set_translation(rect, 8.0, 8.0);
    scene.set_effect(
        rect,
        Some(Effect {
            blur_enabled: true,
            blur: 0.3,
            blur_max: 8.0,
            shadow_enabled: true,
            shadow_color: Color::rgb(0, 0, 255),
            shadow_offset: [2.0, 2.0],
            ..Default::default()
        }),
    );

    // Render repeatedly on both windows; pooled layers stay within the shared
    // bounds and textures do not grow frame over frame.
    let mut last_textures = 0usize;
    for frame in 0..8 {
        let target = if frame % 2 == 0 { &mut a } else { &mut b };
        let stats = target.render(&scene).unwrap();
        assert!(stats.layer_pool_bytes <= 2 * 48 * 48 * 4, "{stats:?}");
        assert!(
            shared.layer_pool_len() <= 2,
            "shared pool {}",
            shared.layer_pool_len()
        );
        if frame >= 4 {
            assert_eq!(
                stats.textures, last_textures,
                "texture count grew: {stats:?}"
            );
        }
        last_textures = stats.textures;
    }
    let sa = a.stats().clone();
    let sb = b.stats().clone();
    assert!(sa.layers_acquired >= 3);
    assert!(sb.layers_acquired >= 3);
    assert!(
        sa.layers_recycled + sb.layers_recycled >= 4,
        "{sa:?} {sb:?}"
    );
    assert_eq!(shared.layer_pool_bytes(), sa.layer_pool_bytes);
    assert_eq!(shared.layer_pool_bytes(), sb.layer_pool_bytes);

    // Explicit cross-window recycle: a released layer must be reusable by b.
    shared.set_layer_pool_limits(4, 4 * 48 * 48 * 4);
    let la = a.acquire_offscreen_layer(48, 48).unwrap();
    assert!(a.release_offscreen_layer(la));
    let before_b = b.stats().layers_recycled;
    let lb = b.acquire_offscreen_layer(48, 48).unwrap();
    b.render_to_layer(lb, &Scene::new()).unwrap();
    assert_eq!(b.stats().layers_recycled, before_b + 1);
    assert!(b.release_offscreen_layer(lb));
}

#[test]
fn shared_gpu_atlas_is_shared_between_windows() {
    let _g = gpu_guard();
    let shared = match GpuShared::new() {
        Ok(shared) => shared,
        Err(err) => {
            eprintln!("kani-render phase2: skipping shared atlas test ({err})");
            return;
        }
    };
    let mut a = Renderer::new_headless_with_shared(&shared, 96, 32).unwrap();
    let mut b = Renderer::new_headless_with_shared(&shared, 96, 32).unwrap();
    if a.fonts_mut().is_empty() {
        eprintln!("no system fonts, skipping shared atlas test");
        return;
    }
    let mut scene_a = Scene::new();
    let text_a = scene_a.push_node(
        None,
        NodeKind::Text {
            text: "Kani".into(),
            style: kani_render::TextStyle::new(20.0),
            color: Color::WHITE,
        },
    );
    scene_a.set_size(text_a, 96.0, 32.0);
    let mut scene_b = Scene::new();
    let text_b = scene_b.push_node(
        None,
        NodeKind::Text {
            text: "GPU".into(),
            style: kani_render::TextStyle::new(20.0),
            color: Color::WHITE,
        },
    );
    scene_b.set_size(text_b, 96.0, 32.0);
    a.render(&scene_a).unwrap();
    let entries_a = a.stats().glyph_atlas_entries;
    assert!(entries_a > 0);
    let atlas_bytes = a.stats().glyph_atlas_bytes;
    b.render(&scene_b).unwrap();
    let stats_b = b.stats().clone();
    assert!(stats_b.glyph_atlas_entries >= entries_a, "{stats_b:?}");
    assert_eq!(stats_b.glyph_atlas_bytes, atlas_bytes);
    assert_eq!(shared.pipeline_set_count(), 1);
    let (aw, ah) = shared.atlas_size();
    assert!(aw > 0 && aw == ah);
    assert_eq!(aw as u64 * ah as u64 * 4, atlas_bytes);
}

#[test]
fn frame_dirty_gating_and_video_unchanged_frame_skips_upload() {
    let _g = gpu_guard();
    let Some(mut renderer) = headless(32, 32) else {
        return;
    };
    let frame_pixels = |r: u8, g: u8, b: u8| ImageData {
        width: 4,
        height: 4,
        rgba: Arc::from(vec![r, g, b, 255].repeat(16).into_boxed_slice()),
    };
    let mut scene = Scene::new();
    let video = scene.push_node(
        None,
        NodeKind::Video {
            key: "clip".into(),
            frame: Some(frame_pixels(255, 0, 0)),
            sequence: 1,
            fit: ImageFit::Fill,
        },
    );
    scene.set_size(video, 32.0, 32.0);

    assert!(renderer.is_frame_dirty());
    let first = renderer
        .render_if_dirty(&scene)
        .unwrap()
        .expect("first frame");
    assert_eq!(first.video_frames_uploaded, 1);
    assert!(!renderer.is_frame_dirty());
    // Clean renderer skips uploads entirely.
    assert!(renderer.render_if_dirty(&scene).unwrap().is_none());
    assert_eq!(renderer.skipped_frames(), 1);
    assert_eq!(renderer.stats().video_frames_uploaded, 1);

    // Sequence changes but pixels are identical: reuse the binding and skip
    // the full-frame GPU upload.
    scene.set_video_frame(video, Some(frame_pixels(255, 0, 0)), 2);
    renderer.mark_frame_dirty();
    let second = renderer
        .render_if_dirty(&scene)
        .unwrap()
        .expect("second frame");
    assert_eq!(second.video_frames_uploaded, 1);
    assert_eq!(second.video_frames_skipped, 1);

    // Actually changed pixels upload in place (same texture count).
    scene.set_video_frame(video, Some(frame_pixels(0, 0, 255)), 3);
    renderer.mark_frame_dirty();
    let textures_before = renderer.stats().textures;
    let third = renderer
        .render_if_dirty(&scene)
        .unwrap()
        .expect("third frame");
    assert_eq!(third.video_frames_uploaded, 2);
    assert_eq!(third.textures, textures_before);
    let pixels = renderer.render_to_rgba(&scene).unwrap();
    let px = pixel(&pixels, 32, 16, 16);
    assert!(px[2] > 240 && px[0] < 10, "updated blue frame: {px:?}");
}

fn fd_count() -> Option<usize> {
    std::fs::read_dir("/proc/self/fd")
        .ok()
        .map(|entries| entries.count())
}

#[test]
fn repeated_video_texture_create_destroy_does_not_leak_fds() {
    let _g = gpu_guard();
    let Some(mut renderer) = headless(32, 32) else {
        return;
    };
    let before = fd_count();
    for i in 0..40u64 {
        let w = if i % 2 == 0 { 4 } else { 8 };
        let h = 4;
        let mut scene = Scene::new();
        let key = format!("video-{i}");
        let video = scene.push_node(
            None,
            NodeKind::Video {
                key: key.clone(),
                frame: Some(ImageData {
                    width: w,
                    height: h,
                    rgba: Arc::from(
                        vec![(i as u8).wrapping_mul(3), 40, 200, 255]
                            .repeat((w * h) as usize)
                            .into_boxed_slice(),
                    ),
                }),
                sequence: i + 1,
                fit: ImageFit::Fill,
            },
        );
        scene.set_size(video, 32.0, 32.0);
        renderer.render_to_rgba(&scene).unwrap();
        assert!(renderer.release_video_texture(&key));
        assert_eq!(renderer.video_texture_count(), 0);
    }
    if let (Some(before), Some(after)) = (before, fd_count()) {
        assert!(
            after <= before + 2,
            "video texture churn leaked fds: {before} -> {after}"
        );
    }
}

#[test]
fn gradient_border_and_clip_transform_composition_snapshot() {
    let _g = gpu_guard();
    let Some(mut renderer) = headless(80, 80) else {
        return;
    };
    let mut scene = Scene::new();
    let root = scene.push_group(None);
    scene.set_transform(
        root,
        Transform::identity().translation(8.0, 8.0).scale(2.0, 2.0),
    );
    assert!(scene.set_rounded_clip(root, Some(ClipRect::full(20.0, 20.0)), 4.0));
    let rect = scene.push_node(
        Some(root),
        NodeKind::Rect {
            color: Color::WHITE,
            radius: 2.0,
            border: Some(Border::new(1.0, Color::rgb(0, 255, 0))),
            gradient: Some(Gradient::Linear {
                start: [0.0, 0.0],
                end: [20.0, 0.0],
                stops: vec![
                    kani_render::GradientStop::new(0.0, Color::rgb(255, 0, 0)),
                    kani_render::GradientStop::new(1.0, Color::rgb(0, 0, 255)),
                ],
            }),
        },
    );
    scene.set_size(rect, 20.0, 20.0);
    let px = renderer.render_to_rgba(&scene).unwrap();
    let left = pixel(&px, 80, 12, 24);
    let right = pixel(&px, 80, 42, 24);
    assert!(
        left[0] > right[0],
        "gradient left redder: {left:?} {right:?}"
    );
    assert!(
        right[2] > left[2],
        "gradient right bluer: {left:?} {right:?}"
    );
    let outside = pixel(&px, 80, 50, 50);
    assert_eq!(
        outside,
        [0, 0, 0, 0],
        "scaled rounded clip outside transparent"
    );
}
