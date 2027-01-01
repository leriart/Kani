//! Phase 2 headless snapshot tests for shapes/SVG, MultiEffect masks and GLSL
//! fallback translation.

use kani_render::{
    translate_glsl_fragment, Color, Effect, Gradient, GradientStop, MaskDef, NodeKind, Renderer,
    Scene, ShapePath, Stroke,
};

static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn gpu_guard() -> std::sync::MutexGuard<'static, ()> {
    GPU_LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

fn pixel(px: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [px[i], px[i + 1], px[i + 2], px[i + 3]]
}

#[test]
fn shape_dash_evenodd_and_svg_render_snapshot() {
    let _g = gpu_guard();
    let Ok(mut renderer) = Renderer::new_headless(100, 100) else {
        return;
    };
    let mut scene = Scene::new();
    // Even-odd ring (two contours in one ShapePath) in the top-left.
    let ring_path = ShapePath {
        start: [5.0, 5.0],
        commands: vec![
            kani_render::PathCommand::LineTo([45.0, 5.0]),
            kani_render::PathCommand::LineTo([45.0, 45.0]),
            kani_render::PathCommand::LineTo([5.0, 45.0]),
            kani_render::PathCommand::Close,
            kani_render::PathCommand::MoveTo([15.0, 15.0]),
            kani_render::PathCommand::LineTo([35.0, 15.0]),
            kani_render::PathCommand::LineTo([35.0, 35.0]),
            kani_render::PathCommand::LineTo([15.0, 35.0]),
            kani_render::PathCommand::Close,
        ],
        fill: Some(Color::rgb(255, 0, 0)),
        fill_gradient: None,
        stroke: None,
        fill_rule: kani_render::FillRule::EvenOdd,
    };
    let ring = scene.push_node(
        None,
        NodeKind::Shape {
            paths: vec![ring_path],
        },
    );
    scene.set_size(ring, 100.0, 100.0);

    // SVG path (smooth cubic + close) with a linear gradient.
    let svg_commands = kani_render::parse_svg_path("M 55 10 L 95 10 L 95 40 Q 75 55 55 40 Z");
    let svg = ShapePath {
        start: [0.0, 0.0],
        commands: svg_commands,
        fill: Some(Color::WHITE),
        fill_gradient: Some(Gradient::Linear {
            start: [55.0, 0.0],
            end: [95.0, 0.0],
            stops: vec![
                GradientStop::new(0.0, Color::rgb(0, 255, 0)),
                GradientStop::new(1.0, Color::rgb(0, 0, 255)),
            ],
        }),
        stroke: None,
        fill_rule: kani_render::FillRule::NonZero,
    };
    let svg_node = scene.push_node(None, NodeKind::Shape { paths: vec![svg] });
    scene.set_size(svg_node, 100.0, 100.0);

    // Dashed round-cap stroke across the bottom.
    let dashed = ShapePath::new([10.0, 80.0])
        .line_to([90.0, 80.0])
        .stroke(
            Stroke::new(6.0, Color::rgb(0, 255, 255))
                .cap(kani_render::LineCap::Round)
                .join(kani_render::LineJoin::Round)
                .dash(&[14.0, 10.0], 0.0),
        );
    let dash_node = scene.push_node(None, NodeKind::Shape { paths: vec![dashed] });
    scene.set_size(dash_node, 100.0, 100.0);

    let px = renderer.render_to_rgba(&scene).unwrap();
    assert!(renderer.diagnostics().is_empty(), "{:?}", renderer.diagnostics());
    let ring_px = pixel(&px, 100, 10, 10);
    assert!(ring_px[0] > 200 && ring_px[3] > 200, "ring {ring_px:?}");
    let hole_px = pixel(&px, 100, 25, 25);
    assert_eq!(hole_px, [0, 0, 0, 0], "even-odd hole must stay transparent");
    let grad_left = pixel(&px, 100, 60, 20);
    let grad_right = pixel(&px, 100, 90, 20);
    assert!(grad_left[1] > 120 && grad_left[2] < 120, "left green {grad_left:?}");
    assert!(grad_right[2] > 120 && grad_right[1] < 120, "right blue {grad_right:?}");
    let dash_on = pixel(&px, 100, 17, 80);
    assert!(dash_on[1] > 180 && dash_on[2] > 180, "dash {dash_on:?}");
    let dash_gap = pixel(&px, 100, 29, 80);
    assert!(dash_gap[3] < 40 || dash_gap[1] < 80, "dash gap {dash_gap:?}");
}

