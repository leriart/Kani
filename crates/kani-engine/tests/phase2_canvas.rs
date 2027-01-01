use kani_engine::{Color, HeadlessShell, NodeKind, QmlDocument, QmlValue};

static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn gpu_guard() -> std::sync::MutexGuard<'static, ()> {
    GPU_LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

#[test]
fn qml_canvas_paints_rect_and_gradient() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 100; height: 100
                Canvas {
                    id: cv
                    width: 100; height: 100
                    property int paints: 0
                    onPaint: {
                        paints += 1;
                        var ctx = getContext("2d");
                        ctx.fillStyle = "#ff0000";
                        ctx.fillRect(0, 0, 50, 100);
                        var g = ctx.createLinearGradient(50, 0, 100, 0);
                        g.addColorStop(0, "#00ff00");
                        g.addColorStop(1, "#0000ff");
                        ctx.fillStyle = g;
                        ctx.beginPath();
                        ctx.moveTo(50, 0);
                        ctx.lineTo(100, 0);
                        ctx.lineTo(100, 100);
                        ctx.lineTo(50, 100);
                        ctx.closePath();
                        ctx.fill();
                    }
                }
            }
            "##,
        )
        .expect("canvas loads");
    document.flush();
    let mut shell = match HeadlessShell::new(100, 100) {
        Ok(s) => s,
        Err(_) => return,
    };
    let _g = gpu_guard();
    shell
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 100; height: 100
                Canvas {
                    width: 100; height: 100
                    onPaint: {
                        var ctx = getContext("2d");
                        ctx.fillStyle = "#ff0000";
                        ctx.fillRect(0, 0, 50, 100);
                        var g = ctx.createLinearGradient(50, 0, 100, 0);
                        g.addColorStop(0, "#00ff00");
                        g.addColorStop(1, "#0000ff");
                        ctx.fillStyle = g;
                        ctx.fillRect(50, 0, 50, 100);
                    }
                }
            }
            "##,
        )
        .unwrap();
    let px = shell.render_rgba().unwrap();
    let p = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * 100 + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert!(p(20, 50)[0] > 200 && p(20, 50)[1] < 50);
    assert!(p(55, 50)[1] > 150);
    assert!(p(95, 50)[2] > 180);
    let _ = Color::BLACK;
}

#[test]
fn glsl_shader_effect_translates_and_renders() {
    let _g = gpu_guard();
    let Some(mut shell) = HeadlessShell::new(80, 80).ok() else {
        return;
    };
    shell
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 80; height: 80
                ShaderEffect {
                    width: 80; height: 80
                    property real intensity: 1.0
                    property color tint: "#00ff00"
                    fragmentShader: "uniform float intensity; uniform vec4 tint; varying vec2 qt_TexCoord0; void main() { float band = 0.5 + 0.5 * sin(qt_TexCoord0.x * 6.2831853); gl_FragColor = vec4(tint.rgb * intensity, band); }"
                }
            }
            "##,
        )
        .unwrap();
    let px = shell.render_rgba().unwrap();
    let p = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * 80 + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    let c = p(20, 40);
    assert!(c[1] > 150 && c[0] < 80, "GLSL shader should be green: {c:?}");
}

#[test]
fn invalid_glsl_shader_reports_diagnostic_without_stub() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r#"
            import QtQuick
            Item {
                ShaderEffect {
                    width: 20; height: 20
                    fragmentShader: "uniform float t; void main() { for (int i = 0; i < 4; i++) { } gl_FragColor = vec4(t); }"
                }
            }
            "#,
        )
        .unwrap();
    assert!(document
        .scene()
        .resolve()
        .iter()
        .all(|r| !matches!(r.kind, NodeKind::Shader { .. })));
    assert!(document
        .diagnostics()
        .iter()
        .any(|d| d.contains("GLSL translation failed") && d.contains("for")), "{:?}", document.diagnostics());
}

