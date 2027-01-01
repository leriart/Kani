use kani_engine::QmlDocument;
use kani_render::{Color, NodeKind};

#[test]
fn graphical_effects_map_to_offscreen_effects_and_report_unsupported() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            import Qt5Compat.GraphicalEffects
            Item {
                width: 120; height: 120
                Rectangle { id: src; width: 40; height: 40; color: "#ff0000"; visible: false }
                Rectangle { id: maskSrc; width: 40; height: 40; color: "white"; visible: false }
                ColorOverlay { id: overlay; width: 40; height: 40; source: src; color: "#0000ff" }
                Desaturate { id: desat; width: 40; height: 40; source: src; desaturation: 0.75 }
                BrightnessContrast { id: bc; width: 40; height: 40; source: src; brightness: 0.25; contrast: 0.5 }
                GaussianBlur { id: blur; width: 40; height: 40; source: src; radius: 8 }
                DropShadow { id: shadow; width: 40; height: 40; source: src; radius: 6; horizontalOffset: 4; verticalOffset: 5; color: "#000000" }
                OpacityMask { id: masked; width: 40; height: 40; source: src; maskSource: maskSrc; invert: true }
                Blend { id: blend; width: 40; height: 40; source: src; foregroundSource: src; mode: Blend.Multiply }
                GammaAdjust { id: gamma; width: 40; height: 40; source: src; gamma: 2.2 }
                Label { id: label; text: "Hello" }
            }
            "##,
        )
        .expect("effects document loads");
    assert!(
        document.engine().diagnostics().is_empty(),
        "{:?}",
        document.engine().diagnostics()
    );
    let resolved = document.scene().resolve();
    let effects: Vec<_> = resolved.iter().filter_map(|node| node.effect).collect();
    assert!(effects.len() >= 6, "expected mapped effects: {effects:?}");
    assert!(effects.iter().any(|effect| {
        effect.colorization > 0.99
            && effect.colorization_color == Color::parse("#0000ff").unwrap()
    }));
    assert!(effects.iter().any(|effect| (effect.saturation - 0.25).abs() < 1e-4));
    assert!(effects
        .iter()
        .any(|effect| (effect.brightness - 0.25).abs() < 1e-4 && (effect.contrast - 0.5).abs() < 1e-4));
    assert!(effects.iter().any(|effect| effect.blur_enabled && effect.blur_max >= 8.0));
    assert!(effects.iter().any(|effect| {
        effect.shadow_enabled
            && effect.shadow_offset == [4.0, 5.0]
            && effect.shadow_blur > 0.0
    }));
    assert_eq!(
        resolved.iter().filter(|node| node.mask.is_some()).count(),
        1,
        "OpacityMask should attach an offscreen mask"
    );
    assert!(resolved.iter().any(|node| matches!(node.kind, NodeKind::Text { .. })));

    // Blend and GammaAdjust now map to real renderer operations instead of
    // diagnostics; verify their advanced parameter metadata is present.
    let advanced: Vec<_> = resolved
        .iter()
        .filter_map(|node| node.effect_params)
        .collect();
    assert!(advanced.iter().any(|params| params.op == 1 && params.blend_mode == 2));
    assert!(advanced.iter().any(|params| (params.gamma - 2.2).abs() < 1e-4));
    let diagnostics = document.diagnostics();
    assert!(
        !diagnostics.iter().any(|message| message.contains("Blend")),
        "{diagnostics:?}"
    );
    assert!(
        !diagnostics.iter().any(|message| message.contains("GammaAdjust")),
        "{diagnostics:?}"
    );
}

#[test]
fn controls_render_as_scene_groups_and_labels_as_text() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            import QtQuick.Controls
            ApplicationWindow {
                width: 200; height: 100
                visible: true
                Button {
                    text: "Go"
                    width: 80; height: 32
                    background: Rectangle { color: "#336699" }
                    contentItem: Label { text: parent.text; color: "white" }
                }
                Label { id: title; x: 10; y: 40; text: "Title"; color: "#ff0000" }
            }
            "##,
        )
        .expect("controls document loads");
    assert!(
        document.engine().diagnostics().is_empty(),
        "{:?}",
        document.engine().diagnostics()
    );
    let resolved = document.scene().resolve();
    assert!(resolved.iter().any(|node| matches!(node.kind, NodeKind::Text { .. })));
    assert!(resolved.iter().any(|node| matches!(node.kind, NodeKind::Rect { .. })));
}
