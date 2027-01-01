// SPDX-License-Identifier: AGPL-3.0-only
use std::path::PathBuf;
use std::sync::Arc;

use kani_engine::{Color, HeadlessShell, NodeKind, QmlDocument};
use kani_render::ImageFit;

/// Serialize wgpu headless initialization across tests: some llvmpipe/Mesa
/// setups deadlock when several wgpu devices are created concurrently.
static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn gpu_guard() -> std::sync::MutexGuard<'static, ()> {
    GPU_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[test]
fn bridges_visual_qml_tree_to_scene_and_animation() {
    let mut document = QmlDocument::new();
    document
        .load_file(fixture("demo.qml"))
        .expect("fixture must load");
    assert!(
        document.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics()
    );

    let red = Color::parse("#ff0000").unwrap();
    let green = Color::parse("#00ff00").unwrap();

    let resolved = document.scene().resolve();
    assert!(
        resolved.len() >= 6,
        "expected root, rects, text, image and group"
    );

    // Root rectangle with border group.
    let root = resolved
        .iter()
        .find(|r| {
            matches!(
                r.kind,
                NodeKind::Rect {
                    border: Some(_),
                    ..
                }
            )
        })
        .expect("root rectangle with border");
    match root.kind {
        NodeKind::Rect { border, color, .. } => {
            assert_eq!(*color, Color::parse("#202020").unwrap());
            let border = border.expect("border");
            assert_eq!(border.width, 2.0);
            assert_eq!(border.color, Color::WHITE);
        }
        _ => unreachable!(),
    }

    // Animated red rectangle starts at x=10 and moves after a tick.
    let red_before = resolved
        .iter()
        .find_map(|r| match r.kind {
            NodeKind::Rect { color, .. } if *color == red => Some(r.transform.tx),
            _ => None,
        })
        .expect("red rectangle");
    assert!((red_before - 10.0).abs() < 0.01, "x={red_before}");

    document.tick(50.0);
    let resolved = document.scene().resolve();
    let red_after = resolved
        .iter()
        .find_map(|r| match r.kind {
            NodeKind::Rect { color, .. } if *color == red => Some(r.transform.tx),
            _ => None,
        })
        .expect("red rectangle after tick");
    assert!(red_after > red_before, "animation did not advance x");
    assert!(red_after < 51.0, "animation overshot: {red_after}");

    // Text with grouped font properties.
    let text = resolved
        .iter()
        .find_map(|r| match r.kind {
            NodeKind::Text { text, style, color } => Some((text, style, color)),
            _ => None,
        })
        .expect("text node");
    assert_eq!(text.0, "hi");
    assert_eq!(*text.2, green);
    assert!((text.1.font_size - 12.0).abs() < 0.01);

    // Relative image source is resolved against the QML file directory.
    let image = resolved
        .iter()
        .find_map(|r| match r.kind {
            NodeKind::Image { source, fit } => Some((source, *fit)),
            _ => None,
        })
        .expect("image node");
    assert!(image.0.cache_key().ends_with("tile.png"), "{:?}", image.0);
    assert_eq!(image.1, ImageFit::Fill);

    // Clipped, half-opaque group with z ordering.
    let group = resolved
        .iter()
        .find(|r| matches!(r.kind, NodeKind::Group))
        .expect("clipped group");
    assert!((group.opacity - 0.5).abs() < 0.001);
    let clip = group.clip.expect("clip rect");
    assert!((clip.x - 10.0).abs() < 0.01);
    assert!((clip.y - 40.0).abs() < 0.01);
    assert!((clip.width - 40.0).abs() < 0.01);
    assert!((clip.height - 20.0).abs() < 0.01);

    let blue = Color::parse("#0000ff").unwrap();
    let blue_index = resolved
        .iter()
        .position(|r| matches!(r.kind, NodeKind::Rect { color, .. } if *color == blue))
        .expect("blue rectangle");
    let item_index = resolved
        .iter()
        .position(|r| matches!(r.kind, NodeKind::Group))
        .unwrap();
    assert!(
        blue_index > item_index,
        "z ordering places group children last"
    );
}

#[test]
fn shader_effect_maps_wgsl_into_scene() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r#"
            import QtQuick
            Item {
                width: 40
                height: 40
                ShaderEffect {
                    width: 40
                    height: 40
                    wgsl: "fn vs_main() {}"
                }
            }
            "#,
        )
        .expect("shader document loads");
    let has_shader = document
        .scene()
        .resolve()
        .iter()
        .any(|r| matches!(r.kind, NodeKind::Shader { .. }));
    assert!(has_shader, "ShaderEffect node missing");
}

