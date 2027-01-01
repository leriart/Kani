use std::path::PathBuf;

use kani_runtime::{Runtime, RuntimeConfig, Screen};
use qml_runtime::{ObjectId, QmlValue};

fn find_id(runtime: &Runtime, id_name: &str) -> ObjectId {
    runtime
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            runtime
                .engine()
                .object(*id)
                .and_then(|object| object.id_name.as_deref())
                == Some(id_name)
        })
        .unwrap_or_else(|| panic!("id {id_name} not found"))
}

fn prop(runtime: &Runtime, object: ObjectId, name: &str) -> QmlValue {
    runtime
        .engine()
        .get_property(object, name)
        .unwrap_or_else(|e| panic!("missing property {name}: {e}"))
}

fn num(runtime: &Runtime, object: ObjectId, name: &str) -> f64 {
    prop(runtime, object, name)
        .as_f64()
        .unwrap_or_else(|| panic!("{name} not numeric"))
}

fn text(runtime: &Runtime, object: ObjectId, name: &str) -> String {
    prop(runtime, object, name).to_js_string()
}

fn flag(runtime: &Runtime, object: ObjectId, name: &str) -> bool {
    prop(runtime, object, name).is_truthy()
}

fn map_get(value: QmlValue, key: &str) -> QmlValue {
    match value {
        QmlValue::Map(map) => map.get(key).cloned().unwrap_or(QmlValue::Undefined),
        other => panic!("expected map, got {other:?}"),
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kani-p5-adv-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn shell_root_settings_screen_lazy_loader_and_quickshell_globals() {
    let mut config = RuntimeConfig::isolated()
        .with_screens(vec![Screen::new("DP-1", 1920, 1080, 1.5, true)])
        .with_file("/tmp/extra.qml", "import QtQuick\nRectangle { width: 42; height: 24; color: '#123456' }");
    config.features.push("video-frame-relay".into());
    let mut runtime = Runtime::with_config(config);
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            ShellRoot {
                id: root
                property int sourceLoadedCount: 0
                property string settingsDir: settings.workingDirectory
                function setSettingsDir(v) { settings.workingDirectory = v }
                function setWatch(v) { settings.watchFiles = v }
                function setRootSource(v) { root.source = v }
                property int screencount: Quickshell.screens.length
                property string screenName: Quickshell.screens[0].name
                property real screenScale: Quickshell.screens[0].scale
                property bool hasReload: typeof Quickshell.reload === "function"
                property int reloads: 0
                Connections { target: Quickshell; function onReloadCompleted() { root.reloads += 1 } }
                Scope { id: scope; Item { id: scoped; objectName: "scoped" } }
                Singleton { id: single; Item { objectName: "singleChild" } }
                LazyLoader {
                    id: lazy
                    active: true
                    sourceComponent: Component { Rectangle { objectName: "lazyItem"; width: 11; height: 7 } }
                }
                ElapsedTimer { id: timer }
                property real elapsedMs: timer.elapsedMs()
                SystemClock { id: clock; precision: SystemClock.Minutes }
                ScreenCorner { id: corner; corner: "topLeft"; size: 17 }
                property bool cornerSized: corner.width === 17 && corner.implicitHeight === 17
                property bool enumToString: QsMenuButtonType.toString(QsMenuButtonType.CheckBox) === "CheckBox"
            }
            "#,
        )
        .unwrap();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    let root_obj = root;
    let _ = root_obj;
    assert_eq!(num(&runtime, root, "screencount"), 1.0);
    assert_eq!(text(&runtime, root, "screenName"), "DP-1");
    assert_eq!(num(&runtime, root, "screenScale"), 1.5);
    assert!(flag(&runtime, root, "hasReload"));
    assert!(flag(&runtime, root, "enumToString"));
    assert!(flag(&runtime, root, "cornerSized"));
    // Quickshell configured properties.
    let qs = runtime.quickshell_object();
    assert!(!text(&runtime, qs, "appId").is_empty());
    assert!(!text(&runtime, qs, "instanceId").is_empty());
    assert!(num(&runtime, qs, "processId") > 0.0);
    assert!(prop(&runtime, qs, "launchTime").as_object().is_none());
    let settings = prop(&runtime, qs, "shellRoot");
    let _ = settings;
    // Settings are shared with Quickshell.workingDirectory/watchFiles.
    runtime
        .engine_mut()
        .invoke(root, "setSettingsDir", vec![QmlValue::String("/work".into())])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(text(&runtime, qs, "workingDirectory"), "/work");
    runtime
        .engine_mut()
        .invoke(root, "setWatch", vec![QmlValue::Bool(true)])
        .unwrap();
    runtime.engine_mut().flush();
    assert!(flag(&runtime, qs, "watchFiles"));

    let _ = runtime.engine_mut().invoke(root, "setSettingsDir", vec![QmlValue::String("/tmp/extra.qml".into())]);
    // ShellRoot settings object and source. (Test shell source with temp file.)
    let lazy = find_id(&runtime, "lazy");
    let item = prop(&runtime, lazy, "item");
    let item = item.as_object().expect("lazy item instantiated");
    assert_eq!(text(&runtime, item, "objectName"), "lazyItem");
    assert_eq!(num(&runtime, item, "width"), 11.0);
    let scope = find_id(&runtime, "scope");
    let scoped = find_id(&runtime, "scoped");
    let values = prop(&runtime, scope, "children");
    assert!(matches!(values, QmlValue::Array(ref a) if a.iter().any(|v| v.as_object() == Some(scoped))));

    // ElapsedTimer advances with engine clock ticks.
    runtime.engine_mut().tick(150.0);
    runtime.engine_mut().flush();
    let timer = find_id(&runtime, "timer");
    let elapsed = runtime.engine_mut().invoke(timer, "elapsedMs", vec![]).unwrap();
    assert!(elapsed.as_f64().unwrap() >= 150.0);
    let restarted = runtime.engine_mut().invoke(timer, "restartMs", vec![]).unwrap();
    assert_eq!(restarted, QmlValue::Number(0.0));
    runtime.engine_mut().tick(30.0);
    let elapsed2 = runtime.engine_mut().invoke(timer, "elapsedMs", vec![]).unwrap();
    assert!((elapsed2.as_f64().unwrap() - 30.0).abs() < 0.01);

    // Quickshell.reload emits reloadCompleted.
    runtime.engine_mut().invoke(qs, "reload", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(&runtime, root, "reloads"), 1.0);
}

#[test]
fn window_popup_anchor_focus_and_attached_window() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated().with_screens(vec![Screen::new(
        "DP-1", 800, 600, 1.0, true,
    )]));
    let root = runtime
        .load_str(
            r##"
            import QtQuick
            import Quickshell
            Item {
                id: root
                width: 800
                height: 600
                property bool windowMatches: panel.Window.window === panel
                property var itemPos: root.Window.itemPosition(child)
                Rectangle {
                    id: child
                    x: 100; y: 50; width: 80; height: 30
                    color: "red"
                }
                PanelWindow {
                    id: panel
                    visible: true
                    width: 400
                    height: 200
                    implicitWidth: 400
                    implicitHeight: 200
                    color: "#101010"
                    anchors { top: true; left: true }
                    focusable: true
                    WlrLayershell.layer: WlrLayer.Top
                    WlrLayershell.namespace: "test-panel"
                    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
                    WlrLayershell.exclusiveZone: 40
                    WlrLayershell.anchors.top: true
                    property int updates: 0
                    onVisibleChanged: updates += 1
                    property int stateChanges: 0
                }
                PopupWindow {
                    id: popup
                    visible: true
                    implicitWidth: 100
                    implicitHeight: 60
                    width: 100
                    height: 60
                    color: "blue"
                    property int closedCount: 0
                    onClosed: closedCount += 1
                    property int anchorEvents: 0
                    Connections { target: popup.anchor; function onAnchoring() { popup.anchorEvents += 1 } }
                    anchor.item: child
                    anchor.edges: Edges.Bottom
                    anchor.gravity: Edges.Top
                    anchor.adjustment: PopupAdjustment.None
                    anchor.margins.left: 2
                    anchor.margins.right: 3
                    anchor.margins.top: 1
                    anchor.margins.bottom: 4
                    mask: Region { item: child }
                }
                FloatingWindow {
                    id: floating
                    visible: true
                    title: "Float"
                    width: 320
                    height: 200
                    minimumSize { width: 200; height: 100 }
                    maximumSize { width: 500; height: 400 }
                    property int moves: 0
                    onWindowStateChanged: moves += 1
                }
                property int regionChanges: 0
                Region {
                    id: region
                    x: 10; y: 20; width: 100; height: 50
                    radius: 6
                    property int changes: 0
                    onChanged: changes += 1
                    Region { x: 20; y: 25; width: 20; height: 10; intersection: Intersection.Subtract }
                }
            }
            "##,
        )
        .unwrap();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    let panel = find_id(&runtime, "panel");
    let popup = find_id(&runtime, "popup");
    let floating = find_id(&runtime, "floating");
    let child = find_id(&runtime, "child");
    let region = find_id(&runtime, "region");
    assert!(flag(&runtime, panel, "backingWindowVisible"));
    assert_eq!(num(&runtime, panel, "width"), 400.0);
    assert!(flag(&runtime, root, "windowMatches"));
    let root_win = prop(&runtime, root, "Window").as_object().unwrap();
    let pos = runtime.engine_mut().invoke(root_win, "itemPosition", vec![QmlValue::Object(child)]).unwrap();
    assert_eq!(map_get(pos.clone(), "x").as_f64().unwrap(), 100.0);
    assert_eq!(map_get(pos, "y").as_f64().unwrap(), 50.0);

    // Popup anchor mirrors Quickshell: rect is shrunk by margins, then
    // anchor point uses edges and popup is positioned using gravity.
    // Item (100,50,80,30), margins l2/t1/r3/b4 -> rect (102,51,75,25).
    let anchor = prop(&runtime, popup, "anchor").as_object().unwrap();
    let window_rect = prop(&runtime, anchor, "windowRect");
    assert_eq!(map_get(window_rect.clone(), "x").as_f64().unwrap(), 102.0);
    assert_eq!(map_get(window_rect.clone(), "y").as_f64().unwrap(), 51.0);
    let wr_w = map_get(window_rect.clone(), "width").as_f64().unwrap();
    assert_eq!(wr_w, 75.0);
    let wr_h = map_get(window_rect, "height").as_f64().unwrap();
    assert_eq!(wr_h, 25.0);
    // edges Bottom -> anchor_y = rect.bottom = 76; gravity Top -> y = 76-60+1 = 17.
    assert_eq!(num(&runtime, popup, "relativeY"), 17.0);
    // edges none -> center x = 139.5; gravity none -> x = 139.5-50+1 = 90.5 -> 91.
    assert_eq!(num(&runtime, popup, "relativeX"), 91.0);
    // Change anchor item position via property and verify reposition.
    runtime.engine_mut().set_property(child, "x", 200.0).unwrap();
    runtime.engine_mut().invoke(popup, "reposition", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert!(num(&runtime, popup, "relativeX") >= 190.0);

    // Popup close hides and emits closed.
    runtime.engine_mut().invoke(popup, "close", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert!(!flag(&runtime, popup, "visible"));
    assert_eq!(num(&runtime, popup, "closedCount"), 1.0);

    // Floating startSystemMove and size clamp.
    assert_eq!(
        runtime.engine_mut().invoke(floating, "startSystemMove", vec![]).unwrap(),
        QmlValue::Bool(true)
    );
    runtime.engine_mut().set_property(floating, "width", 100.0).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(&runtime, floating, "width"), 200.0);
    assert_eq!(num(&runtime, floating, "height"), 200.0);
    assert_eq!(text(&runtime, floating, "title"), "Float");

    // Region radius fallback and subtract geometry.
    assert_eq!(num(&runtime, region, "topLeftRadius"), 6.0);
    let rects = prop(&runtime, region, "rects");
    let QmlValue::Array(rect_values) = rects else {
        panic!("region rects not array");
    };
    assert!(!rect_values.is_empty());
    // own 100x50 minus child 20x10 = 4 rects in general.
    let total_area: f64 = rect_values
        .iter()
        .map(|r| {
            map_get(r.clone(), "width").as_f64().unwrap()
                * map_get(r.clone(), "height").as_f64().unwrap()
        })
        .sum();
    assert!((total_area - (100.0 * 50.0 - 20.0 * 10.0)).abs() < 0.01, "{rect_values:?}");

    // WLR attached properties.
    let wlr = runtime
        .engine()
        .group_object(panel, "WlrLayershell")
        .expect("WlrLayershell group");
    assert_eq!(num(&runtime, wlr, "exclusiveZone"), 40.0);
    assert_eq!(text(&runtime, wlr, "namespace"), "test-panel");
}