#[test]
fn multi_effect_mask_blur_shadow_color_adjust_snapshot() {
    let _g = gpu_guard();
    let Ok(mut renderer) = Renderer::new_headless(100, 80) else {
        return;
    };
    let mut scene = Scene::new();
    // Red content 80x40 at (0,0) with a mask covering x 20..60.
    let content = scene.push_node(
        None,
        NodeKind::Rect {
            color: Color::rgb(255, 0, 0),
            radius: 0.0,
            border: None,
            gradient: None,
        },
    );
    scene.set_size(content, 80.0, 40.0);
    scene.set_effect(
        content,
        Some(Effect {
            blur_enabled: true,
            blur: 0.35,
            blur_max: 10.0,
            shadow_enabled: true,
            shadow_color: Color::rgb(0, 0, 255),
            shadow_opacity: 0.8,
            shadow_blur: 0.0,
            shadow_offset: [0.0, 24.0],
            brightness: 0.0,
            contrast: 0.0,
            saturation: 1.0,
            colorization: 0.0,
            colorization_color: Color::WHITE,
        }),
    );
    // Mask scene: white rectangle x 20..60, y 0..40.
    let mut mask_scene = Scene::new();
    let mask_rect = mask_scene.push_node(
        None,
        NodeKind::Rect {
            color: Color::WHITE,
            radius: 0.0,
            border: None,
            gradient: None,
        },
    );
    mask_scene.set_translation(mask_rect, 20.0, 0.0);
    mask_scene.set_size(mask_rect, 40.0, 40.0);
    assert!(scene.set_mask(
        content,
        Some(MaskDef {
            scene: mask_scene,
            invert: false,
        })
    ));

    // Brightness/contrast/saturation effect on a green rect at (0,55).
    let adjusted = scene.push_node(
        None,
        NodeKind::Rect {
            color: Color::rgb(0, 200, 0),
            radius: 0.0,
            border: None,
            gradient: None,
        },
    );
    scene.set_translation(adjusted, 0.0, 55.0);
    scene.set_size(adjusted, 40.0, 20.0);
    scene.set_effect(
        adjusted,
        Some(Effect {
            blur_enabled: false,
            brightness: 0.15,
            contrast: 0.1,
            saturation: 0.8,
            colorization: 0.25,
            colorization_color: Color::WHITE,
            ..Default::default()
        }),
    );

    let px = renderer.render_to_rgba(&scene).unwrap();
    // Masked-out left/right must be transparent, middle red (blurred fringe
    // may leak slightly around the mask edges).
    let left = pixel(&px, 100, 4, 20);
    let middle = pixel(&px, 100, 40, 20);
    let right = pixel(&px, 100, 75, 20);
    assert_eq!(left, [0, 0, 0, 0], "masked left {left:?}");
    assert_eq!(right, [0, 0, 0, 0], "masked right {right:?}");
    assert!(middle[0] > 180 && middle[3] > 180, "mask center {middle:?}");
    // Shadow below content around y=50..65 at x=40.
    let shadow = pixel(&px, 100, 40, 60);
    assert!(shadow[2] > 80 && shadow[0] < 120, "shadow pixel {shadow:?}");
    // Adjusted green pixel should be brighter than source green (200).
    let adj = pixel(&px, 100, 20, 65);
    assert!(adj[1] > 160 && adj[3] > 200, "adjusted pixel {adj:?}");
}

#[test]
fn glsl_fragment_translation_renders_and_reports_errors() {
    let _g = gpu_guard();
    let glsl = r#"
        #version 450
        uniform float strength;
        uniform vec4 tint;
        uniform sampler2D source;
        varying vec2 qt_TexCoord0;
        void main() {
            vec4 tex = texture2D(source, qt_TexCoord0);
            gl_FragColor = vec4(tint.rgb * strength * tex.a, 1.0);
        }
    "#;
    let translated = translate_glsl_fragment(glsl).unwrap();
    assert_eq!(translated.uniforms.len(), 3);
    let Ok(mut renderer) = Renderer::new_headless(64, 64) else {
        return;
    };
    let mut scene = Scene::new();
    let shader = scene.push_node(
        None,
        NodeKind::Shader {
            wgsl: translated.wgsl,
            uniforms: vec![1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0],
        },
    );
    scene.set_size(shader, 64.0, 64.0);
    let px = renderer.render_to_rgba(&scene).unwrap();
    let c = pixel(&px, 64, 32, 32);
    assert!(c[1] > 100 && c[0] < 100 && c[3] > 200, "GLSL color {c:?}");
    assert!(renderer.diagnostics().is_empty(), "{:?}", renderer.diagnostics());

    let err = translate_glsl_fragment(
        "uniform mat4 bad; void main() { gl_FragColor = vec4(1.0); }",
    )
    .unwrap_err();
    assert!(err.message.contains("mat4"), "{}", err.message);
}