#[test]
fn multi_effect_mask_clips_content() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            import QtQuick.Effects
            Item {
                width: 100; height: 100
                Rectangle {
                    id: src
                    width: 100; height: 100
                    color: "#ff0000"
                    visible: false
                }
                Rectangle {
                    id: mask
                    x: 20; y: 0; width: 50; height: 100
                    color: "white"
                    visible: false
                }
                MultiEffect {
                    width: 100; height: 100
                    source: src
                    maskEnabled: true
                    maskSource: mask
                    blurEnabled: false
                }
            }
            "##,
        )
        .unwrap();
    let mask_nodes = document.scene().resolve().iter().filter(|r| r.mask.is_some()).count();
    assert_eq!(mask_nodes, 1);
    let _g = gpu_guard();
    let Some(mut shell) = HeadlessShell::new(100, 100).ok() else {
        return;
    };
    shell
        .load_str(
            r##"
            import QtQuick
            import QtQuick.Effects
            Item {
                width: 100; height: 100
                Rectangle { id: src; width: 100; height: 100; color: "#ff0000"; visible: false }
                Rectangle { id: mask; x: 20; y: 0; width: 50; height: 100; color: "white"; visible: false }
                MultiEffect {
                    width: 100; height: 100
                    source: src
                    maskEnabled: true
                    maskSource: mask
                    blurEnabled: false
                }
            }
            "##,
        )
        .unwrap();
    let px = shell.render_rgba().unwrap();
    let p = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * 100 + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    let inside = p(40, 50);
    let left = p(10, 50);
    let right = p(80, 50);
    assert!(inside[0] > 200 && inside[3] > 200, "masked-in red expected: {inside:?}");
    assert_eq!(left, [0, 0, 0, 0], "masked-out left should be transparent");
    assert_eq!(right, [0, 0, 0, 0], "masked-out right should be transparent");
}

#[test]
fn shader_effect_source_updates_from_source_item() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 60; height: 60
                Rectangle { id: src; x: 0; y: 0; width: 30; height: 30; color: "#ff0000"; visible: false }
                ShaderEffectSource {
                    width: 60; height: 60
                    sourceItem: src
                    hideSource: true
                    live: true
                }
            }
            "##,
        )
        .unwrap();
    let count_red = |doc: &mut QmlDocument| {
        doc.scene()
            .resolve()
            .iter()
            .filter(|r| matches!(r.kind, NodeKind::Rect { color, .. } if *color == Color::parse("#ff0000").unwrap()))
            .count()
    };
    assert_eq!(count_red(&mut document), 1);
    // Change source item color and re-sync: live capture reflects the update.
    let engine = document.engine_mut();
    let root = engine.root().unwrap();
    let children = engine.children(root).to_vec();
    let src = children[0];
    engine.set_property(src, "color", "#00ff00").unwrap();
    engine.flush();
    document.sync();
    let green = document
        .scene()
        .resolve()
        .iter()
        .filter(|r| matches!(r.kind, NodeKind::Rect { color, .. } if *color == Color::parse("#00ff00").unwrap()))
        .count();
    assert_eq!(green, 1);
}

fn pixel_of(px: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [px[i], px[i + 1], px[i + 2], px[i + 3]]
}

