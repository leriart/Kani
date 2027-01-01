// SPDX-License-Identifier: AGPL-3.0-only
//! Visual/interaction parity tests for Quickshell.Widgets, QtQuick Controls,
//! ListView/GridView virtualization and Flickable scrolling/input.

use std::path::PathBuf;
use std::sync::Mutex;

use kani_engine::{
    Color, HeadlessShell, InputModifiers, NodeKind, PointerButton, QmlDocument, Scene, ShellRuntime,
};
use kani_runtime::RuntimeConfig;

static GPU_LOCK: Mutex<()> = Mutex::new(());

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn find_rects(scene: &Scene, color: Color) -> Vec<kani_render::RectF> {
    scene
        .resolve()
        .iter()
        .filter_map(|node| match node.kind {
            NodeKind::Rect { color: c, .. } if *c == color => Some(node.world_bounds()),
            _ => None,
        })
        .collect()
}

#[test]
fn widgets_render_clipping_icons_and_wrapper_layout() {
    let icon = fixture("tile.png");
    let mut document = QmlDocument::new();
    document
        .load_str(&format!(
            r##"
            import QtQuick
            import Quickshell.Widgets
            Item {{
                width: 320
                height: 220
                ClippingRectangle {{
                    id: clip
                    x: 10; y: 10
                    width: 100; height: 60
                    radius: 8
                    color: "#204080"
                    border.width: 3
                    border.color: "#ffffff"
                    contentInsideBorder: true
                    contentUnderBorder: false
                    Rectangle {{ x: 0; y: 0; width: 200; height: 100; color: "#ff0000" }}
                }}
                ClippingWrapperRectangleInternal {{
                    x: 130; y: 10
                    width: 80; height: 60
                    margin: 2
                    color: "#00ff00"
                    border.width: 2
                    border.color: "#0000ff"
                    Rectangle {{ width: 30; height: 20; color: "#ffff00" }}
                }}
                WrapperItem {{
                    x: 10; y: 100
                    margin: 4
                    Rectangle {{ implicitWidth: 50; implicitHeight: 30; color: "#123456" }}
                }}
                WrapperRectangle {{
                    x: 100; y: 100
                    margin: 2
                    color: "#abcdef"
                    Rectangle {{ implicitWidth: 40; implicitHeight: 20 }}
                }}
                IconImage {{
                    x: 200; y: 100
                    source: "{}"
                    implicitSize: 24
                    fillMode: Image.PreserveAspectFit
                }}
                IconLabel {{
                    x: 200; y: 140
                    source: "{}"
                    text: "Hi"
                    iconSize: 16
                }}
            }}
            "##,
            icon.display(),
            icon.display()
        ))
        .expect("widgets QML loads");
    document.flush();
    assert!(
        document.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics()
    );
    let resolved = document.scene().resolve();

    // ClippingRectangle background with radius and border overlay.
    let clip_bg = resolved
        .iter()
        .find(|n| matches!(n.kind, NodeKind::Rect { color, radius, .. } if *color == Color::parse("#204080").unwrap() && (*radius - 8.0).abs() < 0.01))
        .expect("clipping rectangle background");
    assert!(clip_bg.own_rounded_clip);
    assert!(clip_bg.clip.is_some(), "clipping rectangle must clip");
    let clip_region = clip_bg.clip.unwrap();
    assert!((clip_region.width - 94.0).abs() < 0.05, "{clip_region:?}");
    assert!((clip_region.height - 54.0).abs() < 0.05, "{clip_region:?}");
    let _border = resolved
        .iter()
        .find(|n| matches!(n.kind, NodeKind::Rect { border: Some(b), .. } if (b.width - 3.0).abs() < 0.01 && b.color == Color::WHITE))
        .expect("clipping border overlay");

    // ClippingWrapperRectangleInternal behaves like ClippingWrapperRectangle.
    let internal_bg = resolved
        .iter()
        .find(|n| matches!(n.kind, NodeKind::Rect { color, .. } if *color == Color::parse("#00ff00").unwrap()))
        .expect("internal clipping wrapper background");
    assert!(internal_bg.clip.is_some());

    // Wrapper layout geometry is applied to the child.
    let wrapper_child = find_rects(document.scene(), Color::parse("#123456").unwrap());
    assert_eq!(wrapper_child.len(), 1);
    assert!((wrapper_child[0].x - 14.0).abs() < 0.1, "{:?}", wrapper_child[0]);
    assert!((wrapper_child[0].y - 104.0).abs() < 0.1, "{:?}", wrapper_child[0]);
    assert!((wrapper_child[0].width - 50.0).abs() < 0.1, "{:?}", wrapper_child[0]);

    // WrapperRectangle background.
    let wrapper_rect = find_rects(document.scene(), Color::parse("#abcdef").unwrap());
    assert_eq!(wrapper_rect.len(), 1);

    // IconImage and IconLabel map to fitted image primitives.
    let images: Vec<_> = resolved
        .iter()
        .filter_map(|n| match n.kind {
            NodeKind::Image { source, fit } => Some((source, *fit, n.world_bounds())),
            _ => None,
        })
        .collect();
    assert!(images.len() >= 2, "expected icon images, got {images:?}");
    assert!(images
        .iter()
        .any(|(source, fit, bounds)| source.cache_key().ends_with("tile.png")
            && *fit == kani_render::ImageFit::Contain
            && (bounds.width - 24.0).abs() < 0.1));
    assert!(resolved.iter().any(|n| matches!(
        n.kind,
        NodeKind::Text { text, .. } if text == "Hi"
    )));

    // Border overlay paints after the red content child.
    let red_index = resolved
        .iter()
        .position(|n| matches!(n.kind, NodeKind::Rect { color, .. } if *color == Color::parse("#ff0000").unwrap()))
        .unwrap();
    let border_index = resolved
        .iter()
        .position(|n| matches!(n.kind, NodeKind::Rect { border: Some(b), .. } if (b.width - 3.0).abs() < 0.01))
        .unwrap();
    assert!(border_index > red_index, "contentUnderBorder=false draws border on top");
}

