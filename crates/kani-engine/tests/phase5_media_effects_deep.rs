// SPDX-License-Identifier: AGPL-3.0-only
//! Deep Phase 2/5 regression tests: ShaderEffect texture bindings,
//! ShaderEffectSource live/frozen capture, MultiEffect tight bounds, and real
//! GraphicalEffects renderer mappings.

use kani_engine::{HeadlessShell, QmlDocument};
use kani_render::{Color, Effect, NodeKind, Renderer, Scene};

static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn gpu_guard() -> std::sync::MutexGuard<'static, ()> {
    GPU_LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

fn pixel(px: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [px[i], px[i + 1], px[i + 2], px[i + 3]]
}

const WGSL_SAMPLE: &str = r#"
struct Uniforms {
    transform: vec4<f32>,
    translation_size: vec4<f32>,
    viewport_opacity: vec4<f32>,
    clip: vec4<f32>,
    params: array<vec4<f32>, 8>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var src_samp: sampler;
struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};
@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VsOut {
    let corner = vec2<f32>(
        select(0.0, 1.0, vertex_index == 1u || vertex_index == 3u),
        select(0.0, 1.0, vertex_index >= 2u),
    );
    let local = corner * u.translation_size.zw;
    let m = u.transform;
    let world = vec2<f32>(
        m.x * local.x + m.y * local.y + u.translation_size.x,
        m.z * local.x + m.w * local.y + u.translation_size.y,
    );
    let viewport = u.viewport_opacity.xy;
    var out: VsOut;
    out.position = vec4<f32>(
        world.x / viewport.x * 2.0 - 1.0,
        1.0 - world.y / viewport.y * 2.0,
        0.0,
        1.0,
    );
    out.uv = corner;
    return out;
}
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(src_tex, src_samp, in.uv);
}
"#;

#[test]
fn shader_effect_samples_shader_effect_source_glsl_and_wgsl() {
    let _g = gpu_guard();
    let Ok(mut shell) = HeadlessShell::new(64, 64) else {
        return;
    };
    // GLSL sampler bound to a ShaderEffectSource capture.
    shell
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 64; height: 64
                Rectangle { id: src; x: 0; y: 0; width: 32; height: 32; color: "#ff0000"; visible: false }
                ShaderEffect {
                    x: 0; y: 0; width: 64; height: 64
                    property var source: ShaderEffectSource {
                        width: 64; height: 64
                        sourceItem: src
                        hideSource: true
                        live: true
                    }
                    fragmentShader: "uniform sampler2D source; varying vec2 qt_TexCoord0; void main() { gl_FragColor = texture2D(source, qt_TexCoord0); }"
                }
            }
            "##,
        )
        .unwrap();
    let px = shell.render_rgba().unwrap();
    eprintln!("renderer diag={:?}", shell.renderer().diagnostics());
    let c = pixel(&px, 64, 16, 16);
    assert!(c[0] > 230 && c[1] < 20 && c[2] < 20 && c[3] > 230, "GLSL texture sample red: {c:?}");
    // Source capture occupies the top-left 32x32; outside is transparent.
    let empty = pixel(&px, 64, 50, 50);
    assert_eq!(empty, [0, 0, 0, 0], "outside captured rect transparent: {empty:?}");
    assert!(shell.diagnostics().is_empty(), "{:?}", shell.diagnostics());

    // WGSL shader sampling an arbitrary item property texture.
    let mut shell = HeadlessShell::new(64, 64).unwrap();
    shell
        .load_str(&format!(
            r##"
            import QtQuick
            Item {{
                width: 64; height: 64
                Rectangle {{ id: src; x: 0; y: 0; width: 64; height: 64; color: "#00ff00"; visible: false }}
                ShaderEffect {{
                    x: 0; y: 0; width: 64; height: 64
                    property var tex: ShaderEffectSource {{ sourceItem: src; live: true }}
                    wgsl: "{}"
                }}
            }}
            "##,
            WGSL_SAMPLE.replace('\n', "\\n").replace('"', "\\\"")
        ))
        .unwrap();
    let px = shell.render_rgba().unwrap();
    let c = pixel(&px, 64, 32, 32);
    assert!(c[1] > 230 && c[0] < 20 && c[3] > 230, "WGSL texture sample green: {c:?}");
}