#[test]
fn headless_renderer_draws_rect_text_and_image() {
    let _gpu = gpu_guard();
    let mut shell = match HeadlessShell::new(160, 90) {
        Ok(shell) => shell,
        Err(err) => {
            eprintln!("skipping GPU test: no wgpu adapter ({err})");
            return;
        }
    };
    shell.load_file(fixture("demo.qml")).expect("fixture loads");
    let pixels = shell.render_rgba().expect("headless render");
    assert_eq!(pixels.len(), 160 * 90 * 4);

    let pixel = |x: u32, y: u32| -> [u8; 4] {
        let idx = ((y * 160 + x) * 4) as usize;
        [
            pixels[idx],
            pixels[idx + 1],
            pixels[idx + 2],
            pixels[idx + 3],
        ]
    };

    // Background interior (#202020).
    let bg = pixel(140, 80);
    assert!(
        bg[0] < 60 && bg[1] < 60 && bg[2] < 60 && bg[3] == 255,
        "{bg:?}"
    );

    // Red rectangle.
    let red = pixel(15, 15);
    assert!(red[0] > 200 && red[1] < 50 && red[2] < 50, "{red:?}");

    // Image tile: green (with a white pixel on the diagonal).
    let img = pixel(102, 15);
    assert!(
        img[1] > 120 && img[1] > img[0] + 60 && img[3] == 255,
        "{img:?}"
    );

    // Clipped blue rectangle: visible inside clip, absent outside.
    let inside = pixel(20, 45);
    assert!(
        inside[2] > inside[0] + 50 && inside[2] > inside[1] + 50,
        "inside clip: {inside:?}"
    );
    let outside = pixel(70, 50);
    assert!(
        outside[2] < 70 && outside[0] < 70,
        "outside clip: {outside:?}"
    );

    // Text region contains some green-dominant glyph pixels.
    let mut text_pixels = 0;
    for y in 55..85 {
        for x in 10..60 {
            let p = pixel(x, y);
            if p[1] > 140 && p[0] < 100 && p[2] < 100 {
                text_pixels += 1;
            }
        }
    }
    assert!(
        text_pixels > 5,
        "expected green text pixels, found {text_pixels}"
    );
}

#[test]
fn gradient_orientation_and_multiple_stops_map_to_scene() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 200
                height: 100
                Rectangle {
                    x: 0; y: 0; width: 100; height: 40
                    gradient: Gradient {
                        orientation: Gradient.Horizontal
                        GradientStop { position: 0; color: "#ff0000" }
                        GradientStop { position: 0.5; color: "#00ff00" }
                        GradientStop { position: 1; color: "#0000ff" }
                    }
                }
                Rectangle {
                    x: 0; y: 50; width: 100; height: 40
                    gradient: Gradient {
                        orientation: Gradient.Vertical
                        GradientStop { position: 0; color: "white" }
                        GradientStop { position: 1; color: "black" }
                    }
                }
            }
            "##,
        )
        .expect("gradient document loads");
    assert!(
        document.diagnostics().is_empty(),
        "{:?}",
        document.diagnostics()
    );
    let resolved = document.scene().resolve();
    let gradients: Vec<&kani_engine::Gradient> = resolved
        .iter()
        .filter_map(|r| match r.kind {
            NodeKind::Rect {
                gradient: Some(g), ..
            } => Some(g),
            _ => None,
        })
        .collect();
    assert_eq!(gradients.len(), 2);
    match gradients[0] {
        kani_engine::Gradient::Linear { start, end, stops } => {
            assert_eq!(*start, [0.0, 0.0]);
            assert_eq!(*end, [100.0, 0.0]);
            assert_eq!(stops.len(), 3);
            assert_eq!(stops[0].color, Color::parse("#ff0000").unwrap());
            assert_eq!(stops[1].color, Color::parse("#00ff00").unwrap());
            assert_eq!(stops[2].color, Color::parse("#0000ff").unwrap());
            assert!((stops[1].offset - 0.5).abs() < 1e-4);
        }
        other => panic!("expected linear gradient, got {other:?}"),
    }
    match gradients[1] {
        kani_engine::Gradient::Linear { start, end, stops } => {
            assert_eq!(*start, [0.0, 0.0]);
            assert_eq!(*end, [0.0, 40.0]);
            assert_eq!(stops.len(), 2);
        }
        other => panic!("expected vertical linear gradient, got {other:?}"),
    }
}