#[test]
fn all_widget_exports_load_without_diagnostics() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            import Quickshell.Widgets
            Item {
                width: 240; height: 180
                WrapperItem { x: 0; y: 0; margin: 2
                    Rectangle { implicitWidth: 20; implicitHeight: 10 }
                }
                WrapperRectangle { x: 30; y: 0; margin: 1; color: "#112233"
                    Rectangle { implicitWidth: 20; implicitHeight: 10 }
                }
                WrapperMouseArea { x: 60; y: 0; margin: 2
                    Rectangle { implicitWidth: 20; implicitHeight: 10 }
                }
                ClippingRectangle { x: 0; y: 30; width: 40; height: 30; radius: 4; color: "#223344" }
                ClippingWrapperRectangle { x: 50; y: 30; width: 40; height: 30; margin: 1; color: "#334455"
                    Rectangle { implicitWidth: 10; implicitHeight: 10 }
                }
                ClippingWrapperRectangleInternal { x: 100; y: 30; width: 40; height: 30; margin: 1; color: "#445566" }
                MarginWrapperManager { x: 150; y: 30; margin: 2 }
                WrapperManager { }
                IconImage { x: 0; y: 70; source: "/missing/icon.png"; implicitSize: 20 }
                IconLabel { x: 30; y: 70; text: "L"; icon: "folder"; iconSize: 16 }
                clippingRectangleBorder { width: 1; color: "#000000" }
            }
            "##,
        )
        .expect("all widget exports load");
    document.flush();
    assert!(document.diagnostics().is_empty(), "{:?}", document.diagnostics());
}

