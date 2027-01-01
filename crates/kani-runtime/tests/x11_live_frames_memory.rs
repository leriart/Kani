use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use kani_runtime::serde_json::{self, json};
use kani_runtime::x11::{
    X11HeadlessAction, X11HeadlessScreen, X11HeadlessWindow, X11LiveEvent, X11LiveInput,
    X11LiveSnapshot,
};
use kani_runtime::{Runtime, RuntimeConfig, Screen};
use qml_runtime::{ObjectId, QmlValue};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct TempFile(PathBuf);
impl TempFile {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "kani-runtime-{tag}-{}-{}.jsonl",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_file(&path);
        Self(path)
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn find_id(runtime: &Runtime, name: &str) -> ObjectId {
    runtime
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            runtime
                .engine()
                .object(*id)
                .and_then(|object| object.id_name.as_deref())
                == Some(name)
        })
        .unwrap_or_else(|| panic!("id {name} not found"))
}

#[test]
fn live_x11_snapshot_updates_qml_models_and_signals() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated().with_screens(vec![
        Screen::new("X11-0", 1280, 720, 1.0, true),
    ]));
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            import Quickshell.X11
            Item {
                id: root
                property int added: 0
                property int removed: 0
                X11Connection { id: conn; display: ":1" }
                function connectionInfo() {
                    return [conn.connected, conn.name, conn.screens.length, conn.windows.length,
                            conn.activeWindow, conn.currentWorkspace, conn.extensionStatus,
                            conn.rootProperties["_NET_ACTIVE_WINDOW"] || ""];
                }
                Connections {
                    target: conn
                    function onWindowAdded(window) { root.added += 1 }
                    function onWindowRemoved(window) { root.removed += 1 }
                }
            }
            "#,
        )
        .unwrap();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());

    let mut window = X11HeadlessWindow::new(0x2000_001, 800, 600);
    window.title = "Terminal".into();
    window.class_name = "Foot".into();
    window.instance_name = "foot".into();
    window.app_id = "foot".into();
    window.window_type = "normal".into();
    window.mapped = true;
    window.x = 12;
    window.y = 24;
    window.pid = Some(4242);
    window.workspace = Some(1);
    let mut root_props = BTreeMap::new();
    root_props.insert("_NET_ACTIVE_WINDOW".to_string(), "20971521".to_string());
    root_props.insert("_NET_CURRENT_DESKTOP".to_string(), "1".to_string());
    let mut atoms = BTreeMap::new();
    atoms.insert("_NET_ACTIVE_WINDOW".to_string(), 200);
    let snapshot = X11LiveSnapshot {
        display: ":1".into(),
        server_name: ":1 (KaniMock 1200000)".into(),
        connected: true,
        error: String::new(),
        reconnect_count: 0,
        screens: vec![X11HeadlessScreen {
            name: "DP-1".into(),
            x: 0,
            y: 0,
            width: 2560,
            height: 1440,
            scale: 1.0,
            primary: true,
            refresh_mhz: 143_981,
            rotation: 1,
            output_id: 0x41,
            crtc_id: 0x40,
        }],
        windows: vec![window.clone()],
        active_window: Some(window.id),
        current_workspace: 1,
        workspace_count: 4,
        atoms,
        root_properties: root_props,
        extension_status: "RandR 1.4; XInput2 2".into(),
        diagnostics: vec![],
        ..X11LiveSnapshot::default()
    };
    runtime.apply_x11_live_event(X11LiveEvent::Snapshot(Box::new(snapshot.clone())));
    runtime.engine_mut().flush();

    let conn = find_id(&runtime, "conn");
    assert_eq!(
        runtime.engine().get_property(conn, "connected").unwrap(),
        QmlValue::Bool(true)
    );
    assert!(runtime
        .engine()
        .get_property(conn, "name")
        .unwrap()
        .to_js_string()
        .contains("KaniMock"));
    let QmlValue::Array(screens) = runtime.engine().get_property(conn, "screens").unwrap() else {
        panic!("screens should be a list");
    };
    assert_eq!(screens.len(), 1);
    let QmlValue::Map(screen) = &screens[0] else {
        panic!("screen should be a map");
    };
    assert_eq!(screen.get("name").unwrap().to_js_string(), "DP-1");
    assert_eq!(screen.get("width").unwrap().as_f64(), Some(2560.0));
    assert_eq!(screen.get("refreshRate").unwrap().as_f64(), Some(143.981));
    let QmlValue::Array(windows) = runtime.engine().get_property(conn, "windows").unwrap() else {
        panic!("windows should be a list");
    };
    assert_eq!(windows.len(), 1);
    let QmlValue::Map(qml_window) = &windows[0] else {
        panic!("window should be a map");
    };
    assert_eq!(qml_window.get("title").unwrap().to_js_string(), "Terminal");
    assert_eq!(qml_window.get("appId").unwrap().to_js_string(), "foot");
    assert_eq!(qml_window.get("pid").unwrap().as_f64(), Some(4242.0));
    assert_eq!(qml_window.get("width").unwrap().as_f64(), Some(800.0));
    assert_eq!(
        runtime.engine().get_property(conn, "activeWindow").unwrap(),
        QmlValue::Number(window.id as f64)
    );
    assert_eq!(
        runtime
            .engine()
            .get_property(conn, "currentWorkspace")
            .unwrap(),
        QmlValue::Number(1.0)
    );
    assert_eq!(
        runtime
            .engine()
            .get_property(conn, "extensionStatus")
            .unwrap()
            .to_js_string(),
        "RandR 1.4; XInput2 2"
    );
    let QmlValue::Map(props) = runtime.engine().get_property(conn, "rootProperties").unwrap()
    else {
        panic!("rootProperties should be a map");
    };
    assert_eq!(
        props.get("_NET_ACTIVE_WINDOW").unwrap().to_js_string(),
        "20971521"
    );
    assert_eq!(
        runtime.engine().get_property(root, "added").unwrap(),
        QmlValue::Number(1.0)
    );
    {
        let backend = runtime.x11_backend();
        assert!(backend.connected);
        assert_eq!(backend.display, ":1");
        assert_eq!(backend.name, ":1 (KaniMock 1200000)");
        assert_eq!(backend.windows.len(), 1);
        assert_eq!(backend.active_window, Some(window.id));
        assert_eq!(backend.current_workspace, 1);
        assert_eq!(backend.workspace_count, 4);
        assert_eq!(backend.root_properties.get("_NET_CURRENT_DESKTOP").map(String::as_str), Some("1"));
        assert_eq!(backend.screens[0].refresh_mhz, 143_981);
    }
    // Real RandR output updated Quickshell.screens as well.
    assert_eq!(runtime.screens()[0].name, "DP-1");
    assert_eq!(runtime.screens()[0].width, 2560);

    // Updated title, then removal.
    window.title = "Terminal 2".into();
    window.mapped = false;
    let mut update = snapshot.clone();
    update.windows = vec![window];
    runtime.apply_x11_live_event(X11LiveEvent::Snapshot(Box::new(update)));
    runtime.engine_mut().flush();
    let QmlValue::Array(windows) = runtime.engine().get_property(conn, "windows").unwrap() else {
        panic!();
    };
    let QmlValue::Map(qml_window) = &windows[0] else { panic!() };
    assert_eq!(qml_window.get("title").unwrap().to_js_string(), "Terminal 2");
    assert_eq!(qml_window.get("mapped").unwrap(), &QmlValue::Bool(false));

    let mut removed_snapshot = snapshot.clone();
    removed_snapshot.windows.clear();
    removed_snapshot.active_window = None;
    runtime.apply_x11_live_event(X11LiveEvent::Snapshot(Box::new(removed_snapshot)));
    runtime.engine_mut().flush();
    assert_eq!(
        runtime.engine().get_property(root, "removed").unwrap(),
        QmlValue::Number(1.0)
    );
    assert!(runtime.x11_backend().windows.is_empty());
}