#[test]
fn shape_paths_map_fill_stroke_arcs_and_gradients() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            import QtQuick.Shapes
            Item {
                width: 100
                height: 100
                Shape {
                    x: 4; y: 6; width: 80; height: 60
                    preferredRendererType: Shape.CurveRenderer
                    ShapePath {
                        startX: 10; startY: 10
                        fillColor: "#ff0000"
                        strokeColor: "#00ff00"
                        strokeWidth: 3
                        capStyle: ShapePath.RoundCap
                        joinStyle: ShapePath.RoundJoin
                        PathLine { x: 70; y: 10 }
                        PathArc {
                            x: 70; y: 50
                            radiusX: 10; radiusY: 10
                            direction: PathArc.Clockwise
                            useLargeArc: false
                        }
                        PathMove { x: 10; y: 50 }
                        PathLine { x: 10; y: 10 }
                    }
                    ShapePath {
                        fillColor: "transparent"
                        strokeColor: "#0000ff"
                        strokeWidth: 2
                        fillGradient: LinearGradient {
                            x1: 0; y1: 0; x2: 80; y2: 0
                            GradientStop { position: 0; color: "#ffffff" }
                            GradientStop { position: 1; color: "#000000" }
                        }
                        PathAngleArc {
                            centerX: 40; centerY: 30
                            radiusX: 20; radiusY: 20
                            startAngle: -90; sweepAngle: 360
                        }
                    }
                }
                Shape {
                    width: 40; height: 40
                    ShapePath {
                        fillColor: "#00ff00"
                        PathSvg { path: "M 0 0 L 40 0 A 40 40 0 0 1 0 40 Z" }
                    }
                    ShapePath {
                        fillColor: "#abcdef"
                        PathPolyline { path: [[1, 2], [10, 20]] }
                    }
                }
            }
            "##,
        )
        .expect("shape document loads");
    assert!(
        document.diagnostics().is_empty(),
        "{:?}",
        document.diagnostics()
    );
    let resolved = document.scene().resolve();
    let shapes: Vec<&Vec<kani_engine::ShapePath>> = resolved
        .iter()
        .filter_map(|r| match r.kind {
            NodeKind::Shape { paths } => Some(paths),
            _ => None,
        })
        .collect();
    assert_eq!(shapes.len(), 2);
    let paths = shapes[0];
    assert_eq!(paths.len(), 2);
    assert_eq!(paths[0].start, [10.0, 10.0]);
    assert_eq!(paths[0].fill, Some(Color::parse("#ff0000").unwrap()));
    let stroke = paths[0].stroke.expect("stroke");
    assert_eq!(stroke.width, 3.0);
    assert_eq!(stroke.color, Color::parse("#00ff00").unwrap());
    assert_eq!(stroke.cap, kani_engine::LineCap::Round);
    assert_eq!(stroke.join, kani_engine::LineJoin::Round);
    assert!(
        paths[0]
            .commands
            .iter()
            .any(|c| matches!(c, kani_engine::PathCommand::LineTo(_)))
    );
    match paths[0]
        .commands
        .iter()
        .find_map(|c| match c {
            kani_engine::PathCommand::Arc { sweep, rx, .. } => Some((*sweep, *rx)),
            _ => None,
        })
        .expect("arc command")
    {
        (sweep, rx) => {
            assert!(sweep, "PathArc.Clockwise must set sweep");
            assert_eq!(rx, 10.0);
        }
    }
    assert!(
        paths[0]
            .commands
            .iter()
            .any(|c| matches!(c, kani_engine::PathCommand::MoveTo(_)))
    );
    assert!(matches!(
        paths[1].commands.first(),
        Some(kani_engine::PathCommand::AngleArc { .. })
    ));
    match &paths[1].fill_gradient {
        Some(kani_engine::Gradient::Linear { start, end, stops }) => {
            assert_eq!(*start, [0.0, 0.0]);
            assert_eq!(*end, [80.0, 0.0]);
            assert_eq!(stops.len(), 2);
        }
        other => panic!("expected linear fillGradient, got {other:?}"),
    }
    let second = shapes[1];
    assert_eq!(second.len(), 2);
    assert!(!second[0].commands.is_empty());
    assert!(!second[1].commands.is_empty());
}