#[test]
fn canvas_paths_clip_transforms_text_and_clear_rect() {
    let _g = gpu_guard();
    let Some(mut shell) = HeadlessShell::new(100, 100).ok() else {
        return;
    };
    shell
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 100; height: 100
                Canvas {
                    width: 100; height: 100
                    property real measured: 0
                    onPaint: {
                        var ctx = getContext("2d");
                        measured = ctx.measureText("hello").width;
                        // circle
                        ctx.fillStyle = "#00ff00";
                        ctx.beginPath();
                        ctx.arc(25, 25, 15, 0, Math.PI * 2);
                        ctx.fill();
                        // clipped rect (outside clip stays transparent)
                        ctx.save();
                        ctx.beginPath();
                        ctx.rect(70, 10, 20, 20);
                        ctx.clip();
                        ctx.fillStyle = "#ff0000";
                        ctx.fillRect(60, 0, 40, 50);
                        ctx.restore();
                        // transformed rect
                        ctx.save();
                        ctx.translate(10, 60);
                        ctx.fillStyle = "#ff00ff";
                        ctx.fillRect(0, 0, 20, 10);
                        ctx.restore();
                        // dashed stroke
                        ctx.strokeStyle = "#0000ff";
                        ctx.lineWidth = 4;
                        ctx.setLineDash([8, 8]);
                        ctx.beginPath();
                        ctx.moveTo(0, 90);
                        ctx.lineTo(100, 90);
                        ctx.stroke();
                        // text
                        ctx.setLineDash([]);
                        ctx.fillStyle = "#ffff00";
                        ctx.font = "18px sans-serif";
                        ctx.fillText("A", 50, 50);
                    }
                }
            }
            "##,
        )
        .unwrap();
    assert!(shell.diagnostics().is_empty(), "{:?}", shell.diagnostics());
    let px = shell.render_rgba().unwrap();
    let circle = pixel_of(&px, 100, 25, 25);
    assert!(circle[1] > 200 && circle[0] < 60, "arc fill: {circle:?}");
    // Clip: inside red at (80,20), outside at (65,10) should be transparent.
    let clip_in = pixel_of(&px, 100, 80, 20);
    let clip_out = pixel_of(&px, 100, 65, 10);
    assert!(clip_in[0] > 200 && clip_in[3] > 200, "clip inside: {clip_in:?}");
    assert_eq!(clip_out, [0, 0, 0, 0], "clip outside must be transparent");
    // Transform rect at (10..30, 60..70).
    let trans = pixel_of(&px, 100, 20, 65);
    assert!(trans[0] > 200 && trans[2] > 200 && trans[1] < 60, "translate rect: {trans:?}");
    // Dashed line: a dash exists at x=2..8, gap at x=12.
    let dash = pixel_of(&px, 100, 4, 90);
    assert!(dash[2] > 180 && dash[3] > 180, "dash pixel: {dash:?}");
    // Yellow glyph pixels in text region.
    let mut yellow = 0;
    for y in 30..60 {
        for x in 40..80 {
            let p = pixel_of(&px, 100, x, y);
            if p[0] > 150 && p[1] > 150 && p[2] < 120 {
                yellow += 1;
            }
        }
    }
    assert!(yellow > 5, "expected glyph pixels, found {yellow}");
    let root = shell.document().engine().root().unwrap();
    let canvas = shell.document().engine().children(root)[0];
    let measured = shell
        .document()
        .engine()
        .get_property(canvas, "measured")
        .unwrap();
    match measured {
        QmlValue::Number(n) => assert!(n > 10.0, "measureText width: {n}"),
        other => panic!("measured not numeric: {other:?}"),
    }

    // Full clearRect removes earlier drawing.
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 40; height: 40
                Canvas {
                    width: 40; height: 40
                    onPaint: {
                        var ctx = getContext("2d");
                        ctx.fillStyle = "#ff0000";
                        ctx.fillRect(0, 0, 40, 40);
                        ctx.clearRect(0, 0, 40, 40);
                        ctx.fillStyle = "#00ff00";
                        ctx.fillRect(0, 0, 20, 40);
                    }
                }
            }
            "##,
        )
        .unwrap();
    let red_rects = document
        .scene()
        .resolve()
        .iter()
        .filter(|r| matches!(r.kind, NodeKind::Rect { color, .. } if *color == Color::parse("#ff0000").unwrap()))
        .count();
    assert_eq!(red_rects, 0, "full clearRect should discard previous draws");
}

#[test]
fn canvas_request_paint_and_animation_frame() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 40; height: 40
                Canvas {
                    id: cv
                    width: 40; height: 40
                    property int paints: 0
                    property int frames: 0
                    onPaint: {
                        paints += 1;
                        var ctx = getContext("2d");
                        ctx.fillStyle = "#0000ff";
                        ctx.fillRect(0, 0, 40, 40);
                    }
                    Component.onCompleted: {
                        requestAnimationFrame(function(ts) { frames += 1; });
                    }
                }
            }
            "##,
        )
        .unwrap();
    document.flush();
    let root = document.engine().root().unwrap();
    let canvas = document.engine().children(root)[0];
    let paints = |doc: &QmlDocument| -> f64 {
        match doc.engine().get_property(canvas, "paints").unwrap() {
            QmlValue::Number(n) => n,
            _ => -1.0,
        }
    };
    let frames = |doc: &QmlDocument| -> f64 {
        match doc.engine().get_property(canvas, "frames").unwrap() {
            QmlValue::Number(n) => n,
            _ => -1.0,
        }
    };
    assert_eq!(paints(&document), 1.0, "initial paint on load/flush");
    document.flush();
    assert_eq!(paints(&document), 1.0, "no repaint without requestPaint");
    document
        .engine_mut()
        .invoke(canvas, "requestPaint", Vec::new())
        .unwrap();
    document.flush();
    assert_eq!(paints(&document), 2.0, "requestPaint schedules one repaint");
    assert!(frames(&document) >= 1.0, "requestAnimationFrame callback ran");
    // Cancel/re-register smoke test.
    document
        .engine_mut()
        .invoke(canvas, "markDirty", vec![QmlValue::Number(0.0)])
        .unwrap();
    document.flush();
    assert_eq!(paints(&document), 3.0, "markDirty triggers a repaint request");
}