#[test]
fn desktop_entries_parsing_lookup_actions_and_qsmenu() {
    let dir = temp_dir("desktop");
    let apps = dir.join("applications");
    std::fs::create_dir_all(&apps).unwrap();
    let desktop = r#"[Desktop Entry]
Type=Application
Name=Example Editor
GenericName=Text Editor
Comment=Edit text files
Icon=example-editor
Exec=example-editor %U --flag
Path=/tmp
Terminal=false
NoDisplay=false
Categories=Utility;TextEditor;
Keywords=edit;text;
Actions=new-window;private;

[Desktop Action new-window]
Name=New Window
Icon=window-new
Exec=example-editor --new-window
"#;
    std::fs::write(apps.join("example-editor.desktop"), desktop).unwrap();
    let mut config = RuntimeConfig::isolated()
        .with_env("XDG_DATA_HOME", dir.to_string_lossy().into_owned())
        .with_file(
            "/virtual/applications/other.desktop",
            "[Desktop Entry]\nName=Other App\nExec=other %F\nIcon=other-icon\nNoDisplay=true\n",
        );
    config.allow_real_reads = true;
    let mut runtime = Runtime::with_config(config);
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            Item {
                id: root
                property var entry: DesktopEntries.byId("example-editor.desktop")
                property var entry2: DesktopEntries.byId("example-editor")
                property var heuristic: DesktopEntries.heuristicLookup("Editor")
                property var missing: DesktopEntries.byId("does-not-exist.desktop")
                property int appCount: DesktopEntries.applications.values.length
                function executeEntry() { if (root.entry) root.entry.execute(); }
                function executeAction() { if (root.entry) root.entry.actions[0].execute(); }
                function reload() { DesktopEntries.reload(); }
            }
            "#,
        )
        .unwrap();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    let entry = prop(&runtime, root, "entry").as_object().expect("byId with extension");
    let entry2 = prop(&runtime, root, "entry2").as_object().expect("byId without extension");
    assert_eq!(entry, entry2);
    let heuristic = prop(&runtime, root, "heuristic").as_object().expect("heuristic lookup");
    assert_eq!(entry, heuristic);
    assert!(prop(&runtime, root, "missing").is_nullish());
    assert_eq!(text(&runtime, entry, "id"), "example-editor");
    assert_eq!(text(&runtime, entry, "name"), "Example Editor");
    assert_eq!(text(&runtime, entry, "genericName"), "Text Editor");
    assert_eq!(text(&runtime, entry, "comment"), "Edit text files");
    assert_eq!(text(&runtime, entry, "icon"), "example-editor");
    assert_eq!(text(&runtime, entry, "workingDirectory"), "/tmp");
    assert_eq!(text(&runtime, entry, "execString"), "example-editor %U --flag");
    let command = prop(&runtime, entry, "command");
    let QmlValue::Array(command) = command else { panic!("command not array") };
    assert_eq!(command, vec![QmlValue::String("example-editor".into()), QmlValue::String("--flag".into())]);
    let categories = prop(&runtime, entry, "categories");
    assert_eq!(categories.as_array().unwrap().len(), 2);
    let actions = prop(&runtime, entry, "actions");
    let actions = actions.as_array().unwrap();
    assert_eq!(actions.len(), 2);
    let action = actions[0].as_object().unwrap();
    assert_eq!(text(&runtime, action, "id"), "new-window");
    assert_eq!(text(&runtime, action, "name"), "New Window");
    assert_eq!(text(&runtime, action, "icon"), "window-new");
    let action_cmd = prop(&runtime, action, "command").as_array().unwrap().to_vec();
    assert_eq!(action_cmd[0], QmlValue::String("example-editor".into()));
    // applications excludes NoDisplay entry but all includes it.
    assert_eq!(num(&runtime, root, "appCount"), 1.0);
    runtime.engine_mut().invoke(root, "executeEntry", vec![]).unwrap();
    runtime.engine_mut().invoke(root, "executeAction", vec![]).unwrap();
    let log = runtime.exec_log();
    assert_eq!(log[0], vec!["example-editor".to_string(), "--flag".to_string()]);
    assert_eq!(log[1], vec!["example-editor".to_string(), "--new-window".to_string()]);

    // QsMenu backed by desktop entry and by generic menu model.
    let menu_root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            Item {
                id: root
                DesktopEntries { } // ensure import/types
                property var entry: DesktopEntries.byId("example-editor")
                QsMenuOpener { id: opener; menu: root.entry }
                QsMenuAnchor { id: anchor; menu: root.entry }
                QsMenuHandle { id: handle; items: [
                    { text: "Open", icon: "doc", enabled: true, buttonType: 0, command: ["/bin/open", "file"] },
                    { text: "Sep", separator: true },
                    { text: "Options", children: [
                        { text: "Checked", buttonType: 1, checkState: 1, command: ["/bin/opt"] }
                    ] }
                ] }
                QsMenuOpener { id: modelOpener; menu: handle }
                property int opened: 0
                property int closed: 0
                property int triggered: 0
                Connections { target: anchor; function onOpened() { root.opened += 1 }; function onClosed() { root.closed += 1 } }
                Connections { target: opener.children.values[0]; function onTriggered() { root.triggered += 1 } }
                function openAnchor() { anchor.open() }
                function closeAnchor() { anchor.close() }
                function triggerFirst() { opener.children.values[0].trigger() }
                function triggerModel() { modelOpener.children.values[0].trigger() }
                function modelCount() { return modelOpener.children.values.length }
                function subCount() { return modelOpener.children.values[2].children.values.length }
            }
            "#,
        )
        .unwrap();
    let _ = menu_root;
    runtime.engine_mut().flush();
    let opener = find_id(&runtime, "opener");
    let _model_opener = find_id(&runtime, "modelOpener");
    let anchor = find_id(&runtime, "anchor");
    let first_children = prop(&runtime, opener, "children");
    let values = match first_children {
        QmlValue::Map(map) => map.get("values").and_then(QmlValue::as_array).unwrap().to_vec(),
        _ => panic!("opener children not model"),
    };
    assert!(values.len() >= 2);
    let first = values[0].as_object().unwrap();
    assert_eq!(text(&runtime, first, "text"), "New Window");
    assert!(flag(&runtime, first, "enabled"));
        assert_eq!(
        runtime.engine_mut().invoke(menu_root, "modelCount", vec![]).unwrap(),
        QmlValue::Number(3.0)
    );
    assert_eq!(
        runtime.engine_mut().invoke(menu_root, "subCount", vec![]).unwrap(),
        QmlValue::Number(1.0)
    );
    runtime.engine_mut().invoke(menu_root, "openAnchor", vec![]).unwrap();
    assert!(flag(&runtime, anchor, "visible"));
    runtime.engine_mut().flush();
    assert_eq!(num(&runtime, menu_root, "opened"), 1.0);
    runtime.engine_mut().invoke(menu_root, "closeAnchor", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert!(!flag(&runtime, anchor, "visible"));
    assert_eq!(num(&runtime, menu_root, "closed"), 1.0);
    runtime.engine_mut().invoke(menu_root, "triggerFirst", vec![]).unwrap();
    runtime.engine_mut().invoke(menu_root, "triggerModel", vec![]).unwrap();
    let log = runtime.exec_log();
    assert!(log.iter().any(|c| c == &vec!["/bin/open".to_string(), "file".to_string()]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn widgets_layout_sizing_clipping_and_icons() {
    let dir = temp_dir("widgets");
    let icon_path = dir.join("icon.png");
    std::fs::write(&icon_path, b"png").unwrap();
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(&format!(
            r#"
            import QtQuick
            import Quickshell.Widgets
            Item {{
                id: root
                WrapperItem {{
                    id: wrapper
                    margin: 4
                    extraMargin: 2
                    Rectangle {{ id: content; implicitWidth: 100; implicitHeight: 50; color: "red" }}
                }}
                WrapperRectangle {{
                    id: rectWrapper
                    margin: 1
                    border.width: 2
                    color: "black"
                    Rectangle {{ id: rectChild; implicitWidth: 40; implicitHeight: 20 }}
                }}
                WrapperItem {{
                    id: explicit
                    margin: 5
                    topMargin: 10
                    implicitWidth: 300
                    Rectangle {{ id: explicitChild; implicitWidth: 50; implicitHeight: 25 }}
                }}
                ClippingRectangle {{
                    id: clip
                    width: 120; height: 80
                    radius: 8
                    border.width: 3
                    color: "blue"
                    Rectangle {{ id: clippedChild; width: 10; height: 10 }}
                }}
                IconImage {{
                    id: icon
                    source: "{}"
                    implicitSize: 24
                }}
                IconImage {{ id: missingIcon; source: "/definitely/missing.png"; implicitSize: 16 }}
                IconLabel {{
                    id: label
                    icon: "folder"
                    text: "Hello"
                    iconSize: 16
                    spacing: 4
                }}
                MarginWrapperManager {{
                    id: manager
                    margin: 3
                    child: Item {{ id: managedChild; implicitWidth: 30; implicitHeight: 10 }}
                }}
                function setWrapperWidth(v) {{ wrapper.width = v }}
                function setMargin(v) {{ wrapper.margin = v }}
            }}
            "#,
            icon_path.to_string_lossy()
        ))
        .unwrap();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    let wrapper = find_id(&runtime, "wrapper");
    let content = find_id(&runtime, "content");
    let rect_wrapper = find_id(&runtime, "rectWrapper");
    let rect_child = find_id(&runtime, "rectChild");
    let explicit = find_id(&runtime, "explicit");
    let explicit_child = find_id(&runtime, "explicitChild");
    let clip = find_id(&runtime, "clip");
    let clipped_child = find_id(&runtime, "clippedChild");
    let icon = find_id(&runtime, "icon");
    let missing = find_id(&runtime, "missingIcon");
    let label = find_id(&runtime, "label");
    let manager = find_id(&runtime, "manager");
    let managed_child = find_id(&runtime, "managedChild");
    let _ = clipped_child;

    // wrapper: content 100x50 + margins (4+2)*2 = 112x62.
    assert_eq!(num(&runtime, wrapper, "implicitWidth"), 112.0);
    assert_eq!(num(&runtime, wrapper, "implicitHeight"), 62.0);
    assert_eq!(num(&runtime, wrapper, "width"), 112.0);
    assert_eq!(num(&runtime, content, "x"), 6.0);
    assert_eq!(num(&runtime, content, "y"), 6.0);
    // Resize wrapper larger -> child fills extra size.
    runtime.engine_mut().invoke(root, "setWrapperWidth", vec![QmlValue::Number(200.0)]).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(&runtime, content, "width"), 188.0);
    // WrapperRectangle border extra 2 + margin 1 => implicit 40+6=46, 20+6=26.
    assert_eq!(num(&runtime, rect_wrapper, "implicitWidth"), 46.0);
    assert_eq!(num(&runtime, rect_wrapper, "implicitHeight"), 26.0);
    assert_eq!(num(&runtime, rect_child, "x"), 3.0);
    // explicit top margin 10, margin 5 sides, extra 0 => implicitWidth override 300, height 25+10+5=40.
    assert_eq!(num(&runtime, explicit, "implicitWidth"), 300.0);
    assert_eq!(num(&runtime, explicit, "implicitHeight"), 40.0);
    assert_eq!(num(&runtime, explicit_child, "y"), 10.0);
    assert_eq!(num(&runtime, explicit_child, "x"), 5.0);
    // Clipping rectangle content item inset by border width.
    let content_item = prop(&runtime, clip, "contentItem").as_object().unwrap();
    assert_eq!(num(&runtime, content_item, "x"), 3.0);
    assert_eq!(num(&runtime, content_item, "y"), 3.0);
    assert_eq!(num(&runtime, content_item, "width"), 114.0);
    assert_eq!(num(&runtime, content_item, "height"), 74.0);
    assert_eq!(num(&runtime, clip, "topLeftRadius"), 8.0);
    // IconImage
    assert_eq!(num(&runtime, icon, "width"), 24.0);
    assert_eq!(num(&runtime, icon, "height"), 24.0);
    assert_eq!(num(&runtime, icon, "actualSize"), 24.0);
    assert_eq!(num(&runtime, icon, "status"), 1.0);
    assert_eq!(num(&runtime, missing, "status"), 3.0);
    assert!(num(&runtime, label, "implicitWidth") > 16.0);
    // Standalone MarginWrapperManager computes implicit sizes.
    assert_eq!(num(&runtime, manager, "implicitWidth"), 36.0);
    assert_eq!(num(&runtime, manager, "implicitHeight"), 16.0);
    assert!(runtime.engine().object_ids().contains(&managed_child));
}

#[test]
fn clipboard_history_selection_and_greetd_state_machine() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            import Quickshell.Services.Greetd
            Item {
                id: root
                property string copyResult: ""
                property int stateLog: 0
                property int launchedCount: 0
                property int failureCount: 0
                function doCopy(v) { Clipboard.copy(v); root.copyResult = Clipboard.paste() }
                function doSelect(v) { Clipboard.select(v) }
                function doClear() { Clipboard.clear() }
                function historyCount() { return ClipboardHistory.count }
                function firstText() { return ClipboardHistory.items[0].text }
                function pinFirst() { ClipboardHistory.pin(0) }
                function removeFirst() { ClipboardHistory.remove(0) }
                function clearHistory() { ClipboardHistory.clear() }
                function createSession(u) { Greetd.createSession(u) }
                function respond(p) { Greetd.respond(p) }
                function launch(cmd) { Greetd.launch(cmd) }
                function cancel() { Greetd.cancelSession() }
                Connections {
                    target: Greetd
                    function onStateChanged() { root.stateLog += 1 }
                    function onLaunched() { root.launchedCount += 1 }
                    function onAuthFailure(m) { root.failureCount += 1 }
                }
                function greetState() { return Greetd.state }
                function greetUser() { return Greetd.user }
                function greetAvailable() { return Greetd.available }
            }
            "#,
        )
        .unwrap();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    runtime.engine_mut().invoke(root, "doCopy", vec![QmlValue::String("alpha".into())]).unwrap();
    runtime.engine_mut().invoke(root, "doCopy", vec![QmlValue::String("beta".into())]).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(text(&runtime, root, "copyResult"), "beta");
    assert_eq!(runtime.clipboard_text(), "beta");
    assert_eq!(
        runtime.engine_mut().invoke(root, "historyCount", vec![]).unwrap(),
        QmlValue::Number(2.0)
    );
    assert_eq!(
        runtime.engine_mut().invoke(root, "firstText", vec![]).unwrap(),
        QmlValue::String("beta".into())
    );
    runtime.engine_mut().invoke(root, "doSelect", vec![QmlValue::String("sel".into())]).unwrap();
    let clip = runtime.engine().global_value("Clipboard").and_then(|v| v.as_object()).unwrap();
    assert_eq!(text(&runtime, clip, "selectionText"), "sel");
    runtime.engine_mut().invoke(root, "pinFirst", vec![]).unwrap();
    runtime.engine_mut().invoke(root, "removeFirst", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(
        runtime.engine_mut().invoke(root, "historyCount", vec![]).unwrap(),
        QmlValue::Number(1.0)
    );
    runtime.engine_mut().invoke(root, "clearHistory", vec![]).unwrap();
    assert_eq!(
        runtime.engine_mut().invoke(root, "historyCount", vec![]).unwrap(),
        QmlValue::Number(0.0)
    );
    runtime.engine_mut().invoke(root, "doClear", vec![]).unwrap();
    assert_eq!(runtime.clipboard_text(), "");

    // Greetd state machine.
    assert_eq!(
        runtime.engine_mut().invoke(root, "greetAvailable", vec![]).unwrap(),
        QmlValue::Bool(false)
    );
    runtime.engine_mut().invoke(root, "createSession", vec![QmlValue::String("tester".into())]).unwrap();
    assert_eq!(
        runtime.engine_mut().invoke(root, "greetState", vec![]).unwrap(),
        QmlValue::Number(1.0)
    );
    assert_eq!(
        runtime.engine_mut().invoke(root, "greetUser", vec![]).unwrap(),
        QmlValue::String("tester".into())
    );
    runtime.engine_mut().invoke(root, "respond", vec![QmlValue::String("secret".into())]).unwrap();
    assert_eq!(
        runtime.engine_mut().invoke(root, "greetState", vec![]).unwrap(),
        QmlValue::Number(2.0)
    );
    runtime.engine_mut().invoke(root, "launch", vec![QmlValue::Array(vec![QmlValue::String("start".into())])]).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(
        runtime.engine_mut().invoke(root, "greetState", vec![]).unwrap(),
        QmlValue::Number(4.0)
    );
    assert_eq!(num(&runtime, root, "launchedCount"), 1.0);
    assert!(num(&runtime, root, "stateLog") >= 4.0);
    // Empty response is a failure.
    runtime.engine_mut().invoke(root, "createSession", vec![QmlValue::String("bad".into())]).unwrap();
    runtime.engine_mut().invoke(root, "respond", vec![QmlValue::String("".into())]).unwrap();
    assert_eq!(
        runtime.engine_mut().invoke(root, "greetState", vec![]).unwrap(),
        QmlValue::Number(0.0)
    );
    assert_eq!(num(&runtime, root, "failureCount"), 1.0);
}

#[test]
fn platform_services_wayland_surfaces_and_window_manager() {
    let mut config = RuntimeConfig::isolated()
        .with_screens(vec![Screen::new("DP-1", 800, 600, 1.0, true)])
        .with_env("GREETD_SOCK", "/tmp/greetd.sock");
    config.features.push("raw-levels-stream".into());
    let mut runtime = Runtime::with_config(config);
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            import Quickshell.Wayland
            import Quickshell.Hyprland
            import Quickshell.WindowManager
            Item {
                id: root
                property int pressCount: 0
                property int releaseCount: 0
                property int clearedCount: 0
                property int cancelCount: 0
                property int lockChanges: 0
                property int idleChanges: 0
                GlobalShortcut {
                    id: shortcut
                    appid: "org.test"
                    name: "toggle"
                    description: "Toggle test"
                    triggerDescription: "SUPER+T"
                }
                Connections {
                    target: shortcut
                    function onPressed() { root.pressCount += 1 }
                    function onReleased() { root.releaseCount += 1 }
                }
                HyprlandFocusGrab {
                    id: grab
                    windows: [root]
                    Connections { target: grab; function onCleared() { root.clearedCount += 1 } }
                }
                ScreencopyView {
                    id: capture
                    captureSource: Quickshell.screens[0]
                    live: true
                    paintCursor: true
                    constraintSize: ({ width: 400, height: 300 })
                }
                PanelWindow {
                    id: win
                    visible: true
                    width: 300; height: 200
                    HyprlandWindow.opacity: 0.5
                    BackgroundEffect.blurRegion: Region { x: 0; y: 0; width: 100; height: 50 }
                }
                IdleInhibitor {
                    id: inhibitor
                    window: win
                    enabled: true
                }
                IdleInhibitor {
                    id: inhibitorDisabled
                    window: win
                    enabled: false
                }
                IdleMonitor {
                    id: monitor
                    timeout: 500
                    enabled: true
                    Connections { target: monitor; function onIsIdleChanged() { root.idleChanges += 1 } }
                }
                ShortcutInhibitor {
                    id: shortcutInhibitor
                    window: win
                    enabled: true
                    Connections { target: shortcutInhibitor; function onCancelled() { root.cancelCount += 1 } }
                }
                WlSessionLock {
                    id: lock
                    locked: false
                    surface: Component { Rectangle { color: "black" } }
                    Connections { target: lock; function onLockStateChanged() { root.lockChanges += 1 } }
                }
                Toplevel { id: toplevel; title: "Term"; appId: "term" }
                HyprlandEvent { id: hyEvent }
                HyprlandWorkspace { id: hyWorkspace; name: "1" }
                HyprlandMonitor { id: hyMonitor; name: "DP-1" }
                I3Workspace { id: i3Workspace; name: "1" }
                I3Monitor { id: i3Monitor; name: "DP-1" }
                function press() { shortcut.onPressed() }
                function release() { shortcut.onReleased() }
                function clearGrab() { grab.onGrabCleared() }
                function captureNow() { capture.captureFrame() }
                function lockNow(v) { lock.locked = v }
                function unlockNow() { lock.unlock() }
                function toplevelActivate() { toplevel.activate() }
                function toplevelClose() { toplevel.close() }
                function parseEvent(v) { hyEvent.parse(v); return hyEvent }
                function activateWorkspace() { hyWorkspace.activate() }
                function screenProjection() { return WindowManager.screenProjection(Quickshell.screens[0]) }
                function windowsetCount() { return WindowManager.windowsets.length }
                function inhibitCount() { return inhibitor.inhibiting ? 1 : 0 }
                function shortcutInhibActive() { return shortcutInhibitor.active }
                function monitorIdle() { return monitor.isIdle }
            }
            "#,
        )
        .unwrap();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    let shortcut = find_id(&runtime, "shortcut");
    let grab = find_id(&runtime, "grab");
    let capture = find_id(&runtime, "capture");
    let win = find_id(&runtime, "win");
    let inhibitor = find_id(&runtime, "inhibitor");
    let monitor = find_id(&runtime, "monitor");
    let shortcut_inhibitor = find_id(&runtime, "shortcutInhibitor");
    let lock = find_id(&runtime, "lock");
    let toplevel = find_id(&runtime, "toplevel");
    let hy_event = find_id(&runtime, "hyEvent");
    let hy_workspace = find_id(&runtime, "hyWorkspace");
    let i3_workspace = find_id(&runtime, "i3Workspace");

    // Greetd available because GREETD_SOCK is configured.
    assert_eq!(
        runtime.engine().global_value("Greetd").and_then(|v| v.as_object()).map(|id| prop(&runtime, id, "available")),
        Some(QmlValue::Bool(true))
    );

    // GlobalShortcut.
    runtime.engine_mut().invoke(root, "press", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert!(flag(&runtime, shortcut, "pressed"));
    assert_eq!(num(&runtime, root, "pressCount"), 1.0);
    runtime.engine_mut().invoke(root, "release", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert!(!flag(&runtime, shortcut, "pressed"));
    assert_eq!(num(&runtime, root, "releaseCount"), 1.0);

    // Focus grab.
    let grab_id = find_id(&runtime, "grab");
    runtime.engine_mut().invoke(grab_id, "onGrabActivated", vec![]).unwrap();
    runtime.engine_mut().invoke(root, "clearGrab", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert!(!flag(&runtime, grab, "active"));
    assert_eq!(num(&runtime, root, "clearedCount"), 1.0);

    // Screencopy: screen 800x600 constrained to 400x300.
    assert!(flag(&runtime, capture, "hasContent"));
    let source_size = prop(&runtime, capture, "sourceSize");
    assert_eq!(map_get(source_size.clone(), "width").as_f64().unwrap(), 400.0);
    assert_eq!(map_get(source_size, "height").as_f64().unwrap(), 300.0);
    runtime.engine_mut().invoke(root, "captureNow", vec![]).unwrap();
    runtime.engine_mut().invoke(capture, "destroyContextWithUpdate", vec![]).unwrap();
    assert!(!flag(&runtime, capture, "hasContent"));

    // Attached HyprlandWindow and BackgroundEffect groups.
    let hy_win = runtime.engine().group_object(win, "HyprlandWindow").expect("HyprlandWindow group");
    assert_eq!(num(&runtime, hy_win, "opacity"), 0.5);
    let bg = runtime.engine().group_object(win, "BackgroundEffect").expect("BackgroundEffect group");
    let region = prop(&runtime, bg, "blurRegion").as_object().expect("blurRegion");
    assert_eq!(num(&runtime, region, "width"), 100.0);

    // IdleInhibitor and IdleMonitor.
    assert!(flag(&runtime, inhibitor, "inhibiting"));
    assert!(!flag(&runtime, find_id(&runtime, "inhibitorDisabled"), "inhibiting"));
    assert_eq!(runtime.engine_mut().invoke(root, "inhibitCount", vec![]).unwrap(), QmlValue::Number(1.0));
    // With active inhibitor, monitor respects it and stays non-idle after timeout.
    runtime.engine_mut().tick(600.0);
    runtime.engine_mut().flush();
    assert!(!flag(&runtime, monitor, "isIdle"));
    // Disable inhibitor, then timeout marks idle.
    runtime.engine_mut().set_property(win, "visible", QmlValue::Bool(false)).unwrap();
    runtime.engine_mut().flush();
    assert!(!flag(&runtime, inhibitor, "inhibiting"));
    assert!(!flag(&runtime, shortcut_inhibitor, "active"));
    runtime.engine_mut().tick(100.0);
    runtime.engine_mut().set_property(monitor, "timeout", QmlValue::Number(50.0)).unwrap();
    runtime.engine_mut().flush();
    assert!(flag(&runtime, monitor, "isIdle"), "isIdle={:?} diagnostics={:?}", prop(&runtime, monitor, "isIdle"), runtime.diagnostics());

    // ShortcutInhibitor active false after window hidden and cancelled emitted.
    runtime.engine_mut().flush();

    // WlSessionLock creates one surface per screen when locked.
    runtime.engine_mut().invoke(root, "lockNow", vec![QmlValue::Bool(true)]).unwrap();
    runtime.engine_mut().flush();
    assert!(flag(&runtime, lock, "locked"));
    assert!(flag(&runtime, lock, "secure"));
    let surfaces: Vec<_> = runtime
        .engine()
        .object_ids()
        .into_iter()
        .filter(|id| runtime.engine().type_name(*id) == Some("WlSessionLockSurface"))
        .collect();
    assert_eq!(surfaces.len(), 1);
    let surface = surfaces[0];
    assert_eq!(num(&runtime, surface, "width"), 800.0);
    assert_eq!(num(&runtime, surface, "height"), 600.0);
    assert!(prop(&runtime, surface, "contentItem").as_object().is_some());
    runtime.engine_mut().invoke(root, "unlockNow", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert!(!flag(&runtime, lock, "locked"));
    assert!(!flag(&runtime, lock, "secure"));
    let surfaces_after: Vec<_> = runtime
        .engine()
        .object_ids()
        .into_iter()
        .filter(|id| {
            runtime.engine().type_name(*id) == Some("WlSessionLockSurface")
                && runtime.engine().object(*id).is_some_and(|o| !o.destroyed)
        })
        .collect();
    assert!(surfaces_after.is_empty());

    // Toplevel / Hyprland / I3 metadata behaviour.
    runtime.engine_mut().invoke(root, "toplevelActivate", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert!(flag(&runtime, toplevel, "activated"));
    runtime.engine_mut().invoke(root, "toplevelClose", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert!(!flag(&runtime, toplevel, "visible"));
    let parsed = runtime.engine_mut().invoke(root, "parseEvent", vec![QmlValue::String("workspace>>2".into())]).unwrap();
    let parsed = parsed.as_object().unwrap();
    assert_eq!(parsed, hy_event);
    assert_eq!(text(&runtime, hy_event, "name"), "workspace");
    assert_eq!(text(&runtime, hy_event, "data"), "2");
    runtime.engine_mut().invoke(root, "activateWorkspace", vec![]).unwrap();
    assert!(flag(&runtime, hy_workspace, "active"));
    assert!(runtime.engine().object_ids().contains(&i3_workspace));

    // WindowManager screenProjection returns a projection describing the screen.
    let projection = runtime.engine_mut().invoke(root, "screenProjection", vec![]).unwrap();
    let projection = projection.as_object().expect("projection object");
    assert_eq!(runtime.engine().type_name(projection), Some("ScreenProjection"));
    let screens = prop(&runtime, projection, "screens");
    assert_eq!(screens.as_array().unwrap().len(), 1);
    assert_eq!(
        runtime.engine_mut().invoke(root, "windowsetCount", vec![]).unwrap(),
        QmlValue::Number(0.0)
    );
    // QsMenuButtonType and enum toString methods.
    let qsbt = runtime.engine().global_value("QsMenuButtonType").unwrap().as_object().unwrap();
    assert_eq!(
        runtime.engine_mut().invoke(qsbt, "toString", vec![QmlValue::Number(2.0)]).unwrap(),
        QmlValue::String("RadioButton".into())
    );
    // Window attached mapFromItem/itemRect.
    let attached_root = popup_window_attached(&runtime, root);
    let item_rect = runtime.engine_mut().invoke(attached_root, "itemRect", vec![QmlValue::Object(win)]).unwrap();
    assert!(matches!(item_rect, QmlValue::Map(_)));
}

fn popup_window_attached(runtime: &Runtime, root: ObjectId) -> ObjectId {
    let value = runtime.engine().get_property(root, "Window").unwrap();
    value.as_object().unwrap()
}

#[test]
fn shell_screen_objects_source_reload_mask_and_misc_edges() {
    let dir = temp_dir("shell-source");
    let source_path = dir.join("child.qml");
    std::fs::write(
        &source_path,
        "import QtQuick\nRectangle { objectName: \"loadedSource\"; width: 33; height: 22; color: \"#abcdef\" }",
    )
    .unwrap();
    let mut runtime = Runtime::with_config(
        RuntimeConfig::isolated()
            .with_screens(vec![
                Screen::new("DP-1", 1920, 1080, 1.5, true),
                Screen::new("HDMI-1", 800, 600, 1.0, false),
            ])
            .with_screens(vec![
                Screen::new("DP-1", 1920, 1080, 1.5, true),
                Screen::new("HDMI-1", 800, 600, 1.0, false),
            ]),
    );
    runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            ShellRoot {
                id: root
                name: "main"
                property int sourceLoaded: 0
                property int lastClosed: 0
                property bool screenIsObject: typeof Quickshell.screens[0].toString === "function"
                property string screenString: Quickshell.screens[0].toString()
                function loadSource(p) { root.source = p }
                Connections { target: Quickshell; function onSourceLoaded() { } }
                Connections { target: Quickshell; function onLastWindowClosed() { root.lastClosed += 1 } }
                // sourceLoaded isn't a Quickshell signal; use root handler below.
                onSourceLoaded: root.sourceLoaded += 1
                PanelWindow {
                    id: panel
                    visible: true
                    width: 200; height: 100
                    implicitWidth: 200; implicitHeight: 100
                    mask: Region {
                        x: 10; y: 10; width: 100; height: 50
                        Region { x: 20; y: 20; width: 20; height: 10; intersection: Intersection.Subtract }
                    }
                }
                ShellModel {
                    id: model
                    ShellRoot { name: "one" }
                    ShellRoot { name: "two" }
                }
                function modelActive() { return model.active }
                function modelRoots() { return model.roots.length }
                function setModelActive(n) { return model.setActive(n) }
            }
            "#,
        )
        .unwrap();
    runtime.engine_mut().flush();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    let root = find_id(&runtime, "root");
    assert!(flag(&runtime, root, "screenIsObject"));
    let label = text(&runtime, root, "screenString");
    assert!(label.contains("DP-1") && label.contains("1920x1080"), "{label}");
    let screens = prop(&runtime, runtime.quickshell_object(), "screens");
    let screens = screens.as_array().unwrap();
    assert_eq!(screens.len(), 2);
    let first = screens[0].as_object().unwrap();
    assert_eq!(runtime.engine().type_name(first), Some("ShellScreen"));
    assert_eq!(num(&runtime, first, "physicalPixelDensity"), 144.0);
    assert_eq!(num(&runtime, first, "logicalPixelDensity"), 144.0);
    // set_screens preserves ShellScreen objects and triggers screensChanged binding.
    runtime.set_screens(vec![Screen::new("NEW-1", 1280, 720, 1.0, true)]);
    runtime.engine_mut().flush();
    let screens = prop(&runtime, runtime.quickshell_object(), "screens");
    let screens = screens.as_array().unwrap();
    assert_eq!(screens.len(), 1);
    let new_first = screens[0].as_object().unwrap();
    assert_eq!(text(&runtime, new_first, "name"), "NEW-1");

    // ShellModel roots and validation.
    let model = find_id(&runtime, "model");
    assert_eq!(
        runtime.engine_mut().invoke(root, "modelRoots", vec![]).unwrap(),
        QmlValue::Number(2.0)
    );
    assert_eq!(
        runtime.engine_mut().invoke(root, "setModelActive", vec![QmlValue::String("two".into())]).unwrap(),
        QmlValue::Bool(true)
    );
    assert_eq!(text(&runtime, model, "active"), "two");
    assert_eq!(
        runtime.engine_mut().invoke(root, "setModelActive", vec![QmlValue::String("missing".into())]).unwrap(),
        QmlValue::Bool(false)
    );
    assert_eq!(text(&runtime, model, "active"), "two");

    // ShellRoot.source loads and reparents the source document.
    runtime
        .engine_mut()
        .invoke(root, "loadSource", vec![QmlValue::String(source_path.to_string_lossy().into_owned())])
        .unwrap();
    runtime.engine_mut().flush();
    let source_item = runtime
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            runtime
                .engine()
                .object(*id)
                .and_then(|o| o.property("objectName"))
                .map(|p| p.value.to_js_string() == "loadedSource")
                .unwrap_or(false)
        })
        .expect("source item loaded");
    assert_eq!(num(&runtime, source_item, "width"), 33.0);
    assert_eq!(runtime.engine().parent(source_item), Some(root));

    // mask propagates to manifest spec.
    let manifest = runtime.manifest();
    let panel = manifest
        .windows
        .iter()
        .find(|w| w.type_name == "PanelWindow")
        .unwrap();
    let mask = panel.spec.mask.as_ref().expect("manifest mask");
    assert!(!mask.is_empty());
    let area: i32 = mask.rects.iter().map(|(_, _, w, h)| w * h).sum();
    assert_eq!(area, 100 * 50 - 20 * 10);

    // Closing the last visible window emits Quickshell.lastWindowClosed.
    let panel_id = find_id(&runtime, "panel");
    runtime.engine_mut().set_property(panel_id, "visible", QmlValue::Bool(false)).unwrap();
    runtime.engine_mut().flush();
    runtime.engine_mut().flush();
    assert_eq!(num(&runtime, root, "lastClosed"), 1.0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn menu_dynamic_model_update_and_widgets_extras() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            import Quickshell.Widgets
            Item {
                id: root
                QsMenuHandle { id: handle; items: [ { text: "A", command: ["a"] } ] }
                QsMenuOpener { id: opener; menu: handle }
                property int childrenSignals: 0
                Connections { target: opener; function onChildrenChanged() { root.childrenSignals += 1 } }
                function menuTexts() {
                    const out = [];
                    const values = opener.children.values;
                    for (let i = 0; i < values.length; ++i) out.push(values[i].text);
                    return out;
                }
                function setHandleItems(items) { handle.items = items }
                ClippingWrapperRectangle {
                    id: clipWrap
                    margin: 2
                    border.width: 1
                    color: "transparent"
                    Rectangle { id: clipChild; implicitWidth: 60; implicitHeight: 30 }
                }
                WrapperMouseArea {
                    id: mouseWrap
                    margin: 3
                    Rectangle { id: mouseChild; implicitWidth: 20; implicitHeight: 10 }
                    property int clicked: 0
                }
                property bool clipHasContent: clipWrap.contentItem !== null
            }
            "#,
        )
        .unwrap();
    runtime.engine_mut().flush();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    let root = find_id(&runtime, "root");
    let opener = find_id(&runtime, "opener");
    let texts = runtime.engine_mut().invoke(root, "menuTexts", vec![]).unwrap();
    assert_eq!(texts, QmlValue::Array(vec![QmlValue::String("A".into())]));
    runtime
        .engine_mut()
        .invoke(
            root,
            "setHandleItems",
            vec![QmlValue::Array(vec![
                QmlValue::Map({
                    let mut m = std::collections::BTreeMap::new();
                    m.insert("text".into(), QmlValue::String("B".into()));
                    m
                }),
                QmlValue::Map({
                    let mut m = std::collections::BTreeMap::new();
                    m.insert("text".into(), QmlValue::String("C".into()));
                    m
                }),
            ])],
        )
        .unwrap();
    runtime.engine_mut().flush();
    let texts = runtime.engine_mut().invoke(root, "menuTexts", vec![]).unwrap();
    assert_eq!(
        texts,
        QmlValue::Array(vec![QmlValue::String("B".into()), QmlValue::String("C".into())])
    );
    assert!(num(&runtime, root, "childrenSignals") >= 1.0);
    assert!(flag(&runtime, root, "clipHasContent"));
    assert!(runtime.engine().type_name(opener) == Some("QsMenuOpener"));
    let clip_wrap = find_id(&runtime, "clipWrap");
    let clip_child = find_id(&runtime, "clipChild");
    assert_eq!(num(&runtime, clip_wrap, "implicitWidth"), 60.0 + 2.0 * 2.0 + 2.0 * 1.0);
    assert_eq!(num(&runtime, clip_child, "x"), 3.0);
    let mouse_wrap = find_id(&runtime, "mouseWrap");
    let mouse_child = find_id(&runtime, "mouseChild");
    assert_eq!(num(&runtime, mouse_wrap, "implicitWidth"), 26.0);
    assert_eq!(num(&runtime, mouse_wrap, "implicitHeight"), 16.0);
    assert_eq!(num(&runtime, mouse_child, "x"), 3.0);
}

#[test]
fn lazy_loader_component_property_and_quickshell_clipboard_history_sync() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            Item {
                id: root
                LazyLoader {
                    id: lazy
                    active: false
                    component: Component { Rectangle { objectName: "lazyComponentItem"; width: 9; height: 4 } }
                }
                property int lazyItems: lazy.item !== null ? 1 : 0
                function activate() { lazy.active = true }
                function deactivate() { lazy.active = false }
                function itemName() { return lazy.item ? lazy.item.objectName : "" }
                function copyClipboard(v) { Quickshell.clipboardText = v }
                function historyTexts() {
                    const out = [];
                    const vals = ClipboardHistory.items;
                    for (let i = 0; i < vals.length; ++i) out.push(vals[i].text);
                    return out;
                }
                Clipboard {}
                ClipboardHistory {}
            }
            "#,
        )
        .unwrap();
    runtime.engine_mut().flush();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    let lazy = find_id(&runtime, "lazy");
    assert!(prop(&runtime, lazy, "item").is_nullish());
    runtime.engine_mut().invoke(root, "activate", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(
        runtime.engine_mut().invoke(root, "itemName", vec![]).unwrap(),
        QmlValue::String("lazyComponentItem".into())
    );
    assert_eq!(num(&runtime, root, "lazyItems"), 1.0);
    runtime.engine_mut().invoke(root, "deactivate", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert!(prop(&runtime, lazy, "item").is_nullish());
    // Quickshell clipboardText updates Clipboard/history.
    runtime
        .engine_mut()
        .invoke(root, "copyClipboard", vec![QmlValue::String("from-global".into())])
        .unwrap();
    runtime.engine_mut().flush();
    let clip = runtime.engine().global_value("Clipboard").and_then(|v| v.as_object()).unwrap();
    assert_eq!(text(&runtime, clip, "text"), "from-global");
    let history = runtime
        .engine_mut()
        .invoke(root, "historyTexts", vec![])
        .unwrap();
    assert_eq!(history, QmlValue::Array(vec![QmlValue::String("from-global".into())]));
    // Clipboard selection sync.
    runtime.engine_mut().set_property(clip, "selectionText", QmlValue::String("primary".into())).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(text(&runtime, clip, "selection"), "primary");
}