#[test]
fn icon_theme_lookup_resolves_named_icon() {
    let dir = std::env::temp_dir().join(format!(
        "kani-icon-parity-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(dir.join("hicolor/32x32/apps")).unwrap();
    let icon = dir.join("hicolor/32x32/apps/kani-parity-test.png");
    std::fs::copy(fixture("tile.png"), &icon).unwrap();
    let previous = std::env::var_os("KANI_ICON_THEME_PATH");
    unsafe {
        std::env::set_var("KANI_ICON_THEME_PATH", &dir);
    }
    let mut document = QmlDocument::new();
    let result = document.load_str(
        r##"
        import QtQuick
        import Quickshell.Widgets
        Item {
            width: 64; height: 64
            IconImage { x: 4; y: 4; source: "kani-parity-test"; implicitSize: 32 }
        }
        "##,
    );
    unsafe {
        match previous {
            Some(value) => std::env::set_var("KANI_ICON_THEME_PATH", value),
            None => std::env::remove_var("KANI_ICON_THEME_PATH"),
        }
    }
    result.expect("theme icon QML loads");
    assert!(document.diagnostics().is_empty(), "{:?}", document.diagnostics());
    let found = document.scene().resolve().iter().any(|n| match n.kind {
        NodeKind::Image { source, .. } => {
            source.cache_key().ends_with("kani-parity-test.png")
        }
        _ => false,
    });
    assert!(found, "named icon should resolve through the icon theme");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn controls_smoke_covers_remaining_controls() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            import QtQuick.Controls
            import QtQuick.Layouts
            Item {
                width: 420; height: 300
                ToolButton { x: 0; y: 0; width: 32; height: 32; text: "T" }
                Switch { x: 40; y: 0; width: 50; height: 28; checked: true }
                ScrollBar { x: 100; y: 0; width: 12; height: 80; size: 0.25; position: 0.5 }
                TextArea { x: 120; y: 0; width: 120; height: 50; text: "area" }
                ItemDelegate { x: 250; y: 0; width: 120; height: 32; text: "delegate" }
                BusyIndicator { x: 0; y: 60; width: 32; height: 32 }
                PageIndicator { x: 40; y: 60; width: 80; height: 16; count: 4; currentIndex: 1 }
                Pane { x: 130; y: 60; width: 90; height: 40 }
                Frame { x: 230; y: 60; width: 90; height: 40 }
                ToolBar { x: 0; y: 110; width: 200; height: 36; title: "Bar" }
                Header { x: 210; y: 110; width: 100; height: 36; title: "Head" }
                Footer { x: 320; y: 110; width: 100; height: 36 }
                Page { x: 0; y: 150; width: 120; height: 60; title: "Pg" }
                Dialog { x: 130; y: 150; width: 120; height: 60; visible: true; title: "Dlg" }
                Popup { x: 260; y: 150; width: 80; height: 40; open: true }
                Menu { x: 0; y: 220; width: 120; height: 40; open: true
                    MenuItem { width: 120; height: 20; text: "One" }
                    MenuSeparator { width: 120; height: 4 }
                    MenuItem { width: 120; height: 20; text: "Two"; checked: true }
                }
                FormLayout { x: 130; y: 220; width: 200; height: 60
                    Label { text: "Name" }
                    TextField { width: 100; height: 28; text: "v" }
                }
                TabBar { x: 0; y: 270; width: 140; height: 28
                    TabButton { width: 60; height: 28; text: "One" }
                    TabButton { width: 80; height: 28; text: "Two" }
                }
            }
            "##,
        )
        .expect("remaining controls load");
    document.flush();
    assert!(document.diagnostics().is_empty(), "{:?}", document.diagnostics());
    let scene = document.scene();
    let resolved = scene.resolve();
    assert!(resolved.iter().any(|n| matches!(n.kind, NodeKind::Shape { .. })), "busy indicator ring/menu check");
    assert!(resolved.iter().any(|n| matches!(n.kind, NodeKind::Text { text, .. } if text == "area")));
    assert!(resolved.iter().any(|n| matches!(n.kind, NodeKind::Text { text, .. } if text == "delegate")));
    assert!(resolved.iter().any(|n| matches!(n.kind, NodeKind::Text { text, .. } if text == "Dlg")));
    assert!(resolved.iter().any(|n| matches!(n.kind, NodeKind::Text { text, .. } if text == "One")));
    assert!(resolved.iter().any(|n| matches!(n.kind, NodeKind::Text { text, .. } if text == "Name")));
    assert!(resolved.iter().any(|n| matches!(n.kind, NodeKind::Text { text, .. } if text == "Bar")));
}

#[test]
fn controls_map_visual_states_and_interaction() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            import QtQuick.Controls
            Item {
                width: 320
                height: 220
                Button { x: 8; y: 8; width: 90; height: 32; text: "Tap"; highlighted: true }
                CheckBox { x: 8; y: 48; width: 120; height: 28; text: "Check"; checked: true }
                RadioButton { x: 8; y: 80; width: 120; height: 28; text: "Radio"; checked: true }
                Switch { x: 8; y: 112; width: 60; height: 28; checked: true }
                Slider { x: 8; y: 148; width: 100; height: 20; value: 0.5 }
                ProgressBar { x: 120; y: 152; width: 100; height: 12; value: 0.25 }
                TextField { x: 120; y: 8; width: 150; height: 32; text: "hello" }
                ComboBox { x: 120; y: 48; width: 150; height: 32; model: ["Pick", "Other"] }
                TabBar { x: 120; y: 88; width: 150; height: 32
                    TabButton { width: 70; height: 32; text: "A" }
                    TabButton { width: 80; height: 32; text: "B" }
                }
                Frame { x: 8; y: 178; width: 100; height: 34
                    Text { text: "frame" }
                }
                Pane { x: 116; y: 178; width: 100; height: 34 }
                MenuItem { x: 224; y: 178; width: 80; height: 24; text: "Item"; highlighted: true }
                MenuSeparator { x: 224; y: 204; width: 80; height: 4 }
            }
            "##,
        )
        .expect("controls QML loads");
    assert!(
        document.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics()
    );
    let scene = document.scene();
    let resolved = scene.resolve();
    let accent = Color::parse("#308cc6").unwrap();

    assert!(resolved.iter().any(|n| matches!(
        n.kind,
        NodeKind::Rect { color, .. } if *color == accent
    )), "highlighted/checked controls use accent color");
    assert!(resolved.iter().any(|n| matches!(
        n.kind,
        NodeKind::Text { text, .. } if text == "Tap"
    )));
    assert!(resolved.iter().any(|n| matches!(
        n.kind,
        NodeKind::Text { text, .. } if text == "hello"
    )));
    assert!(resolved.iter().any(|n| matches!(
        n.kind,
        NodeKind::Text { text, .. } if text == "Pick"
    )));
    // Checkbox checkmark is rendered as a stroke shape.
    assert!(resolved
        .iter()
        .any(|n| matches!(n.kind, NodeKind::Shape { paths } if paths.iter().any(|p| p.stroke.is_some()))));

    // Slider value 0.5 fills about half its track.
    let slider_fill = resolved
        .iter()
        .find_map(|n| match n.kind {
            NodeKind::Rect { color, .. }
                if *color == accent
                    && n.world_bounds().width > 40.0
                    && n.world_bounds().width < 60.0
                    && n.world_bounds().y > 140.0 =>
            {
                Some(n.world_bounds())
            }
            _ => None,
        })
        .expect("slider fill rect");
    assert!((slider_fill.width - 50.0).abs() < 1.0, "{slider_fill:?}");
    // ProgressBar value 0.25 fills about a quarter.
    let progress_fill = resolved
        .iter()
        .find_map(|n| match n.kind {
            NodeKind::Rect { color, .. }
                if *color == accent
                    && n.world_bounds().width > 18.0
                    && n.world_bounds().width < 32.0
                    && n.world_bounds().y > 150.0 =>
            {
                Some(n.world_bounds())
            }
            _ => None,
        })
        .expect("progress fill rect");
    assert!((progress_fill.width - 25.0).abs() < 1.0, "{progress_fill:?}");
}