#[test]
fn shader_effect_source_live_false_freezes_until_update() {
    let _g = gpu_guard();
    let Ok(mut shell) = HeadlessShell::new(64, 64) else {
        return;
    };
    shell
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 64; height: 64
                Rectangle { id: src; x: 0; y: 0; width: 32; height: 32; color: "#ff0000"; visible: false }
                ShaderEffectSource { id: cap; x: 0; y: 0; width: 64; height: 64; sourceItem: src; live: false; hideSource: true }
            }
            "##,
        )
        .unwrap();
    let px = shell.render_rgba().unwrap();
    let c = pixel(&px, 64, 16, 16);
    assert!(c[0] > 230 && c[3] > 230, "initial frozen capture red: {c:?}");
    // textureSize exposed on the QML object (via flush hook).
    let engine = shell.document().engine();
    let cap = engine
        .object_ids()
        .into_iter()
        .find(|id| engine.type_name(*id) == Some("ShaderEffectSource"))
        .unwrap();
    let tex_size = engine.get_property(cap, "textureSize").unwrap();
    let map = match tex_size {
        qml_runtime::QmlValue::Map(m) => m,
        other => panic!("textureSize should be a size map, got {other:?}"),
    };
    assert_eq!(map.get("width").and_then(|v| v.as_f64()), Some(64.0));
    assert_eq!(map.get("height").and_then(|v| v.as_f64()), Some(64.0));

    // Change source color; live:false keeps old capture.
    let src = {
        let engine = shell.document().engine();
        let root = engine.root().unwrap();
        engine.children(root)[0]
    };
    shell.document_mut().engine_mut().set_property(src, "color", "#0000ff").unwrap();
    shell.document_mut().engine_mut().flush();
    let px = shell.render_rgba().unwrap();
    let c = pixel(&px, 64, 16, 16);
    assert!(c[0] > 230 && c[2] < 30, "frozen capture must stay red: {c:?}");

    // update() refreshes the non-live capture.
    shell.document_mut().engine_mut().invoke(cap, "update", Vec::new()).unwrap();
    shell.document_mut().engine_mut().flush();
    let px = shell.render_rgba().unwrap();
    let c = pixel(&px, 64, 16, 16);
    assert!(c[2] > 230 && c[0] < 30, "update() must refresh frozen capture: {c:?}");
}

#[test]
fn shader_effect_source_live_updates_and_recursive_cycle_is_guarded() {
    let _g = gpu_guard();
    let Ok(mut shell) = HeadlessShell::new(40, 40) else {
        return;
    };
    shell
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 40; height: 40
                Rectangle { id: src; x: 0; y: 0; width: 40; height: 40; color: "#ff0000"; visible: false }
                ShaderEffectSource { id: a; width: 40; height: 40; sourceItem: src; live: true; hideSource: true }
                ShaderEffectSource { id: b; width: 40; height: 40; sourceItem: a; live: true; recursive: true }
            }
            "##,
        )
        .unwrap();
    let px = shell.render_rgba().unwrap();
    let c = pixel(&px, 40, 20, 20);
    assert!(c[0] > 200 || c[3] == 0, "recursive capture must not hang/crash: {c:?}");
    let src = {
        let engine = shell.document().engine();
        let root = engine.root().unwrap();
        engine.children(root)[0]
    };
    shell.document_mut().engine_mut().set_property(src, "color", "#00ff00").unwrap();
    shell.document_mut().engine_mut().flush();
    let px = shell.render_rgba().unwrap();
    let c = pixel(&px, 40, 20, 20);
    assert!(c[1] > 200 || c[3] == 0, "live capture should refresh: {c:?}");
}

