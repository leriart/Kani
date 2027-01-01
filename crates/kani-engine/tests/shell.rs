// SPDX-License-Identifier: AGPL-3.0-only
use std::path::{Path, PathBuf};

use kani_engine::{ManifestSessionPlan, NodeKind, QmlDocument, ShellRuntime};
use kani_render::Color;
use kani_runtime::{RuntimeConfig, Screen};
use kani_session::{Session, WindowRole};

const FIXTURE_SHELL: &str = r##"
import QtQuick
import Quickshell
import Quickshell.Wayland

ShellRoot {
    id: shellRoot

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

        Rectangle {
            id: barContent
            x: 5; y: 6; width: 20; height: 10
            color: "#ff0000"
        }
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

        Rectangle {
            id: wallpaperContent
            x: 1; y: 2; width: 30; height: 40
            color: "#00ff00"
        }
    }

    FloatingWindow {
        id: dialog
        title: "Dialog"
        x: 10; y: 20
        width: 200; height: 100
        visible: true
        color: "#203040"

        Rectangle {
            id: dialogContent
            x: 3; y: 4; width: 15; height: 25
            color: "#0000ff"
        }
    }

    PopupWindow {
        id: menu
        visible: true
        implicitWidth: 120
        implicitHeight: 80
        grabFocus: true
        anchor.item: dialog
        anchor.rect.x: 5
        anchor.rect.y: 6
        anchor.rect.width: 30
        anchor.rect.height: 40
        anchor.gravity: Edges.Bottom
    }
}
"##;

fn screens() -> Vec<kani_session::ScreenInfo> {
    vec![kani_session::ScreenInfo::new("DP-1", 1920, 1080, 1.5).primary()]
}

fn load_fixture(screens: &[kani_session::ScreenInfo]) -> ShellRuntime {
    let mut runtime = ShellRuntime::with_screens(RuntimeConfig::isolated(), screens);
    runtime
        .load_str(FIXTURE_SHELL)
        .expect("fixture shell loads");
    assert!(
        runtime
            .diagnostics()
            .iter()
            .all(|d| d.severity != qml_runtime::Severity::Error),
        "unexpected diagnostics: {:?}",
        runtime.diagnostics()
    );
    runtime
}

fn scene_colors(scene: &kani_render::Scene) -> Vec<Color> {
    scene
        .resolve()
        .iter()
        .filter_map(|node| match node.kind {
            NodeKind::Rect { color, .. } => Some(*color),
            _ => None,
        })
        .collect()
}

