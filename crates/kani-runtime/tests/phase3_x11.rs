use kani_runtime::{Runtime, RuntimeConfig, X11HeadlessAction};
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

#[test]
fn x11_qml_types_expose_qmltypes_metadata_and_load_headless() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            import Quickshell.X11

            Item {
                id: root
                property int zoneChanges: 0
                property int stackCalls: 0

                XPanelWindow {
                    id: panel
                    anchors {
                        top: true
                        left: true
                        right: true
                    }
                    margins {
                        top: 2
                        left: 4
                        right: 6
                    }
                    exclusiveZone: 32
                    exclusionMode: 0
                    aboveWindows: true
                    focusable: false
                    visible: true
                    implicitHeight: 30
                    onExclusiveZoneChanged: root.zoneChanges += 1

                    function init() {
                        xInit();
                        updatePanelStack();
                        updateDimensionsSlot();
                        onScreenVirtualGeometryChanged();
                    }
                }

                function bumpExclusiveZone() { panel.exclusiveZone = 48; }
                function churnPanelStack() {
                    panel.updatePanelStack();
                    root.stackCalls += 1;
                }
            }
            "#,
        )
        .unwrap();
    assert!(
        runtime.diagnostics().is_empty(),
        "{:?}",
        runtime.diagnostics()
    );
    let panel = find_id(&runtime, "panel");
    runtime.engine_mut().flush();

    // QML metadata matches the upstream qmltypes surface.
    let meta = runtime
        .engine()
        .types()
        .get("XPanelWindow")
        .cloned()
        .unwrap();
    for prop in [
        "aboveWindows",
        "anchors",
        "exclusionMode",
        "exclusiveZone",
        "focusable",
        "margins",
    ] {
        assert!(
            meta.property(prop).is_some(),
            "missing XPanelWindow property {prop}"
        );
    }
    for signal in [
        "aboveWindowsChanged",
        "anchorsChanged",
        "exclusionModeChanged",
        "exclusiveZoneChanged",
        "focusableChanged",
        "marginsChanged",
    ] {
        assert!(
            meta.signals.iter().any(|s| s.name == signal),
            "missing signal {signal}"
        );
    }
    for method in [
        "xInit",
        "updatePanelStack",
        "updateDimensionsSlot",
        "onScreenVirtualGeometryChanged",
    ] {
        assert!(
            meta.methods.iter().any(|m| m.name == method),
            "missing method {method}"
        );
    }

    // Default property bindings are readable.
    assert_eq!(
        runtime
            .engine()
            .get_property(panel, "exclusiveZone")
            .unwrap(),
        QmlValue::Number(32.0)
    );
    assert_eq!(
        runtime
            .engine()
            .get_property(panel, "aboveWindows")
            .unwrap(),
        QmlValue::Bool(true)
    );
    assert_eq!(
        runtime.engine().get_property(panel, "focusable").unwrap(),
        QmlValue::Bool(false)
    );
    assert_eq!(
        runtime
            .engine()
            .get_property(panel, "implicitHeight")
            .unwrap(),
        QmlValue::Number(30.0)
    );

    // Creating an XPanelWindow never opens a real display.
    {
        let state = runtime.x11_backend();
        assert!(!state.connected);
        assert_eq!(state.panels.len(), 1);
        let panel_state = state.panel_for_object(panel).expect("panel tracked");
        assert!(panel_state.initialized);
        assert_eq!(panel_state.width, 1920 - 4 - 6);
        assert_eq!(panel_state.height, 30);
        assert_eq!(panel_state.x, 4);
        assert_eq!(panel_state.y, 2);
        assert_eq!(panel_state.exclusive_zone, 32);
        assert!(state.windows.contains_key(&panel_state.window_id));
        assert!(state.windows[&panel_state.window_id].mapped);
        assert_eq!(state.windows[&panel_state.window_id].window_type, "dock");
    }
    let actions = runtime.x11_take_actions();
    assert!(actions.iter().any(|action| matches!(
        action,
        X11HeadlessAction::CreateWindow { title, window_type, .. }
            if title.is_empty() && window_type == "dock"
    )));
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, X11HeadlessAction::MapWindow { .. }))
    );

    // Methods and property changes reach the headless backend.
    runtime.engine_mut().invoke(panel, "init", vec![]).unwrap();
    runtime
        .engine_mut()
        .invoke(root, "bumpExclusiveZone", vec![])
        .unwrap();
    runtime
        .engine_mut()
        .invoke(root, "churnPanelStack", vec![])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(
        runtime
            .engine()
            .get_property(panel, "exclusiveZone")
            .unwrap(),
        QmlValue::Number(48.0)
    );
    assert_eq!(
        runtime.engine().get_property(root, "stackCalls").unwrap(),
        QmlValue::Number(1.0)
    );
    let actions = runtime.x11_take_actions();
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, X11HeadlessAction::UpdatePanelStack { .. }))
    );
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, X11HeadlessAction::UpdateDimensionsSlot { .. }))
    );
    assert!(actions.iter().any(|action| matches!(
        action,
        X11HeadlessAction::OnScreenVirtualGeometryChanged { .. }
    )));
    {
        let state = runtime.x11_backend();
        assert_eq!(state.panel_for_object(panel).unwrap().exclusive_zone, 48);
    }

    // Changing the runtime screens reflows anchored panel dimensions.
    runtime.set_screens(vec![kani_runtime::Screen::new(
        "HDMI-A-1", 2560, 1440, 1.0, true,
    )]);
    runtime.engine_mut().flush();
    {
        let state = runtime.x11_backend();
        let panel_state = state.panel_for_object(panel).unwrap();
        assert_eq!(panel_state.width, 2560 - 4 - 6);
    }
}