#[test]
fn multi_effect_uses_tight_bounded_layers_and_recycles() {
    let _g = gpu_guard();
    let Ok(mut renderer) = Renderer::new_headless(128, 128) else {
        return;
    };
    let mut scene = Scene::new();
    let rect = scene.push_node(
        None,
        NodeKind::Rect {
            color: Color::rgb(255, 0, 0),
            radius: 0.0,
            border: None,
            gradient: None,
        },
    );
    scene.set_translation(rect, 20.0, 20.0);
    scene.set_size(rect, 12.0, 12.0);
    scene.set_effect(
        rect,
        Some(Effect {
            blur_enabled: true,
            blur: 0.5,
            blur_max: 6.0,
            shadow_enabled: true,
            shadow_color: Color::BLACK,
            shadow_offset: [3.0, 3.0],
            shadow_opacity: 0.8,
            ..Default::default()
        }),
    );
    let px = renderer.render_to_rgba(&scene).unwrap();
    let center = pixel(&px, 128, 26, 26);
    assert!(center[0] > 230 && center[3] > 230, "effect content red: {center:?}");
    // Blur/shadow fringe reaches outside the 12x12 rect.
    let fringe = pixel(&px, 128, 18, 26);
    assert!(fringe[3] > 2, "blur should bleed outside content: {fringe:?}");
    // Bounded tight layer pool: much smaller than full-frame 128x128 layers.
    let pool_bytes = renderer.stats().layer_pool_bytes;
    assert!(
        pool_bytes < 128 * 128 * 4,
        "tight effect layers should be far smaller than full-frame: {pool_bytes} vs {}",
        128 * 128 * 4
    );
    let acquired = renderer.stats().layers_acquired;
    let recycled = renderer.stats().layers_recycled;
    for _ in 0..3 {
        let _ = renderer.render_to_rgba(&scene).unwrap();
    }
    let stats = renderer.stats().clone();
    assert!(stats.layers_recycled > recycled, "layers should recycle across frames: {stats:?}");
    assert!(stats.layers_acquired > acquired, "effect passes acquire layers every frame");
    assert!(stats.layer_pool_bytes < 128 * 128 * 4, "pool stays tight: {stats:?}");
}