#[test]
fn multi_effect_maps_layer_effect_and_standalone_source() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            import QtQuick.Effects
            Item {
                width: 100
                height: 100
                Rectangle {
                    id: glass
                    x: 10; y: 20; width: 40; height: 30
                    color: "#336699"
                    layer.enabled: true
                    layer.effect: MultiEffect {
                        blurEnabled: true
                        blur: 0.5
                        blurMax: 16
                        shadowEnabled: true
                        shadowColor: "#112233"
                        shadowOpacity: 0.4
                        shadowBlur: 0.5
                        shadowVerticalOffset: 3
                        brightness: 0.1
                    }
                }
                MultiEffect {
                    source: glass
                    x: 10; y: 20; width: 40; height: 30
                    shadowEnabled: true
                    shadowOpacity: 0.7
                    shadowVerticalOffset: 4
                    blurMax: 24
                }
            }
            "##,
        )
        .expect("effect document loads");
    let unexpected: Vec<String> = document
        .diagnostics()
        .into_iter()
        .filter(|d| !d.contains("on 'layer'"))
        .collect();
    assert!(unexpected.is_empty(), "{:?}", unexpected);
    let resolved = document.scene().resolve();
    let rect_effect = resolved
        .iter()
        .find(|r| matches!(r.kind, NodeKind::Rect { .. }))
        .and_then(|r| r.effect)
        .expect("layer.effect on rectangle");
    assert!(rect_effect.blur_enabled);
    assert!((rect_effect.blur - 0.5).abs() < 1e-4);
    assert_eq!(rect_effect.blur_max, 16.0);
    assert!(rect_effect.shadow_enabled);
    assert_eq!(rect_effect.shadow_color, Color::parse("#112233").unwrap());
    assert!((rect_effect.shadow_opacity - 0.4).abs() < 1e-4);
    assert_eq!(rect_effect.shadow_offset, [0.0, 3.0]);
    assert!((rect_effect.brightness - 0.1).abs() < 1e-4);

    let standalone = resolved
        .iter()
        .find(|r| matches!(r.kind, NodeKind::Group) && r.effect.is_some())
        .expect("standalone MultiEffect node");
    let effect = standalone.effect.unwrap();
    assert!(effect.shadow_enabled);
    assert!((effect.shadow_opacity - 0.7).abs() < 1e-4);
    assert_eq!(effect.shadow_offset, [0.0, 4.0]);
    assert_eq!(effect.blur_max, 24.0);
    // The source object is mirrored under the effect node, positioned
    // relative to the effect's own x/y.
    let children = document.scene().children(standalone.id);
    assert!(!children.is_empty(), "MultiEffect source clone missing");
    let clone = &document.scene().node(children[0]).unwrap();
    assert!(matches!(clone.kind, NodeKind::Rect { .. }));
    assert_eq!(clone.transform.translation, [0.0, 0.0]);
}

#[test]
fn shader_effect_uniforms_and_glsl_diagnostic() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 40
                height: 40
                ShaderEffect {
                    width: 40
                    height: 40
                    property real t: 0.5
                    property color tint: "#ff0000"
                    property var v: [1, 2]
                    wgsl: "fn vs_main() {}"
                }
            }
            "##,
        )
        .expect("shader document loads");
    let resolved = document.scene().resolve();
    let (wgsl, uniforms) = resolved
        .iter()
        .find_map(|r| match r.kind {
            NodeKind::Shader { wgsl, uniforms } => Some((wgsl, uniforms)),
            _ => None,
        })
        .expect("shader node");
    assert_eq!(wgsl, "fn vs_main() {}");
    assert_eq!(uniforms.len(), 7, "t + rgba + v[2]: {uniforms:?}");
    assert!((uniforms[0] - 0.5).abs() < 1e-5);
    assert!((uniforms[1] - 1.0).abs() < 1e-5);
    assert!((uniforms[4] - 1.0).abs() < 1e-5);
    assert_eq!(&uniforms[5..7], &[1.0, 2.0]);

    let mut glsl_doc = QmlDocument::new();
    glsl_doc
        .load_str(
            r#"
            import QtQuick
            Item {
                ShaderEffect {
                    width: 20; height: 20
                    vertexShader: "shader.vert.qsb"
                    fragmentShader: "shader.frag.qsb"
                }
            }
            "#,
        )
        .expect("glsl placeholder document loads");
    let has_shader = glsl_doc
        .scene()
        .resolve()
        .iter()
        .any(|r| matches!(r.kind, NodeKind::Shader { .. }));
    assert!(!has_shader);
    assert!(
        glsl_doc
            .diagnostics()
            .iter()
            .any(|d| d.contains("GLSL") && d.contains("not supported")),
        "diagnostics: {:?}",
        glsl_doc.diagnostics()
    );
}