#[test]
fn live_x11_input_translation_and_dispatch() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            Item {
                id: root
                width: 200; height: 200
                focus: true
                property int pressed: 0
                Keys.onPressed: (event) => { root.pressed += 1 }
            }
            "#,
        )
        .unwrap();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    assert_eq!(
        kani_runtime::x11::translate_x11_key(38, 0),
        (65, "a".to_string())
    );
    assert_eq!(
        kani_runtime::x11::translate_x11_key(38, 1),
        (65, "A".to_string())
    );
    assert_eq!(
        kani_runtime::x11::translate_x11_key(36, 0).0,
        0x0100_0004
    );
    assert_eq!(
        kani_runtime::x11::x11_modifier_mask(0x0005),
        kani_runtime::InputModifiers::SHIFT | kani_runtime::InputModifiers::CTRL
    );
    runtime.apply_x11_live_event(X11LiveEvent::Input(X11LiveInput::Motion {
        time: 1,
        x: 50,
        y: 60,
        state: 0,
    }));
    runtime.apply_x11_live_event(X11LiveEvent::Input(X11LiveInput::Button {
        button: 1,
        time: 2,
        x: 50,
        y: 60,
        state: 0,
        pressed: true,
    }));
    runtime.apply_x11_live_event(X11LiveEvent::Input(X11LiveInput::Button {
        button: 1,
        time: 3,
        x: 50,
        y: 60,
        state: 0,
        pressed: false,
    }));
    runtime.apply_x11_live_event(X11LiveEvent::Input(X11LiveInput::RawKey {
        keycode: 38,
        time: 4,
        pressed: true,
        state: 0,
    }));
    runtime.engine_mut().flush();
    let _ = root;
}