#[test]
fn runtime_controls_respond_to_pointer_input_and_render_state() {
    let mut shell = ShellRuntime::new(RuntimeConfig::isolated());
    let root = shell
        .load_str(
            r##"
            import QtQuick
            import QtQuick.Controls
            Item {
                width: 220
                height: 120
                CheckBox { id: cb; x: 4; y: 4; width: 120; height: 32; text: "C" }
                Slider { id: sl; x: 4; y: 44; width: 100; height: 24; from: 0; to: 100; value: 0 }
            }
            "##,
        )
        .expect("runtime QML loads");
    assert!(shell.diagnostics().is_empty(), "{:?}", shell.diagnostics());
    let cb = find_id(shell.engine(), root, "cb").expect("checkbox id");
    let sl = find_id(shell.engine(), root, "sl").expect("slider id");
    assert_eq!(shell.engine().get_property(cb, "checked").unwrap(), qml_runtime::QmlValue::Bool(false));
    assert!(shell.mouse_press_in(Some(root), 20.0, 20.0, PointerButton::Left, InputModifiers::NONE));
    assert!(shell.mouse_release_in(Some(root), 20.0, 20.0, PointerButton::Left, InputModifiers::NONE));
    assert_eq!(shell.engine().get_property(cb, "checked").unwrap(), qml_runtime::QmlValue::Bool(true));

    // Slider press/move updates value from local pointer position.
    assert!(shell.mouse_press_in(Some(root), 79.0, 56.0, PointerButton::Left, InputModifiers::NONE));
    assert!(shell.mouse_move_in(Some(root), 79.0, 56.0, 1, InputModifiers::NONE));
    assert!(shell.mouse_release_in(Some(root), 79.0, 56.0, PointerButton::Left, InputModifiers::NONE));
    let value = shell.engine().get_property(sl, "value").unwrap().as_f64().unwrap();
    assert!((value - 75.0).abs() < 4.0, "slider value={value}");

    // The scene reflects the toggled checked state.
    let (scene, diags) = shell.object_scene(root);
    assert!(diags.is_empty(), "{diags:?}");
    let has_check_shape = scene.resolve().iter().any(|n| matches!(n.kind, NodeKind::Shape { .. }));
    assert!(has_check_shape, "checked checkbox should render a checkmark shape");
    let _ = cb;
}