#[test]
fn text_alignment_wrap_and_elide_map_to_style() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 100; height: 60
                Text {
                    x: 4; y: 4; width: 90; height: 40
                    text: "hello world"
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                    wrapMode: Text.WordWrap
                    elide: Text.ElideRight
                    maximumLineCount: 2
                    font.pixelSize: 14
                    font.letterSpacing: 1.5
                }
            }
            "##,
        )
        .expect("text document loads");
    assert!(
        document.diagnostics().is_empty(),
        "{:?}",
        document.diagnostics()
    );
    let style = document
        .scene()
        .resolve()
        .iter()
        .find_map(|r| match r.kind {
            NodeKind::Text { style, .. } => Some(style.clone()),
            _ => None,
        })
        .expect("text node");
    assert_eq!(
        style.horizontal_alignment,
        kani_engine::HorizontalAlignment::Center
    );
    assert_eq!(
        style.vertical_alignment,
        kani_engine::VerticalAlignment::Center
    );
    assert_eq!(style.wrap_mode, kani_engine::TextWrapMode::WordWrap);
    assert_eq!(style.elide, kani_engine::TextElideMode::ElideRight);
    assert_eq!(style.max_lines, Some(2));
    assert!((style.font_size - 14.0).abs() < 1e-4);
    assert!((style.letter_spacing - 1.5).abs() < 1e-4);
}

#[test]
fn video_and_animated_image_map_and_update_frames() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r#"
            import QtQuick
            import QtMultimedia
            Item {
                width: 96; height: 48
                Video {
                    x: 0; y: 0; width: 48; height: 48
                    source: "clip.mp4"
                    fillMode: Image.PreserveAspectCrop
                }
                AnimatedImage {
                    x: 48; y: 0; width: 48; height: 48
                    source: "anim.gif"
                    fillMode: Image.PreserveAspectFit
                }
                MediaPlayer { source: "clip.mp4" }
                VideoOutput { width: 10; height: 10 }
                Canvas { width: 10; height: 10 }
            }
            "#,
        )
        .expect("media document loads");
    assert!(
        document.diagnostics().is_empty(),
        "{:?}",
        document.diagnostics()
    );
    let red = kani_engine::ImageData {
        width: 2,
        height: 2,
        rgba: Arc::from(vec![255, 0, 0, 255].repeat(4).into_boxed_slice()),
    };
    let green = kani_engine::ImageData {
        width: 2,
        height: 2,
        rgba: Arc::from(vec![0, 255, 0, 255].repeat(4).into_boxed_slice()),
    };
    document.set_video_frame("clip.mp4", red.clone(), 1);
    let video = document
        .scene()
        .resolve()
        .iter()
        .find_map(|r| match r.kind {
            NodeKind::Video {
                key,
                frame,
                sequence,
                fit,
            } if key == "clip.mp4" => Some((frame.is_some(), *sequence, *fit)),
            _ => None,
        })
        .expect("video node");
    assert_eq!(video, (true, 1, ImageFit::Cover));
    // AnimatedImage falls back to an Image node until host frames arrive,
    // then maps to a Video node for the frame sequence.
    assert!(document.scene().resolve().iter().any(|r| matches!(
        r.kind,
        NodeKind::Image {
            fit: ImageFit::Contain,
            ..
        }
    )));
    document.set_video_frame("anim.gif", green.clone(), 5);
    let animated = document
        .scene()
        .resolve()
        .iter()
        .find_map(|r| match r.kind {
            NodeKind::Video {
                key,
                frame,
                sequence,
                fit,
            } if key == "anim.gif" => Some((frame.is_some(), *sequence, *fit)),
            _ => None,
        })
        .expect("animated video node");
    assert_eq!(animated, (true, 5, ImageFit::Contain));
    document.remove_video_frame("clip.mp4");
    let cleared = document
        .scene()
        .resolve()
        .iter()
        .find_map(|r| match r.kind {
            NodeKind::Video {
                key,
                frame,
                sequence,
                ..
            } if key == "clip.mp4" => Some((frame.is_some(), *sequence)),
            _ => None,
        })
        .expect("video node after remove");
    assert_eq!(cleared, (false, 0));
}