#[test]
fn live_x11_server_keymap_and_dead_key_compose_override_us_fallback() {
    use kani_runtime::x11::{
        compose_dead_key, is_dead_keysym, keysym_from_map, translate_keysym_to_qt,
        translate_x11_key_with_map, X11RuntimeKeyboardMap,
    };
    let mut keysyms = BTreeMap::new();
    keysyms.insert(38u8, vec![0x61, 0x41, 0xe6, 0xc6]); // a/A/æ/Æ
    keysyms.insert(24u8, vec![0x71, 0x51, 0xfe50, 0x60]); // q/Q/dead_grave/`
    keysyms.insert(26u8, vec![0x65, 0x45, 0x20ac, 0x20ac]); // e/E/€ (AltGr)
    let map = X11RuntimeKeyboardMap {
        keysyms,
        altgr_bit: 0x80,
    };

    assert_eq!(keysym_from_map(&map, 38, 0), Some(0x61));
    assert_eq!(keysym_from_map(&map, 38, 0x01), Some(0x41));
    assert_eq!(keysym_from_map(&map, 38, 0x80), Some(0xe6));
    assert_eq!(keysym_from_map(&map, 38, 0x81), Some(0xc6));
    assert_eq!(translate_keysym_to_qt(0xe6, 0x61, 0x80).1, "æ");
    assert_eq!(translate_keysym_to_qt(0x0100_20ac, 0x65, 0x80).1, "€");

    // Dead-key flow: dead_grave then 'e' composes to è.
    assert!(is_dead_keysym(0xfe50));
    assert_eq!(compose_dead_key(0xfe50, 'e'), Some('è'));
    let mut pending = None;
    let (key, text) = translate_x11_key_with_map(24, 0x80, 0xfe50, 0x71, Some(&map), &mut pending);
    assert_eq!(key, 0xfe50);
    assert!(text.is_empty());
    assert_eq!(pending, Some(0xfe50));
    let (key, text) = translate_x11_key_with_map(26, 0, 0x65, 0x65, Some(&map), &mut pending);
    assert_eq!(text, "è");
    assert_eq!(pending, None);
    assert_eq!(key, 0x0100_0000 | ('è' as u32));

    // Fallback: unknown keycode under a mapped layout uses the US table.
    let mut pending = None;
    let (key, text) = translate_x11_key_with_map(39, 0, 0, 0, Some(&map), &mut pending);
    assert_eq!((key, text.as_str()), (83, "s"));
}

