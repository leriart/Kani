// SPDX-License-Identifier: AGPL-3.0-only
use kani_host::{HeadlessShell, HostError};
use kani_render::NodeKind;
use kani_runtime::RuntimeConfig;
use kani_session::{ScreenInfo, WindowRole};

const SHELL: &str = r##"
import QtQuick
import Quickshell
import Quickshell.Wayland

ShellRoot {
    PanelWindow {
        id: bar
        screen: Quickshell.screens[0]
        color: "#101010"
        exclusiveZone: 40
        implicitWidth: 1920
        implicitHeight: 40
        anchors { top: true; left: true; right: true }
        WlrLayershell.layer: WlrLayer.Top
        WlrLayershell.namespace: "panel"
        Rectangle { x: 4; y: 4; width: 10; height: 10; color: "#ff0000" }
    }
    PanelWindow {
        id: wallpaper
        screen: Quickshell.screens[0]
        color: "transparent"
        exclusiveZone: -2
        implicitWidth: 1920
        implicitHeight: 1080
        anchors { top: true; bottom: true; left: true; right: true }
        WlrLayershell.layer: WlrLayer.Background
        WlrLayershell.namespace: "wallpaper"
        mask: Region { x: 0; y: 0; width: 0; height: 0 }
        Rectangle { x: 2; y: 2; width: 20; height: 20; color: "#00ff00" }
    }
    PopupWindow {
        id: menu
        visible: true
        implicitWidth: 100
        implicitHeight: 60
        grabFocus: true
        anchor.item: bar
        anchor.rect.x: 10
        anchor.rect.y: 40
        anchor.rect.width: 20
        anchor.rect.height: 10
        anchor.gravity: Edges.Bottom
    }
}
"##;

fn screens() -> Vec<ScreenInfo> {
    vec![
        ScreenInfo::new("DP-1", 1920, 1080, 1.0).primary(),
        ScreenInfo::new("HDMI-A-1", 2560, 1440, 1.5),
    ]
}

#[test]
fn headless_host_builds_session_plan_popups_and_frames() {
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens());
    host.load_str(SHELL).expect("fixture shell loads");
    let report = host.report();
    assert_eq!(report.root_type, "ShellRoot");
    assert_eq!(report.screens, 2);
    assert_eq!(report.session_windows, 2, "{report:?}");
    assert_eq!(report.plan_popups, 1);
    assert_eq!(report.session_popups, 1);
    assert_eq!(host.plan().entries.len(), 3);
    assert_eq!(
        host.plan()
            .entries
            .iter()
            .filter(|entry| entry.role == WindowRole::Popup)
            .count(),
        1
    );

    // The QML runtime and the session advance deterministically.
    host.run_ticks(3);
    let report = host.report();
    assert_eq!(report.ticks, 3);
    assert!(report.frames_presented >= 6, "{report:?}");

    // Each session window resolves to its isolated QML window scene.
    for (window, _object) in host.window_objects() {
        let (scene, diagnostics) = host.window_scene(*window).expect("window scene");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert!(scene.resolve().iter().any(|node| matches!(node.kind, NodeKind::Rect { .. })));
    }

    // Shutdown closes all surfaces and popups.
    host.shutdown().expect("shutdown");
    assert_eq!(host.session().windows().count(), 0);
    assert_eq!(host.session().popup_count(), 0);
}

#[test]
fn headless_host_falls_back_to_one_window_for_plain_root() {
    let screens = vec![ScreenInfo::new("DP-1", 1024, 768, 1.0).primary()];
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens);
    host.load_str("import QtQuick\nRectangle { width: 320; height: 180; color: \"#112233\" }\n")
        .expect("plain QML loads");
    let report = host.report();
    assert_eq!(report.root_type, "Rectangle");
    assert_eq!(report.manifest_windows, 0);
    assert_eq!(report.session_windows, 1, "{report:?}");
    let (window, _) = host
        .window_objects()
        .iter()
        .next()
        .map(|(window, object)| (*window, *object))
        .expect("fallback window mapped");
    let (scene, _) = host.window_scene(window).expect("fallback scene");
    assert!(scene
        .resolve()
        .iter()
        .any(|node| matches!(node.kind, NodeKind::Rect { .. })));
    host.run_ticks(1);
    assert!(host.report().frames_presented >= 1);
}

#[test]
fn headless_host_reload_reconciles_windows_without_leaks() {
    let screens = vec![ScreenInfo::new("DP-1", 1280, 720, 1.0).primary()];
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens);
    host.load_str(SHELL).expect("first generation loads");
    let first_windows = host.report().session_windows;
    assert_eq!(first_windows, 2);
    host.load_str(
        r##"
        import QtQuick
        import Quickshell
        import Quickshell.Wayland
        ShellRoot {
            PanelWindow {
                id: bar
                implicitWidth: 800; implicitHeight: 32
                anchors { top: true; left: true; right: true }
                color: "#222222"
            }
        }
        "##,
    )
    .expect("reload generation loads");
    let report = host.report();
    assert_eq!(report.session_windows, 1);
    assert_eq!(report.session_popups, 0);
    assert_eq!(host.session().windows().count(), 1);
}

#[test]
fn headless_host_renders_window_scenes_offscreen_when_gpu_available() {
    let screens = vec![ScreenInfo::new("DP-1", 320, 180, 1.0).primary()];
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens);
    host.load_str(SHELL).expect("fixture shell loads");
    match host.render_offscreen(2, 64) {
        Ok(summary) => {
            assert_eq!(summary.rendered, 2, "{summary:?}");
            assert!(summary.windows.iter().all(|window| {
                window.width <= 64 && window.height <= 64 && window.width > 0 && window.height > 0
            }));
            assert!(summary.windows.iter().any(|window| window.stats.nodes > 0));
        }
        Err(HostError::Render(err)) => {
            eprintln!("skipping GPU test: no wgpu adapter ({err})");
        }
        Err(other) => panic!("unexpected host error: {other}"),
    }
}