fn headless_shell(width: u32, height: u32) -> Option<HeadlessShell> {
    match HeadlessShell::new(width, height) {
        Ok(shell) => Some(shell),
        Err(err) => {
            eprintln!("skipping GPU test: no wgpu adapter ({err})");
            None
        }
    }
}

#[test]
fn headless_renderer_draws_qml_shape_gradient_and_effect() {
    let _gpu = gpu_guard();
    let Some(mut shell) = headless_shell(120, 80) else {
        return;
    };
    shell
        .load_str(
            r##"
            import QtQuick
            import QtQuick.Shapes
            import QtQuick.Effects
            Item {
                width: 120; height: 80
                Rectangle {
                    x: 0; y: 0; width: 60; height: 20
                    gradient: Gradient {
                        orientation: Gradient.Horizontal
                        GradientStop { position: 0; color: "#ff0000" }
                        GradientStop { position: 1; color: "#0000ff" }
                    }
                }
                Shape {
                    x: 0; y: 0; width: 60; height: 80
                    ShapePath {
                        fillColor: "#00ff00"
                        strokeColor: "transparent"
                        strokeWidth: 0
                        startX: 5; startY: 25
                        PathLine { x: 55; y: 25 }
                        PathLine { x: 5; y: 70 }
                    }
                }
                Rectangle {
                    x: 70; y: 10; width: 20; height: 20
                    color: "#ffff00"
                    layer.enabled: true
                    layer.effect: MultiEffect {
                        shadowEnabled: true
                        shadowColor: "#0000ff"
                        shadowOpacity: 1.0
                        shadowVerticalOffset: 16
                        shadowHorizontalOffset: 16
                        shadowBlur: 0.0
                        blurEnabled: false
                    }
                }
            }
            "##,
        )
        .expect("render document loads");
    let pixels = shell.render_rgba().expect("headless render");
    let px = |x: u32, y: u32| -> [u8; 4] {
        let idx = ((y * 120 + x) * 4) as usize;
        [
            pixels[idx],
            pixels[idx + 1],
            pixels[idx + 2],
            pixels[idx + 3],
        ]
    };
    let left = px(5, 10);
    let right = px(55, 10);
    assert!(left[0] > 200 && left[2] < 40, "gradient left {left:?}");
    assert!(right[2] > 200 && right[0] < 40, "gradient right {right:?}");
    let tri = px(15, 35);
    assert!(
        tri[1] > 200 && tri[0] < 40 && tri[3] > 200,
        "shape fill {tri:?}"
    );
    let empty = px(55, 70);
    assert_eq!(empty, [0, 0, 0, 0], "outside triangle {empty:?}");
    let rect = px(80, 20);
    assert!(
        rect[0] > 200 && rect[1] > 200 && rect[2] < 40,
        "effect content {rect:?}"
    );
    let shadow = px(100, 40);
    assert!(
        shadow[2] > 120 && shadow[0] < 80 && shadow[3] > 120,
        "effect shadow {shadow:?}"
    );
}

#[test]
fn headless_renderer_updates_video_frame_from_qml() {
    let _gpu = gpu_guard();
    let Some(mut shell) = headless_shell(48, 48) else {
        return;
    };
    shell
        .load_str(
            r#"
            import QtQuick
            import QtMultimedia
            Item {
                width: 48; height: 48
                Video {
                    x: 0; y: 0; width: 48; height: 48
                    source: "clip.mp4"
                }
            }
            "#,
        )
        .expect("video QML loads");
    let frame = |r: u8, g: u8, b: u8| kani_engine::ImageData {
        width: 2,
        height: 2,
        rgba: Arc::from(vec![r, g, b, 255].repeat(4).into_boxed_slice()),
    };
    shell
        .document_mut()
        .set_video_frame("clip.mp4", frame(255, 0, 0), 1);
    let pixels = shell.render_rgba().expect("render frame 1");
    assert!(
        pixels[0] > 240 && pixels[2] < 10,
        "red frame: {:?}",
        &pixels[0..4]
    );
    shell
        .document_mut()
        .set_video_frame("clip.mp4", frame(0, 0, 255), 2);
    let pixels = shell.render_rgba().expect("render frame 2");
    assert!(
        pixels[2] > 240 && pixels[0] < 10,
        "blue frame: {:?}",
        &pixels[0..4]
    );
    assert_eq!(shell.stats().video_frames_uploaded, 2);
}