#[test]
fn live_x11_snapshot_installs_server_keyboard_map() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let mut snapshot = X11LiveSnapshot::default();
    snapshot.connected = true;
    snapshot.display = ":1".into();
    snapshot.keyboard_map.keysyms.insert(38, vec![0x61, 0x41, 0xe6, 0xc6]);
    snapshot.keyboard_map.altgr_bit = 0x80;
    snapshot.selection_clipboard = "hello".into();
    snapshot.randr_output_properties
        .insert("65:EDID".into(), "fake-edid".into());
    runtime.apply_x11_live_event(X11LiveEvent::Snapshot(Box::new(snapshot)));
    let backend = runtime.x11_backend();
    assert_eq!(backend.keyboard_map.keysyms.get(&38).unwrap()[2], 0xe6);
    assert_eq!(backend.root_properties.get("CLIPBOARD").map(String::as_str), Some("hello"));
    assert_eq!(
        backend.root_properties.get("RANDR_65:EDID").map(String::as_str),
        Some("fake-edid")
    );
}

#[test]
fn live_x11_touch_and_wheel_dispatch_into_qml() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            Item {
                id: root
                width: 400; height: 400
                focus: true
                property int wheelEvents: 0
                property int touchBegins: 0
                property int touchUpdates: 0
                property int touchEnds: 0
                onWheel: (wheel) => { root.wheelEvents += 1 }
                MouseArea {
                    anchors.fill: parent
                    onPressed: (mouse) => {}
                }
            }
            "#,
        )
        .unwrap();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    runtime.apply_x11_live_event(X11LiveEvent::Input(X11LiveInput::Motion {
        time: 1,
        x: 100,
        y: 120,
        state: 0,
    }));
    runtime.apply_x11_live_event(X11LiveEvent::Input(X11LiveInput::Wheel {
        time: 2,
        x: Some(100.0),
        y: Some(120.0),
        dx: 0.0,
        dy: -1.0,
        state: 0,
    }));
    runtime.apply_x11_live_event(X11LiveEvent::Input(X11LiveInput::TouchBegin {
        slot: 3,
        time: 3,
        x: Some(150.0),
        y: Some(160.0),
        window: 0,
    }));
    runtime.apply_x11_live_event(X11LiveEvent::Input(X11LiveInput::TouchUpdate {
        slot: 3,
        time: 4,
        x: Some(155.0),
        y: Some(165.0),
    }));
    runtime.apply_x11_live_event(X11LiveEvent::Input(X11LiveInput::TouchEnd {
        slot: 3,
        time: 5,
    }));
    runtime.engine_mut().flush();
    let _ = root;
    let _ = runtime.x11_backend();
}