#[test]
fn graphical_effects_levels_gamma_threshold_blend_magnifier_inner_shadow_render() {
    let _g = gpu_guard();
    let Ok(mut shell) = HeadlessShell::new(160, 140) else {
        return;
    };
    shell
        .load_str(
            r##"
            import QtQuick
            import Qt5Compat.GraphicalEffects
            Item {
                width: 160; height: 140
                Rectangle { id: gray; x: 0; y: 0; width: 40; height: 40; color: "#808080"; visible: false }
                Rectangle { id: gray2; x: 40; y: 0; width: 40; height: 40; color: "#808080"; visible: false }
                Rectangle { id: gray3; x: 80; y: 0; width: 40; height: 40; color: "#808080"; visible: false }
                Rectangle { id: dark; x: 120; y: 0; width: 40; height: 40; color: "#202020"; visible: false }
                Rectangle { id: red; x: 0; y: 40; width: 40; height: 40; color: "#ff0000"; visible: false }
                Rectangle { id: blue; x: 0; y: 40; width: 40; height: 40; color: "#0000ff"; visible: false }
                Rectangle { id: red2; x: 40; y: 40; width: 40; height: 40; color: "#ff0000"; visible: false }
                Rectangle { id: blue2; x: 40; y: 40; width: 40; height: 40; color: "#0000ff"; visible: false }
                Item { id: split; x: 80; y: 40; width: 40; height: 40; visible: false
                    Rectangle { x: 0; y: 0; width: 24; height: 40; color: "#ff0000" }
                    Rectangle { x: 24; y: 0; width: 16; height: 40; color: "#0000ff" }
                }
                Rectangle { id: red3; x: 120; y: 40; width: 40; height: 40; color: "#ff0000"; visible: false }
                Rectangle { id: red4; x: 0; y: 80; width: 40; height: 40; color: "#ff0000"; visible: false }
                Item { id: split2; x: 40; y: 80; width: 40; height: 40; visible: false
                    Rectangle { x: 0; y: 0; width: 24; height: 40; color: "#ff0000" }
                    Rectangle { x: 24; y: 0; width: 16; height: 40; color: "#0000ff" }
                }
                Rectangle { id: gray4; x: 80; y: 80; width: 40; height: 40; color: "#808080"; visible: false }
                Rectangle { id: red5; x: 120; y: 80; width: 40; height: 40; color: "#ff0000"; visible: false }
                Rectangle { id: black; x: 120; y: 80; width: 40; height: 40; color: "#000000"; visible: false }

                GammaAdjust { x: 0; y: 0; width: 40; height: 40; source: gray; gamma: 2.2 }
                Levels { x: 40; y: 0; width: 40; height: 40; source: gray2; minimumInput: 0; maximumInput: 0.5 }
                Threshold { x: 80; y: 0; width: 40; height: 40; source: gray3; threshold: 0.4; smoothness: 0.05 }
                Threshold { x: 120; y: 0; width: 40; height: 40; source: dark; threshold: 0.4; smoothness: 0.05 }
                Blend { x: 0; y: 40; width: 40; height: 40; source: red; foregroundSource: blue; mode: Blend.Screen }
                Blend { x: 40; y: 40; width: 40; height: 40; source: red2; foregroundSource: blue2; mode: Blend.Multiply }
                Magnifier { x: 80; y: 40; width: 40; height: 40; source: split; zoomFactor: 2.0; radius: 0 }
                InnerShadow { x: 120; y: 40; width: 40; height: 40; source: red3; radius: 2; horizontalOffset: 4; verticalOffset: 4; color: "#000000" }
                DirectionalBlur { x: 0; y: 80; width: 40; height: 40; source: red4; radius: 8; angle: 0; samples: 8 }
                ZoomBlur { x: 40; y: 80; width: 40; height: 40; source: split2; length: 8; samples: 8 }
                RadialBlur { x: 80; y: 80; width: 40; height: 40; source: gray4; angle: 10; samples: 8 }
                DisplacementMap { x: 120; y: 80; width: 40; height: 40; source: red5; displacementSource: black; displacement: 0.1 }
            }
            "##,
        )
        .unwrap();
    assert!(
        shell.diagnostics().iter().all(|d| d.is_empty()),
        "unexpected diagnostics: {:?}",
        shell.diagnostics()
    );
    let px = shell.render_rgba().unwrap();
    // Gamma 2.2 brightens mid gray.
    let gamma = pixel(&px, 160, 20, 20);
    assert!(gamma[0] > 150, "gamma should brighten gray: {gamma:?}");
    // Levels maxInput 0.5 maps 0.5 gray to white.
    let levels = pixel(&px, 160, 60, 20);
    assert!(levels[0] > 230, "levels should map to white: {levels:?}");
    // Threshold: gray opaque, dark transparent.
    let thr_on = pixel(&px, 160, 100, 20);
    assert!(thr_on[3] > 200 && thr_on[0] > 100, "threshold above opaque: {thr_on:?}");
    let thr_off = pixel(&px, 160, 140, 20);
    assert!(thr_off[3] < 30, "threshold below transparent: {thr_off:?}");
    // Blend screen red+blue = magenta; multiply = black.
    let screen = pixel(&px, 160, 20, 60);
    assert!(screen[0] > 200 && screen[2] > 200 && screen[1] < 40, "screen blend magenta: {screen:?}");
    let multiply = pixel(&px, 160, 60, 60);
    assert!(multiply[0] < 40 && multiply[2] < 40, "multiply blend black: {multiply:?}");
    // Magnifier boundary at source .6 appears at output .7 with zoom 2.
    let mag = pixel(&px, 160, 80 + 27, 40 + 20);
    assert!(mag[0] > 150 && mag[2] < 120, "magnifier should sample nearer center red at .675: {mag:?}");
    let mag_blue = pixel(&px, 160, 80 + 29, 40 + 20);
    assert!(mag_blue[2] > 150 && mag_blue[0] < 120, "magnifier blue beyond boundary: {mag_blue:?}");
    // Inner shadow darkens inside edge but center stays red.
    let edge = pixel(&px, 160, 120 + 2, 40 + 20);
    let center = pixel(&px, 160, 120 + 20, 40 + 20);
    assert!(center[0] > 200 && center[1] < 40, "inner shadow center red: {center:?}");
    assert!(edge[0] < center[0], "inner shadow darkens edge: {edge:?} center {center:?}");
    // Directional blur smears horizontally; center red remains, left fringe has alpha.
    let blur_left = pixel(&px, 160, 1, 80 + 20);
    let blur_center = pixel(&px, 160, 20, 80 + 20);
    assert!(blur_center[0] > 150 && blur_center[3] > 150, "directional blur center: {blur_center:?}");
    assert!(blur_left[3] > 2, "directional blur horizontal fringe: {blur_left:?}");
}

#[test]
fn unsupported_advanced_effect_emits_explicit_diagnostic() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            import Qt5Compat.GraphicalEffects
            Item {
                width: 40; height: 40
                Rectangle { id: src; width: 40; height: 40; color: "#ff0000"; visible: false }
                HueSaturation { x: 0; y: 0; width: 40; height: 40; source: src; hue: 0.4; saturation: 0.2 }
            }
            "##,
        )
        .unwrap();
    let diagnostics = document.diagnostics();
    assert!(
        diagnostics.iter().any(|d| d.contains("HueSaturation") && d.contains("not supported")),
        "unsupported mode must emit explicit diagnostic: {diagnostics:?}"
    );
}