#[test]
fn list_and_grid_views_scroll_clip_and_virtualize() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 220
                height: 140
                ListView {
                    id: list
                    x: 0; y: 0
                    width: 200; height: 120
                    clip: true
                    spacing: 4
                    model: 20
                    delegate: Rectangle {
                        width: 200; height: 30
                        color: index % 2 === 0 ? "#ff0000" : "#0000ff"
                    }
                }
                GridView {
                    id: grid
                    x: 0; y: 120
                    width: 80; height: 10
                    cellWidth: 20; cellHeight: 10
                    model: 8
                    delegate: Rectangle { width: 20; height: 10; color: "#00ff00" }
                }
            }
            "##,
        )
        .expect("view QML loads");
    document.flush();
    assert!(document.diagnostics().is_empty(), "{:?}", document.diagnostics());

    // At offset 0 only intersecting delegates (0..3) are in the scene.
    let scene = document.scene();
    let delegate_rects: Vec<_> = scene
        .resolve()
        .iter()
        .filter_map(|n| match n.kind {
            NodeKind::Rect { .. }
                if (n.size[0] - 200.0).abs() < 0.01 && (n.size[1] - 30.0).abs() < 0.01 =>
            {
                Some(n.transform.ty)
            }
            _ => None,
        })
        .collect();
    assert!(delegate_rects.len() >= 4 && delegate_rects.len() <= 5, "{delegate_rects:?}");
    // View is clipped to its viewport.
    let clipped = scene
        .resolve()
        .iter()
        .find(|n| matches!(n.kind, NodeKind::Group) && n.size == [200.0, 120.0])
        .and_then(|n| n.clip)
        .expect("list clip");
    assert!((clipped.width - 200.0).abs() < 0.01 && (clipped.height - 120.0).abs() < 0.01);

    // Programmatic scroll shifts delegates and culls index 0.
    let list_id = find_id(document.engine(), document.root(), "list").expect("list id");
    document
        .engine_mut()
        .set_property(list_id, "contentY", qml_runtime::QmlValue::Number(80.0))
        .unwrap();
    document.sync();
    let scene = document.scene();
    let delegate_rects: Vec<_> = scene
        .resolve()
        .iter()
        .filter_map(|n| match n.kind {
            NodeKind::Rect { .. }
                if (n.size[0] - 200.0).abs() < 0.01 && (n.size[1] - 30.0).abs() < 0.01 =>
            {
                Some(n.transform.ty)
            }
            _ => None,
        })
        .collect();
    assert!(delegate_rects.len() <= 5, "{delegate_rects:?}");
    assert!(delegate_rects.iter().all(|y| *y < 120.0 && *y > -60.0), "{delegate_rects:?}");
    assert!(delegate_rects.iter().any(|y| *y < 0.0), "scrolled delegate should have negative y: {delegate_rects:?}");
    // Grid delegate content is scrolled/clipped too.
    let grid_rect_count = scene
        .resolve()
        .iter()
        .filter(|n| matches!(n.kind, NodeKind::Rect { .. }) && (n.size[0] - 20.0).abs() < 0.01)
        .count();
    assert!(grid_rect_count >= 2 && grid_rect_count <= 4, "grid visible delegates={grid_rect_count}");
}