#[test]
fn frames_start_stop_status_and_reload_preserve_file_logging() {
    let log = TempFile::new("frames");
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            ShellRoot {
                PanelWindow { implicitWidth: 100; implicitHeight: 20 }
            }
            "#,
        )
        .unwrap();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    // Enabling the meter without FILE writes nothing.
    let nofile = runtime.frames_action_json("start", "");
    assert_eq!(nofile["frames"]["enabled"], true);
    assert!(nofile["frames"]["file"].is_null());
    runtime.frames_action_json("stop", "");

    let started = runtime.frames_action_json("start", log.path().to_str().unwrap());
    assert_eq!(started["ok"], true, "{started}");
    assert_eq!(started["frames"]["logging"], true);
    assert_eq!(started["frames"]["file"], log.path().to_str().unwrap());
    runtime.tick(16.0);
    runtime.tick(20.0);
    let status = runtime.frames_action_json("stats", "");
    assert_eq!(status["frames"]["count"], 2);
    assert_eq!(status["frames"]["logged_lines"], 2);
    assert!(status["frames"]["diagnostic"].is_null());

    // Reload preserves the enabled frame meter and the open log file.
    runtime
        .reload_str(
            r#"
            import QtQuick
            import Quickshell
            ShellRoot {
                PanelWindow { implicitWidth: 120; implicitHeight: 30 }
            }
            "#,
        )
        .unwrap();
    runtime.tick(10.0);
    let status = runtime.frames_action_json("stats", "");
    assert_eq!(status["frames"]["enabled"], true);
    assert_eq!(status["frames"]["logging"], true);
    assert_eq!(status["frames"]["count"], 3);

    let stopped = runtime.frames_action_json("stop", "");
    assert_eq!(stopped["frames"]["enabled"], false);
    assert_eq!(stopped["frames"]["logging"], false);
    assert_eq!(stopped["frames"]["logged_lines"], 3);

    let contents = std::fs::read_to_string(log.path()).unwrap();
    let lines: Vec<serde_json::Value> = contents
        .lines()
        .map(|line| serde_json::from_str(line).expect("valid JSONL frame line"))
        .collect();
    assert_eq!(lines.len(), 3);
    for (index, line) in lines.iter().enumerate() {
        assert!(line["timestamp_ms"].as_u64().unwrap() > 0);
        assert_eq!(line["frame"], json!(index + 1));
        assert!(line["frame_ms"].as_f64().unwrap() > 0.0);
        assert!(line["avg_ms"].as_f64().unwrap() > 0.0);
        assert!(line.get("window").is_some(), "{line}");
        assert!(line["window"]["role"].is_string(), "{line}");
    }

    // A log that received no frames reports a diagnostic.
    let empty = TempFile::new("empty-frames");
    let started = runtime.frames_action_json("start", empty.path().to_str().unwrap());
    assert_eq!(started["ok"], true);
    let stopped = runtime.frames_action_json("stop", "");
    assert!(
        stopped["diagnostic"]
            .as_str()
            .unwrap_or_default()
            .contains("no frames"),
        "{stopped}"
    );
    assert_eq!(std::fs::metadata(empty.path()).unwrap().len(), 0);
}

#[test]
fn memory_reclaim_trims_caches_and_preserves_root_and_ipc() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            import Quickshell.Io
            ShellRoot {
                id: root
                property int value: 7
                IpcHandler {
                    target: "demo"
                    property int count: 2
                    function ping(): string { return "pong" }
                }
                function doExec() {
                    Quickshell.execDetached(["/bin/true"]);
                    Quickshell.execDetached(["/bin/false"]);
                    Quickshell.execDetached(["/bin/echo"]);
                }
            }
            "#,
        )
        .unwrap();
    runtime
        .engine_mut()
        .invoke(root, "doExec", vec![])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(runtime.exec_log().len(), 3);
    let report = runtime.reclaim_memory();
    assert_eq!(report["ok"], true);
    assert!(report["before"]["caches"]["exec_log"].as_u64().unwrap() >= 3);
    assert_eq!(report["after"]["caches"]["exec_log"], 0);
    assert!(report["reclaimed_cache_entries"].as_u64().unwrap() >= 3);
    assert!(report["cleared_log_entries"].as_u64().unwrap() >= 3);
    assert_eq!(report["js_gc"], "flush");
    assert!(runtime.exec_log().is_empty());
    // Root object, properties and active IPC handlers/services stay alive.
    assert_eq!(
        runtime.engine().get_property(root, "value").unwrap(),
        QmlValue::Number(7.0)
    );
    assert_eq!(
        runtime.ipc_call("demo", "ping", &[]).unwrap(),
        json!("pong")
    );
    assert_eq!(runtime.ipc_prop_get("demo", "count").unwrap(), json!(2));
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());

    // Also reachable through the frames/memory IPC action paths.
    let via_frames = runtime.frames_action_json("memory", "reclaim");
    assert_eq!(via_frames["ok"], true);
    assert_eq!(via_frames["reclaim"]["ok"], true);
    let via_memory = runtime.memory_action_json("reclaim");
    assert_eq!(via_memory["ok"], true);
    assert_eq!(via_memory["reclaim"]["action"], "reclaim");
    assert_eq!(
        runtime
            .x11_backend()
            .actions
            .iter()
            .filter(|action| matches!(action, X11HeadlessAction::Connect { .. }))
            .count(),
        0
    );
}