#[test]
fn fixture_manifest_maps_to_session_plan_roles_masks_and_popup_anchor() {
    let screens = screens();
    let runtime = load_fixture(&screens);
    let manifest = runtime.manifest();
    assert_eq!(manifest.windows.len(), 4, "{:?}", manifest.windows);
    let plan = runtime.session_plan(&screens);
    assert_eq!(plan.entries.len(), 4);
    assert_eq!(plan.plan.windows.len(), 3);
    assert_eq!(plan.popups.len(), 1);
    assert_eq!(
        plan.entries.len(),
        plan.plan.windows.len() + plan.popups.len()
    );

    let counts = plan.role_counts();
    assert_eq!(counts.get(&WindowRole::Bar), Some(&1));
    assert_eq!(counts.get(&WindowRole::Wallpaper), Some(&1));
    assert_eq!(counts.get(&WindowRole::Utility), Some(&1));
    assert_eq!(counts.get(&WindowRole::Popup), Some(&1));

    let bar = plan
        .entries
        .iter()
        .find(|entry| entry.role == WindowRole::Bar)
        .expect("bar entry");
    assert_eq!(bar.config.screen.as_deref(), Some("DP-1"));
    assert_eq!(bar.config.namespace, "panel");
    assert_eq!(bar.config.layer, kani_wayland::Layer::Top);
    assert_eq!(bar.config.size, Some((1920, 40)));
    assert_eq!(bar.config.exclusive_zone, Some(40));
    assert!(bar.config.anchors.contains(
        kani_wayland::Anchors::TOP | kani_wayland::Anchors::LEFT | kani_wayland::Anchors::RIGHT
    ));
    // Manifest scale 1.0 follows the screen DPR instead of pinning 1.0.
    assert_eq!(bar.config.scale, None);
    assert_eq!(bar.background, Color::parse("#101010").ok());

    let wallpaper = plan
        .entries
        .iter()
        .find(|entry| entry.role == WindowRole::Wallpaper)
        .expect("wallpaper entry");
    assert_eq!(wallpaper.config.layer, kani_wayland::Layer::Background);
    assert_eq!(wallpaper.config.exclusive_zone, Some(-2));
    assert!(wallpaper.config.is_click_through());
    assert!(matches!(
        wallpaper.config.mask,
        Some(kani_wayland::InputRegion::Empty)
    ));

    let dialog = plan
        .entries
        .iter()
        .find(|entry| entry.role == WindowRole::Utility)
        .expect("floating utility entry");
    assert_eq!(dialog.config.size, Some((200, 100)));
    assert_eq!(dialog.config.margins.left, 10);
    assert_eq!(dialog.config.margins.top, 20);
    assert_eq!(dialog.background, Color::parse("#203040").ok());

    let popup = plan
        .popups
        .iter()
        .find(|entry| entry.role == WindowRole::Popup)
        .expect("popup entry");
    assert_eq!(popup.config.role, WindowRole::Popup);
    assert_eq!(popup.config.size, Some((120, 80)));
    let anchor = popup.popup.as_ref().expect("popup anchor data");
    assert_eq!(anchor.anchor_x, 5);
    assert_eq!(anchor.anchor_y, 6);
    assert_eq!(anchor.anchor_width, 30);
    assert_eq!(anchor.anchor_height, 40);
    assert_eq!(anchor.anchor_gravity, kani_shell::window::Gravity::Bottom);
    assert!(anchor.grab);
    assert_eq!(anchor.parent_object, Some(dialog.object));

    // The non-popup plan applies to a real headless session with DPR 1.5.
    let mut session = Session::headless();
    session.set_screens(screens.clone());
    let ids = session
        .apply_plan(&plan.plan)
        .expect("plan applies to session");
    assert_eq!(ids.len(), 3);
    assert_eq!(session.windows().count(), 3);
    let bar_record = session
        .window_by_key(&bar.config.key())
        .expect("bar record");
    assert!((bar_record.spec.scale - 1.5).abs() < 1e-6);
}

#[test]
fn manifest_plan_is_pure_without_engine() {
    let screens = screens();
    let runtime = load_fixture(&screens);
    let manifest = runtime.manifest();
    let with_engine = runtime.session_plan(&screens);
    let pure: ManifestSessionPlan = kani_engine::manifest_session_plan_pure(&manifest, &screens);
    assert_eq!(pure.entries.len(), with_engine.entries.len());
    assert_eq!(pure.plan.len(), with_engine.plan.len());
    for (pure_cfg, engine_cfg) in pure.plan.windows.iter().zip(&with_engine.plan.windows) {
        assert_eq!(pure_cfg.role, engine_cfg.role);
        assert_eq!(pure_cfg.screen, engine_cfg.screen);
        assert_eq!(pure_cfg.namespace, engine_cfg.namespace);
        assert_eq!(pure_cfg.layer, engine_cfg.layer);
        assert_eq!(pure_cfg.anchors, engine_cfg.anchors);
        assert_eq!(pure_cfg.size, engine_cfg.size);
        assert_eq!(pure_cfg.margins, engine_cfg.margins);
        assert_eq!(pure_cfg.exclusive_zone, engine_cfg.exclusive_zone);
    }
    let pure_bar = pure
        .entries
        .iter()
        .find(|e| e.role == WindowRole::Bar)
        .unwrap();
    let engine_bar = with_engine
        .entries
        .iter()
        .find(|e| e.role == WindowRole::Bar)
        .unwrap();
    assert_eq!(pure_bar.config, engine_bar.config);
    // Masks need the engine, but roles/anchors/sizes survive the pure path.
    let pure_wallpaper = pure
        .entries
        .iter()
        .find(|e| e.role == WindowRole::Wallpaper)
        .unwrap();
    assert_eq!(pure_wallpaper.config.layer, kani_wayland::Layer::Background);
}