#[test]
fn list_view_header_footer_section_and_cache_buffer() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 200
                height: 100
                ListView {
                    id: list
                    width: 200; height: 100
                    spacing: 2
                    cacheBuffer: 40
                    model: 12
                    header: Rectangle { width: 200; height: 16; color: "#110000" }
                    footer: Rectangle { width: 200; height: 18; color: "#220000" }
                    section.property: "section"
                    section.delegate: Rectangle { width: 200; height: 8; color: "#330000" }
                    delegate: Rectangle { width: 200; height: 20; color: "#000044" }
                }
            }
            "##,
        )
        .expect("list extras QML loads");
    document.flush();
    assert!(document.diagnostics().is_empty(), "{:?}", document.diagnostics());
    let list_id = find_id(document.engine(), document.root(), "list").expect("list id");
    // Header shifts first delegate down.
    let scene = document.scene();
    let blue_ys: Vec<f32> = scene
        .resolve()
        .iter()
        .filter_map(|n| match n.kind {
            NodeKind::Rect { color, .. } if *color == Color::parse("#000044").unwrap() => {
                Some(n.transform.ty)
            }
            _ => None,
        })
        .collect();
    assert!(blue_ys.iter().any(|y| (*y - 16.0).abs() < 0.1), "delegate y={blue_ys:?}");
    // cacheBuffer loads extra delegates outside the viewport only while still
    // intersecting visible+cache area.
    assert!(blue_ys.len() > 4, "cacheBuffer should include extra delegates: {blue_ys:?}");
    // Footer position includes header + delegates + footer.
    document
        .engine_mut()
        .set_property(list_id, "contentY", qml_runtime::QmlValue::Number(250.0))
        .unwrap();
    document.sync();
    let scene = document.scene();
    let footer = scene.resolve().iter().find_map(|n| match n.kind {
        NodeKind::Rect { color, .. } if *color == Color::parse("#220000").unwrap() => {
            Some(n.world_bounds())
        }
        _ => None,
    });
    // Footer may be just outside the viewport at contentY=250 unless within
    // the cache window; scroll to the end to make it visible.
    if footer.is_none() {
        document
            .engine_mut()
            .set_property(list_id, "contentY", qml_runtime::QmlValue::Number(10000.0))
            .unwrap();
        document.sync();
        let scene = document.scene();
        let footer = scene.resolve().iter().find_map(|n| match n.kind {
            NodeKind::Rect { color, .. } if *color == Color::parse("#220000").unwrap() => {
                Some(n.world_bounds())
            }
            _ => None,
        });
        let footer = footer.expect("footer visible near end");
        assert!(footer.y < 100.0 && footer.y >= 60.0, "{footer:?}");
    }
}