#[test]
fn x11_connection_and_window_qml_backend_is_injectable() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated().with_screens(vec![
        kani_runtime::Screen::new("DP-1", 1920, 1080, 1.0, true),
    ]));
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            import Quickshell.X11

            Item {
                id: root
                property int activeChanges: 0
                property int workspaceChanges: 0

                X11Connection {
                    id: conn
                    display: ":77"
                }

                X11Window {
                    id: win
                    onMappedChanged: root.mappedCount += 1
                }

                property int mappedCount: 0

                function open() {
                    conn.connect(":77");
                    const id = conn.createWindow(800, 600);
                    conn.setTitle(id, "Terminal");
                    conn.mapWindow(id);
                    conn.activateWindow(id);
                    conn.configureWindow(id, 10, 20, 1024, 640);
                    conn.setCurrentWorkspace(2);
                    conn.setWorkspaceCount(4);
                    const atom = conn.internAtom("_NET_WM_NAME");
                    const name = conn.getAtomName(atom);
                    conn.refresh();
                    return [id, atom, name];
                }
            }
            "#,
        )
        .unwrap();
    assert!(
        runtime.diagnostics().is_empty(),
        "{:?}",
        runtime.diagnostics()
    );
    runtime.engine_mut().flush();
    let conn = find_id(&runtime, "conn");
    assert_eq!(
        runtime.engine().get_property(conn, "connected").unwrap(),
        QmlValue::Bool(false)
    );
    // Merely instantiating X11Connection does not connect.
    assert!(!runtime.x11_backend().connected);
    assert!(runtime.x11_actions().is_empty());

    let result = runtime.engine_mut().invoke(root, "open", vec![]).unwrap();
    let QmlValue::Array(values) = result else {
        panic!("expected array, got {result:?}");
    };
    let id = values[0].as_f64().unwrap() as u32;
    let atom = values[1].as_f64().unwrap() as u32;
    assert_eq!(atom, 100);
    assert_eq!(values[2], QmlValue::String("_NET_WM_NAME".into()));
    runtime.engine_mut().flush();

    {
        let state = runtime.x11_backend();
        assert!(state.connected);
        assert_eq!(state.display, ":77");
        let window = state.window(id).expect("window created");
        assert_eq!(window.title, "Terminal");
        assert!(window.mapped);
        assert_eq!(window.geometry_tuple(), (10, 20, 1024, 640));
        assert_eq!(state.active_window, Some(id));
        assert_eq!(state.current_workspace, 2);
        assert_eq!(state.workspace_count, 4);
        assert_eq!(state.atoms.get("_NET_WM_NAME"), Some(&100));
        assert_eq!(state.get_atom_name(100), Some("_NET_WM_NAME"));
    }
    assert_eq!(
        runtime.engine().get_property(conn, "connected").unwrap(),
        QmlValue::Bool(true)
    );
    assert_eq!(
        runtime.engine().get_property(conn, "display").unwrap(),
        QmlValue::String(":77".into())
    );
    assert_eq!(
        runtime.engine().get_property(conn, "activeWindow").unwrap(),
        QmlValue::Number(id as f64)
    );
    assert_eq!(
        runtime
            .engine()
            .get_property(conn, "currentWorkspace")
            .unwrap(),
        QmlValue::Number(2.0)
    );
    let QmlValue::Array(windows) = runtime.engine().get_property(conn, "windows").unwrap() else {
        panic!("windows should be an array");
    };
    assert_eq!(windows.len(), 1);
    let actions = runtime.x11_take_actions();
    assert!(actions.iter().any(|action| matches!(
        action,
        X11HeadlessAction::Connect { display } if display == ":77"
    )));
    assert!(actions.iter().any(
        |action| matches!(action, X11HeadlessAction::CreateWindow { window, .. } if *window == id)
    ));
    assert!(
        actions.iter().any(
            |action| matches!(action, X11HeadlessAction::MapWindow { window } if *window == id)
        )
    );
    assert!(actions.iter().any(|action| matches!(action, X11HeadlessAction::ChangeProperty { property, value, .. } if property == "_NET_WM_NAME" && value == "Terminal")));

    // X11Window binds to an injected backend window and mutates it.
    let injected = {
        let mut state = runtime.x11_backend_mut();
        let mut window = kani_runtime::X11HeadlessWindow::new(0, 500, 400);
        window.title = "Injected".into();
        window.class_name = "InjectedApp".into();
        state.inject_window(window)
    };
    let win = find_id(&runtime, "win");
    runtime
        .engine_mut()
        .set_property(win, "id", QmlValue::Number(injected as f64))
        .unwrap();
    runtime.engine_mut().invoke(win, "refresh", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(
        runtime.engine().get_property(win, "title").unwrap(),
        QmlValue::String("Injected".into())
    );
    assert_eq!(
        runtime.engine().get_property(win, "className").unwrap(),
        QmlValue::String("InjectedApp".into())
    );
    assert_eq!(
        runtime.engine().get_property(win, "width").unwrap(),
        QmlValue::Number(500.0)
    );
    runtime.engine_mut().invoke(win, "map", vec![]).unwrap();
    runtime
        .engine_mut()
        .invoke(
            win,
            "configure",
            vec![
                QmlValue::Number(1.0),
                QmlValue::Number(2.0),
                QmlValue::Number(300.0),
                QmlValue::Number(200.0),
            ],
        )
        .unwrap();
    runtime
        .engine_mut()
        .invoke(win, "setWorkspace", vec![QmlValue::Number(3.0)])
        .unwrap();
    runtime.engine_mut().flush();
    {
        let state = runtime.x11_backend();
        let window = state.window(injected).unwrap();
        assert!(window.mapped);
        assert_eq!(window.geometry_tuple(), (1, 2, 300, 200));
        assert_eq!(window.workspace, Some(3));
    }
    runtime.engine_mut().invoke(win, "close", vec![]).unwrap();
    runtime
        .engine_mut()
        .invoke(win, "destroyWindow", vec![])
        .unwrap();
    runtime.engine_mut().flush();
    assert!(runtime.x11_backend().window(injected).is_none());
    let actions = runtime.x11_take_actions();
    assert!(actions.iter().any(|action| matches!(
        action,
        X11HeadlessAction::SendEvent { destination, message_type }
            if *destination == injected && message_type == "WM_DELETE_WINDOW"
    )));

    // Reconnect increments reconnect_count and resets windows.
    runtime
        .engine_mut()
        .invoke(conn, "reconnect", vec![])
        .unwrap();
    runtime.engine_mut().flush();
    assert!(runtime.x11_backend().windows.is_empty());
    assert_eq!(runtime.x11_backend().reconnect_count, 1);
    assert_eq!(
        runtime
            .engine()
            .get_property(conn, "reconnectCount")
            .unwrap(),
        QmlValue::Number(1.0)
    );
}

trait GeometryTuple {
    fn geometry_tuple(&self) -> (i32, i32, u32, u32);
}

impl GeometryTuple for kani_runtime::X11HeadlessWindow {
    fn geometry_tuple(&self) -> (i32, i32, u32, u32) {
        (self.x, self.y, self.width, self.height)
    }
}