#[test]
fn per_window_scenes_are_isolated_and_use_window_background() {
    let screens = screens();
    let mut runtime = load_fixture(&screens);
    let plan = runtime.session_plan(&screens);
    let red = Color::parse("#ff0000").unwrap();
    let green = Color::parse("#00ff00").unwrap();
    let blue = Color::parse("#0000ff").unwrap();
    let bar_bg = Color::parse("#101010").unwrap();
    let dialog_bg = Color::parse("#203040").unwrap();

    let bar = plan
        .entries
        .iter()
        .find(|e| e.role == WindowRole::Bar)
        .unwrap();
    let (scene, diagnostics) = runtime.window_scene(bar.object, Some(800.0), Some(40.0));
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let colors = scene_colors(&scene);
    assert!(colors.contains(&red), "bar content missing: {colors:?}");
    assert!(
        colors.contains(&bar_bg),
        "bar background missing: {colors:?}"
    );
    assert!(!colors.contains(&green));
    assert!(!colors.contains(&blue));
    let resolved = scene.resolve();
    let content = resolved
        .iter()
        .find(|node| matches!(node.kind, NodeKind::Rect { color, .. } if *color == red))
        .expect("red node");
    assert!(
        (content.transform.tx - 5.0).abs() < 1e-4,
        "child transform preserved"
    );

    let wallpaper = plan
        .entries
        .iter()
        .find(|e| e.role == WindowRole::Wallpaper)
        .unwrap();
    let (scene, _) = runtime.window_scene(wallpaper.object, Some(800.0), Some(600.0));
    let colors = scene_colors(&scene);
    assert!(colors.contains(&green));
    assert!(!colors.contains(&red));
    assert!(!colors.contains(&blue));
    // Transparent window color adds no background rect.
    assert_eq!(colors.len(), 1, "{colors:?}");

    let dialog = plan
        .entries
        .iter()
        .find(|e| e.role == WindowRole::Utility)
        .unwrap();
    let (scene, _) = runtime.window_scene(dialog.object, Some(200.0), Some(100.0));
    let colors = scene_colors(&scene);
    assert!(colors.contains(&blue));
    assert!(colors.contains(&dialog_bg));
    assert!(!colors.contains(&red));
    assert!(!colors.contains(&green));
}

#[test]
fn qml_document_scene_for_object_isolates_subtrees_and_skips_windows() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            Item {
                id: root
                Rectangle { id: left; x: 1; y: 2; width: 10; height: 10; color: "#ff0000" }
                Rectangle { id: right; x: 20; y: 30; width: 15; height: 15; color: "#0000ff" }
                PanelWindow { id: hiddenWindow }
            }
            "##,
        )
        .expect("document loads");
    let left = document
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            document
                .engine()
                .object(*id)
                .and_then(|o| o.id_name.as_deref())
                == Some("left")
        })
        .expect("left id");
    let scene = document.scene_for_object(left);
    let colors = scene_colors(&scene);
    assert_eq!(colors, vec![Color::parse("#ff0000").unwrap()]);
    let node = scene.resolve().remove(0);
    assert_eq!(node.transform.tx, 1.0);
    assert_eq!(node.transform.ty, 2.0);

    // The document root snapshot still excludes window objects from scenes.
    let root = document.root();
    let scene = document.scene_for_object(root);
    let colors = scene_colors(&scene);
    assert!(colors.contains(&Color::parse("#ff0000").unwrap()));
    assert!(colors.contains(&Color::parse("#0000ff").unwrap()));
    assert_eq!(colors.len(), 2);
}

fn kabuto_root() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("QML_RUNTIME_KABUTO_ROOT").map(PathBuf::from),
        std::env::var_os("QML_SYNTAX_KABUTO_ROOT").map(PathBuf::from),
        Some(PathBuf::from("/home/lerit/Documentos/GitHub/kabuto-shell")),
    ];
    for candidate in candidates.into_iter().flatten() {
        if candidate.join("shell.qml").is_file() {
            return Some(candidate);
        }
    }
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf);
    if let Some(parent) = workspace.and_then(|path| path.parent().map(Path::to_path_buf)) {
        let sibling = parent.join("kabuto-shell");
        if sibling.join("shell.qml").is_file() {
            return Some(sibling);
        }
    }
    None
}