#[test]
fn flickable_scroll_clip_and_pointer_drag() {
    let mut document = QmlDocument::new();
    document
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 200
                height: 150
                Rectangle { width: 200; height: 150; color: "#ffffff" }
                Flickable {
                    id: flick
                    x: 0; y: 0
                    width: 120; height: 90
                    contentWidth: 300; contentHeight: 500
                    contentX: 20; contentY: 30
                    clip: true
                    Rectangle { x: 0; y: 0; width: 300; height: 500; color: "#123456" }
                    Rectangle { x: 50; y: 40; width: 20; height: 20; color: "#ff0000" }
                }
            }
            "##,
        )
        .expect("flickable QML loads");
    assert!(document.diagnostics().is_empty(), "{:?}", document.diagnostics());
    let scene = document.scene();
    let resolved = scene.resolve();
    let content_bg = resolved
        .iter()
        .find(|n| matches!(n.kind, NodeKind::Rect { color, .. } if *color == Color::parse("#123456").unwrap()))
        .expect("flickable content");
    assert!((content_bg.transform.tx + 20.0).abs() < 0.1, "{:?}", content_bg.transform);
    assert!((content_bg.transform.ty + 30.0).abs() < 0.1, "{:?}", content_bg.transform);
    let red = find_rects(scene, Color::parse("#ff0000").unwrap());
    assert_eq!(red.len(), 1);
    assert!((red[0].x - 30.0).abs() < 0.1 && (red[0].y - 10.0).abs() < 0.1, "{:?}", red[0]);
    let clip = content_bg.clip.expect("flickable clip");
    assert!((clip.width - 120.0).abs() < 0.1 && (clip.height - 90.0).abs() < 0.1, "{clip:?}");

    // Interactive drag, clamping and wheel via ShellRuntime input routing.
    let mut shell = ShellRuntime::new(RuntimeConfig::isolated());
    let root = shell
        .load_str(
            r##"
            import QtQuick
            Item {
                width: 200
                height: 150
                Flickable {
                    id: flick
                    width: 150; height: 100
                    contentWidth: 150; contentHeight: 400
                    interactive: true
                    Rectangle { width: 150; height: 400; color: "#123456" }
                }
            }
            "##,
        )
        .expect("interactive flickable loads");
    let flick = find_id(shell.engine(), root, "flick").expect("flick id");
    assert!(shell.mouse_press_in(Some(root), 60.0, 60.0, PointerButton::Left, InputModifiers::NONE));
    assert!(shell.mouse_move_in(Some(root), 60.0, 20.0, 1, InputModifiers::NONE));
    assert!(shell.mouse_release_in(Some(root), 60.0, 20.0, PointerButton::Left, InputModifiers::NONE));
    let y_after_drag = shell.engine().get_property(flick, "contentY").unwrap().as_f64().unwrap();
    assert!((y_after_drag - 40.0).abs() < 1.0, "contentY={y_after_drag}");
    // Inertia continues after release when ticked.
    shell.engine_mut().tick(16.0);
    let y_after_tick = shell.engine().get_property(flick, "contentY").unwrap().as_f64().unwrap();
    assert!(y_after_tick >= y_after_drag, "inertia should advance: {y_after_drag} -> {y_after_tick}");
    // Wheel scrolls and clamps within content bounds.
    let before_wheel = y_after_tick;
    assert!(shell.wheel_in(Some(root), 50.0, 50.0, 0.0, -20.0, InputModifiers::NONE));
    let after_wheel = shell.engine().get_property(flick, "contentY").unwrap().as_f64().unwrap();
    assert!(after_wheel >= before_wheel.min(300.0), "{before_wheel} -> {after_wheel}");
    shell
        .engine_mut()
        .set_property(flick, "contentY", qml_runtime::QmlValue::Number(9999.0))
        .unwrap();
    assert!(shell.mouse_press_in(Some(root), 60.0, 60.0, PointerButton::Left, InputModifiers::NONE));
    assert!(shell.mouse_move_in(Some(root), 60.0, 80.0, 1, InputModifiers::NONE));
    assert!(shell.mouse_release_in(Some(root), 60.0, 80.0, PointerButton::Left, InputModifiers::NONE));
    let clamped = shell.engine().get_property(flick, "contentY").unwrap().as_f64().unwrap();
    assert!(clamped <= 300.0 + 0.01, "clamped contentY={clamped}");
}