#[test]
fn canvas_draw_image_node_and_runtime_engine_host() {
    let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tile.png");
    let source = format!(
        r#"
        import QtQuick
        Item {{
            width: 40; height: 40
            Canvas {{
                width: 40; height: 40
                onPaint: {{
                    var ctx = getContext("2d");
                    ctx.drawImage("{}", 0, 0, 40, 40);
                }}
            }}
        }}
        "#,
        fixture.display()
    );
    let mut doc = QmlDocument::new();
    doc.load_str(&source).unwrap();
    let has_image = doc
        .scene()
        .resolve()
        .iter()
        .any(|r| matches!(r.kind, NodeKind::Image { .. }));
    assert!(has_image, "drawImage should emit an image node: {:?}", doc.diagnostics());

    // Same Canvas host installed on kani-runtime's engine path.
    let mut runtime = kani_runtime::Runtime::new();
    runtime
        .load_str(&source)
        .expect("runtime canvas document");
    runtime.engine_mut().flush();
    assert!(runtime
        .diagnostics()
        .iter()
        .all(|d| d.severity != qml_runtime::Severity::Error));
    let root = runtime.root().unwrap();
    let canvas = runtime
        .engine()
        .children(root)
        .iter()
        .copied()
        .find(|c| runtime.engine().type_name(*c) == Some("Canvas"))
        .unwrap();
    let ctx = runtime
        .engine_mut()
        .invoke(canvas, "getContext", vec![QmlValue::String("2d".into())])
        .unwrap();
    assert!(matches!(ctx, QmlValue::Object(_)));
    let bad = runtime
        .engine_mut()
        .invoke(canvas, "getContext", vec![QmlValue::String("webgl".into())])
        .unwrap();
    assert_eq!(bad, QmlValue::Null);
}

#[test]
fn canvas_pattern_fill_and_shadow_effect() {
    let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tile.png");
    let mut doc = QmlDocument::new();
    doc.load_str(&format!(
        r##"
        import QtQuick
        Item {{
            width: 60; height: 60
            Canvas {{
                width: 60; height: 60
                onPaint: {{
                    var ctx = getContext("2d");
                    var pat = ctx.createPattern("{}", "repeat");
                    ctx.fillStyle = pat;
                    ctx.fillRect(0, 0, 60, 30);
                    ctx.shadowColor = "#0000ff";
                    ctx.shadowBlur = 4;
                    ctx.shadowOffsetX = 4;
                    ctx.shadowOffsetY = 4;
                    ctx.fillStyle = "#ff0000";
                    ctx.fillRect(10, 35, 20, 10);
                }}
            }}
        }}
        "##,
        fixture.display()
    ))
    .unwrap();
    let image_nodes = doc
        .scene()
        .resolve()
        .iter()
        .filter(|r| matches!(r.kind, NodeKind::Image { fit: kani_render::ImageFit::Tile, .. }))
        .count();
    assert!(image_nodes >= 1, "pattern fill should emit a tiled image node");
    let effected = doc
        .scene()
        .resolve()
        .iter()
        .filter(|r| r.effect.is_some())
        .count();
    assert!(effected >= 1, "canvas shadow should attach an Effect");
}

#[test]
fn canvas_composite_alpha_and_reset() {
    let _g = gpu_guard();
    let Some(mut shell) = HeadlessShell::new(60, 60).ok() else {
        return;
    };
    shell
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 60; height: 60
                Canvas {
                    width: 60; height: 60
                    onPaint: {
                        var ctx = getContext("2d");
                        ctx.fillStyle = "#ff0000";
                        ctx.fillRect(0, 0, 60, 60);
                        ctx.globalAlpha = 0.5;
                        ctx.fillStyle = "#0000ff";
                        ctx.fillRect(30, 0, 30, 60);
                        ctx.globalCompositeOperation = "lighter";
                        ctx.reset();
                        ctx.fillStyle = "#00ff00";
                        ctx.fillRect(0, 0, 20, 60);
                    }
                }
            }
            "##,
        )
        .unwrap();
    let px = shell.render_rgba().unwrap();
    let green = pixel_of(&px, 60, 10, 30);
    assert!(green[1] > 200 && green[0] < 40, "reset must clear earlier draws: {green:?}");
    let cleared = pixel_of(&px, 60, 40, 30);
    assert_eq!(cleared, [0, 0, 0, 0]);
}