fn kabuto_plan_for(screens: Vec<kani_session::ScreenInfo>) -> Option<ManifestSessionPlan> {
    let Some(root) = kabuto_root() else {
        eprintln!("skipping: Kabuto root not found");
        return None;
    };
    let config = RuntimeConfig::isolated().with_screens(
        screens
            .iter()
            .map(kani_engine::runtime_screen_from_info)
            .collect::<Vec<Screen>>(),
    );
    let mut runtime = ShellRuntime::new(config);
    runtime
        .load_file(root.join("shell.qml"))
        .expect("Kabuto shell.qml loads");
    for diagnostic in runtime.diagnostics() {
        assert!(
            !diagnostic.message.contains("unknown QML type"),
            "unknown type diagnostic: {}",
            diagnostic.message
        );
        assert_ne!(
            diagnostic.severity,
            qml_runtime::Severity::Error,
            "error diagnostic: {}",
            diagnostic.message
        );
    }
    let plan = runtime.session_plan(&screens);
    assert_eq!(plan.entries.len(), runtime.manifest().windows.len());
    Some(plan)
}

#[test]
fn kabuto_manifest_plan_single_screen_roles_and_session() {
    let screens = vec![kani_session::ScreenInfo::new("DP-1", 1920, 1080, 1.0).primary()];
    let Some(plan) = kabuto_plan_for(screens.clone()) else {
        return;
    };
    let counts = plan.role_counts();
    assert_eq!(counts.get(&WindowRole::Bar), Some(&1), "{:?}", counts);
    assert_eq!(counts.get(&WindowRole::Dock), Some(&1), "{:?}", counts);
    assert_eq!(counts.get(&WindowRole::Wallpaper), Some(&1), "{:?}", counts);
    assert_eq!(
        counts.get(&WindowRole::ScreenCorner),
        Some(&2),
        "{:?}",
        counts
    );
    for entry in &plan.entries {
        if entry.role != WindowRole::Popup {
            assert_eq!(
                entry.config.screen.as_deref(),
                Some("DP-1"),
                "role {:?} entry {:?}",
                entry.role,
                entry.config
            );
        }
    }
    let mut session = Session::headless();
    session.set_screens(screens);
    session
        .apply_plan(&plan.plan)
        .expect("Kabuto manifest plan applies headlessly");
    assert_eq!(session.windows().count(), plan.plan.len());
}

#[test]
fn kabuto_manifest_plan_two_screens_preserves_dpi_and_roles() {
    let screens = vec![
        kani_session::ScreenInfo::new("DP-1", 1920, 1080, 1.0).primary(),
        kani_session::ScreenInfo::new("HDMI-A-1", 2560, 1440, 1.5),
    ];
    let Some(plan) = kabuto_plan_for(screens.clone()) else {
        return;
    };
    let counts = plan.role_counts();
    assert_eq!(counts.get(&WindowRole::Bar), Some(&2), "{:?}", counts);
    assert_eq!(counts.get(&WindowRole::Dock), Some(&2), "{:?}", counts);
    assert_eq!(counts.get(&WindowRole::Wallpaper), Some(&2), "{:?}", counts);
    assert_eq!(
        counts.get(&WindowRole::ScreenCorner),
        Some(&4),
        "{:?}",
        counts
    );
    let hdmi_entries: Vec<_> = plan
        .entries
        .iter()
        .filter(|entry| entry.config.screen.as_deref() == Some("HDMI-A-1"))
        .collect();
    assert!(hdmi_entries.len() >= 6, "{:?}", hdmi_entries.len());

    let mut session = Session::headless();
    session.set_screens(screens);
    session
        .apply_plan(&plan.plan)
        .expect("two-screen plan applies");
    let mut scales = std::collections::BTreeSet::new();
    for record in session.windows() {
        if record.config.screen.as_deref() == Some("HDMI-A-1") {
            scales.insert((record.spec.scale * 100.0).round() as i32);
        }
    }
    assert_eq!(scales, [150].into_iter().collect());
}