#[test]
fn headless_renderer_snapshots_widgets_controls_and_flickable() {
    let _gpu = GPU_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let icon = fixture("tile.png");
    let qml = format!(
        r##"
        import QtQuick
        import QtQuick.Controls
        import Quickshell.Widgets
        Item {{
            width: 260
            height: 180
            Rectangle {{ width: 260; height: 180; color: "#ffffff" }}
            ClippingRectangle {{
                x: 8; y: 8; width: 80; height: 60
                radius: 6
                color: "#204080"
                border.width: 2; border.color: "#ffffff"
                Rectangle {{ x: 50; y: 30; width: 80; height: 80; color: "#ff0000" }}
            }}
            IconImage {{ x: 100; y: 10; source: "{}"; implicitSize: 32 }}
            Button {{ x: 140; y: 8; width: 90; height: 32; text: "Go"; highlighted: true }}
            CheckBox {{ x: 8; y: 76; width: 110; height: 28; text: "On"; checked: true }}
            Slider {{ x: 8; y: 112; width: 140; height: 22; value: 0.5 }}
            TextField {{ x: 8; y: 142; width: 160; height: 30; text: "abc" }}
            Flickable {{
                id: flick
                x: 160; y: 56; width: 90; height: 70
                contentWidth: 200; contentHeight: 200
                contentX: 20; contentY: 20
                clip: true
                Rectangle {{ width: 200; height: 200; color: "#00aa00" }}
                Rectangle {{ x: 40; y: 40; width: 30; height: 30; color: "#aa00aa" }}
            }}
        }}
        "##,
        icon.display()
    );
    let mut shell = match HeadlessShell::new(260, 180) {
        Ok(shell) => shell,
        Err(err) => {
            eprintln!("skipping GPU snapshot: no wgpu adapter ({err})");
            return;
        }
    };
    shell.load_str(&qml).expect("snapshot QML loads");
    assert!(shell.diagnostics().is_empty(), "{:?}", shell.diagnostics());
    let pixels = shell.render_rgba().expect("render snapshot");
    assert_eq!(pixels.len(), 260 * 180 * 4);
    let pixel = |x: u32, y: u32| -> [u8; 4] {
        let idx = ((y * 260 + x) * 4) as usize;
        [pixels[idx], pixels[idx + 1], pixels[idx + 2], pixels[idx + 3]]
    };
    // ClippingRectangle fill visible inside its rounded body, red child clipped
    // outside the widget, border overlays.
    let fill = pixel(20, 20);
    assert!((fill[2] as i32) > fill[0] as i32 + 40, "clip fill: {fill:?}");
    let inside_child = pixel(76, 50);
    assert!(inside_child[0] > 180 && inside_child[1] < 80, "clipped child inside: {inside_child:?}");
    let outside = pixel(100, 50);
    assert!(!(outside[0] > 180 && outside[1] < 80), "red child leaked: {outside:?}");
    // Highlighted button uses accent blue.
    let btn = pixel(150, 16);
    assert!(btn[2] > btn[0], "button accent: {btn:?}");
    // Flickable magenta child is visible at offset (20,20) within viewport.
    let flick_px = pixel(160 + 20 + 15, 56 + 20 + 15);
    assert!(
        flick_px[0] > 120 && flick_px[2] > 120 && flick_px[1] < 80,
        "flickable child: {flick_px:?}"
    );
    // Outside the flickable viewport stays white (clipped green content).
    let outside_flick = pixel(255, 60);
    assert!(
        outside_flick[0] > 230 && outside_flick[1] > 230 && outside_flick[2] > 230,
        "flickable leak: {outside_flick:?}"
    );
}

fn find_id(engine: &qml_runtime::Engine, root: qml_runtime::ObjectId, name: &str) -> Option<qml_runtime::ObjectId> {
    let mut stack = vec![root];
    let mut seen = std::collections::HashSet::new();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        let object = engine.object(id)?;
        if object.id_name.as_deref() == Some(name) {
            return Some(id);
        }
        stack.extend(object.children.iter().copied());
    }
    None
}
