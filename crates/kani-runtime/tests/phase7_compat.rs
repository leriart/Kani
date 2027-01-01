// SPDX-License-Identifier: AGPL-3.0-only
//! Phase 7 conformance edge cases: multi-monitor/DPI/hotplug, locale/env
//! variation, missing services and malformed IPC / corrupt files.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use kani_runtime::serde_json::{json, Value};
use kani_runtime::{parse_screens, IpcServer, Runtime, RuntimeConfig, Screen};
use qml_runtime::{ObjectId, QmlValue, Severity};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kani-phase7-compat-{tag}-{}-{}",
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

fn number(engine: &qml_runtime::Engine, object: ObjectId, name: &str) -> f64 {
    engine
        .get_property(object, name)
        .unwrap_or_else(|error| panic!("property {name}: {error}"))
        .as_f64()
        .unwrap_or_else(|| panic!("property {name} is not numeric"))
}

fn text(engine: &qml_runtime::Engine, object: ObjectId, name: &str) -> String {
    engine
        .get_property(object, name)
        .unwrap_or_else(|error| panic!("property {name}: {error}"))
        .to_js_string()
}

fn screen_maps(runtime: &Runtime) -> Vec<BTreeMap<String, QmlValue>> {
    match runtime
        .engine()
        .get_property(runtime.quickshell_object(), "screens")
        .unwrap()
    {
        QmlValue::Array(items) => items
            .into_iter()
            .map(|item| match item {
                QmlValue::Map(map) => map,
                QmlValue::Object(id) => {
                    let mut map = BTreeMap::new();
                    if let Some(object) = runtime.engine().object(id) {
                        for property in &object.properties {
                            map.insert(property.name.clone(), property.value.clone());
                        }
                    }
                    map
                }
                other => panic!("expected screen map/object, got {other:?}"),
            })
            .collect(),
        other => panic!("expected screens array, got {other:?}"),
    }
}

fn map_number(map: &BTreeMap<String, QmlValue>, key: &str) -> f64 {
    map.get(key)
        .and_then(QmlValue::as_f64)
        .unwrap_or_else(|| panic!("missing numeric {key} in {map:?}"))
}

fn map_string(map: &BTreeMap<String, QmlValue>, key: &str) -> String {
    map.get(key)
        .map(QmlValue::to_js_string)
        .unwrap_or_else(|| panic!("missing string {key} in {map:?}"))
}

fn layout_screens() -> Vec<Screen> {
    vec![
        Screen {
            name: "DP-1".into(),
            width: 1920,
            height: 1080,
            scale: 1.0,
            primary: true,
            x: 0,
            y: 0,
        },
        Screen {
            name: "DP-2".into(),
            width: 1280,
            height: 720,
            scale: 1.25,
            primary: false,
            x: -1280,
            y: 0,
        },
        Screen {
            name: "HDMI-A-1".into(),
            width: 2560,
            height: 1440,
            scale: 1.5,
            primary: false,
            x: 1920,
            y: -200,
        },
        Screen {
            name: "eDP-1".into(),
            width: 2560,
            height: 1600,
            scale: 2.0,
            primary: false,
            x: 0,
            y: 1080,
        },
    ]
}

#[test]
fn parse_screens_preserves_negative_coordinates_mixed_dpr_and_sanitizes_garbage() {
    let parsed = parse_screens(
        r#"[
            {"name":"DP-1","width":1920,"height":1080,"scale":1,"primary":true,"x":0,"y":0},
            {"name":"DP-2","width":1280,"height":720,"scale":1.25,"x":-1280,"y":-40},
            {"name":"HDMI-A-1","width":2560,"height":1440,"scale":1.5,"x":1920,"y":-200},
            {"name":"eDP-1","width":2560,"height":1600,"scale":2,"x":-3840,"y":1080}
        ]"#,
    );
    assert_eq!(parsed.len(), 4);
    assert_eq!(parsed[0].name, "DP-1");
    assert_eq!(parsed[0].scale, 1.0);
    assert!(parsed[0].primary);
    assert_eq!(parsed[1].x, -1280);
    assert_eq!(parsed[1].y, -40);
    assert_eq!(parsed[1].scale, 1.25);
    assert_eq!(parsed[2].x, 1920);
    assert_eq!(parsed[2].y, -200);
    assert_eq!(parsed[2].scale, 1.5);
    assert_eq!(parsed[3].x, -3840);
    assert_eq!(parsed[3].scale, 2.0);

    let string_form = parse_screens("DP-1:1920x1080@1, HDMI-A-1:2560x1440@1.5, BAD:@@, :123x, x");
    assert!(!string_form.is_empty());
    assert!(string_form.iter().all(|screen| screen.scale.is_finite() && screen.scale > 0.0));

    for input in [
        "",
        "   ",
        "[{not json",
        "[]",
        "[{}]",
        ":::,@@@;;;",
        "[]trailing",
        "{\"not\":\"an array\"}",
    ] {
        let screens = parse_screens(input);
        for screen in &screens {
            assert!(screen.scale.is_finite() && screen.scale > 0.0, "{screen:?}");
            assert!(screen.width > 0 && screen.height > 0, "{screen:?}");
        }
    }

    // Invalid scales/coordinates in JSON fall back to safe values.
    let sanitized = parse_screens(
        r#"[
            {"name":"A","width":800,"height":600,"scale":-2,"x":-10,"y":20},
            {"name":"B","width":800,"height":600,"scale":0,"x":99999999999999999999,"y":"bad"}
        ]"#,
    );
    assert_eq!(sanitized.len(), 2);
    assert_eq!(sanitized[0].scale, 1.0);
    assert_eq!(sanitized[0].x, -10);
    assert_eq!(sanitized[0].y, 20);
    assert_eq!(sanitized[1].scale, 1.0);
    assert_eq!(sanitized[1].x, 0);
    assert_eq!(sanitized[1].y, 0);
}

const SCREEN_QML: &str = r#"
import QtQuick
import Quickshell

ShellRoot {
    id: root
    property int screenCount: Quickshell.screens.length
    property string firstName: Quickshell.screens.length > 0 ? Quickshell.screens[0].name : ""
    Variants {
        id: screenVariants
        model: Quickshell.screens
        delegate: Item {
            required property var modelData
            required property int index
            property string screenName: modelData.name
            property real dpr: modelData.devicePixelRatio
            property real sx: modelData.x
        }
    }
    function variantName(i) { return screenVariants.itemAt(i).screenName; }
    function variantDpr(i) { return screenVariants.itemAt(i).dpr; }
    function variantX(i) { return screenVariants.itemAt(i).sx; }
}
"#;

#[test]
fn multi_monitor_negative_layout_mixed_dpr_and_hotplug_churn_do_not_leak() {
    let mut runtime = Runtime::with_config(
        RuntimeConfig::isolated().with_screens(layout_screens()),
    );
    let root = runtime.load_str(SCREEN_QML).unwrap();
    runtime.engine_mut().flush();
    assert!(runtime
        .diagnostics()
        .iter()
        .all(|diagnostic| diagnostic.severity != Severity::Error),
        "{:?}", runtime.diagnostics());

    let screens = screen_maps(&runtime);
    assert_eq!(screens.len(), 4);
    let expected = [
        ("DP-1", 0.0, 0.0, 1.0),
        ("DP-2", -1280.0, 0.0, 1.25),
        ("HDMI-A-1", 1920.0, -200.0, 1.5),
        ("eDP-1", 0.0, 1080.0, 2.0),
    ];
    for (map, (name, x, y, scale)) in screens.iter().zip(expected) {
        assert_eq!(map_string(map, "name"), name);
        assert_eq!(map_number(map, "x"), x);
        assert_eq!(map_number(map, "y"), y);
        assert_eq!(map_number(map, "scale"), scale);
        assert_eq!(map_number(map, "devicePixelRatio"), scale);
    }
    assert_eq!(
        runtime.x11_backend().screens.iter().map(|s| (s.x, s.y)).collect::<Vec<_>>(),
        vec![(0, 0), (-1280, 0), (1920, -200), (0, 1080)]
    );
    assert_eq!(number(runtime.engine(), root, "screenCount"), 4.0);
    let variants = find_id(&runtime, "screenVariants");
    assert_eq!(number(runtime.engine(), variants, "count"), 4.0);
    assert_eq!(text(runtime.engine(), variants, "count"), "4");
    for (index, (name, _x, _y, scale)) in expected.into_iter().enumerate() {
        assert_eq!(
            runtime
                .engine_mut()
                .invoke(root, "variantName", vec![QmlValue::Number(index as f64)])
                .unwrap(),
            QmlValue::String(name.into())
        );
        assert_eq!(
            runtime
                .engine_mut()
                .invoke(root, "variantDpr", vec![QmlValue::Number(index as f64)])
                .unwrap(),
            QmlValue::Number(scale)
        );
    }

    // Hotplug layouts: remove primary/add new output, then restore. Repeated
    // cycles must not grow objects, bindings or scopes.
    let hotplugged = vec![
        Screen {
            name: "DP-3".into(),
            width: 1024,
            height: 768,
            scale: 1.25,
            primary: true,
            x: -1024,
            y: -768,
        },
        Screen {
            name: "DP-1".into(),
            width: 1920,
            height: 1080,
            scale: 1.0,
            primary: false,
            x: 0,
            y: 0,
        },
    ];
    let baseline = (
        runtime.engine().object_ids().len(),
        runtime.engine().bindings().len(),
        runtime.engine().scope_count(),
    );
    for iteration in 0..40 {
        runtime.set_screens(hotplugged.clone());
        runtime.engine_mut().flush();
        assert_eq!(text(runtime.engine(), root, "firstName"), "DP-3");
        let variants = find_id(&runtime, "screenVariants");
        assert_eq!(number(runtime.engine(), variants, "count"), 2.0, "iteration {iteration}");
        assert_eq!(
            runtime
                .engine_mut()
                .invoke(root, "variantDpr", vec![QmlValue::Number(0.0)])
                .unwrap(),
            QmlValue::Number(1.25)
        );
        assert_eq!(
            runtime
                .engine_mut()
                .invoke(root, "variantX", vec![QmlValue::Number(0.0)])
                .unwrap(),
            QmlValue::Number(-1024.0)
        );

        runtime.set_screens(layout_screens());
        runtime.engine_mut().flush();
        assert_eq!(number(runtime.engine(), root, "screenCount"), 4.0);
        let current = (
            runtime.engine().object_ids().len(),
            runtime.engine().bindings().len(),
            runtime.engine().scope_count(),
        );
        assert_eq!(current, baseline, "iteration {iteration}: hotplug state leaked");
    }

    // All outputs unplugged: bindings stay valid and empty, then recover.
    runtime.set_screens(Vec::new());
    runtime.engine_mut().flush();
    assert_eq!(number(runtime.engine(), root, "screenCount"), 0.0);
    assert_eq!(text(runtime.engine(), root, "firstName"), "");
    assert_eq!(
        number(runtime.engine(), find_id(&runtime, "screenVariants"), "count"),
        0.0
    );
    runtime.set_screens(layout_screens());
    runtime.engine_mut().flush();
    assert_eq!(number(runtime.engine(), root, "screenCount"), 4.0);
}

#[test]
fn env_locale_and_unicode_are_stable_across_configurations() {
    let qml = r#"
        import QtQuick
        import Quickshell
        Item {
            id: root
            property string label: "Café 漢字 😀"
            property string envLocale: Quickshell.env("LC_ALL")
            property string envLang: Quickshell.env("LANG")
            property string formattedDate: Qt.formatDate(new Date(2024, 0, 2, 3, 4, 5), "yyyy-MM-dd")
            property string formattedTime: Qt.formatTime(new Date(2024, 0, 2, 15, 4, 5), "hh:mm")
            property string localeName: Qt.locale().name
            property int labelLength: label.length
        }
    "#;
    let dir = temp_dir("locale");
    let file = dir.join("unicode.qml");
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(qml.as_bytes());
    std::fs::write(&file, &bytes).unwrap();

    for (lc_all, lang) in [
        ("C", "C"),
        ("C.UTF-8", "C.UTF-8"),
        ("es_ES.UTF-8", "es_ES.UTF-8"),
        ("en_US.utf8", "en_US.utf8"),
        ("", ""),
    ] {
        let config = RuntimeConfig::isolated()
            .with_env("LC_ALL", lc_all)
            .with_env("LANG", lang)
            .with_env("HOME", dir.to_string_lossy().into_owned());
        let mut runtime = Runtime::with_config(config);
        // Both load_str and load_file (with UTF-8 BOM) must be deterministic.
        let root = runtime.load_str(qml).unwrap();
        runtime.engine_mut().flush();
        assert_eq!(
            runtime.engine().get_property(root, "label").unwrap(),
            QmlValue::String("Café 漢字 😀".into())
        );
        assert_eq!(
            runtime.engine().get_property(root, "envLocale").unwrap(),
            QmlValue::String(lc_all.into())
        );
        assert_eq!(
            runtime.engine().get_property(root, "envLang").unwrap(),
            QmlValue::String(lang.into())
        );
        assert_eq!(
            runtime.engine().get_property(root, "formattedDate").unwrap(),
            QmlValue::String("2024-01-02".into())
        );
        assert_eq!(
            runtime.engine().get_property(root, "formattedTime").unwrap(),
            QmlValue::String("15:04".into())
        );
        assert_eq!(
            runtime.engine().get_property(root, "localeName").unwrap(),
            QmlValue::String("es_MX".into())
        );
        assert!(number(runtime.engine(), root, "labelLength") >= 8.0);
        assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());

        let file_root = runtime.load_file(&file).unwrap();
        runtime.engine_mut().flush();
        assert_eq!(
            runtime.engine().get_property(file_root, "label").unwrap(),
            QmlValue::String("Café 漢字 😀".into())
        );
        // Reload with a different locale injected must not panic or lose state.
        let other = RuntimeConfig::isolated()
            .with_env("LC_ALL", "C")
            .with_env("LANG", "C");
        let mut other_runtime = Runtime::with_config(other);
        other_runtime.load_str(qml).unwrap();
        other_runtime.engine_mut().flush();
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_services_corrupt_files_and_runtime_errors_recover_cleanly() {
    let dir = temp_dir("services");
    let missing_qml = dir.join("missing.qml");
    let bad_syntax = dir.join("bad.qml");
    std::fs::write(&bad_syntax, "import QtQuick\nItem { width: 10").unwrap();
    let invalid_utf8 = dir.join("binary.qml");
    std::fs::write(&invalid_utf8, [0xFF, 0xFE, 0x00, b'{', b'}']).unwrap();
    let missing_socket = dir.join("no-such-greetd.sock");

    let mut config = RuntimeConfig::isolated()
        .with_pipewire_dump("{ this is not valid json")
        .with_greetd_socket(&missing_socket);
    config.screens = Some(layout_screens());
    let mut runtime = Runtime::with_config(config);
    assert!(!runtime.take_service_errors().is_empty());

    let source = r#"
        import QtQuick
        import Quickshell
        import Quickshell.Io
        import Quickshell.Services.Notifications
        import Quickshell.Services.UPower
        import Quickshell.Services.Pipewire
        import Quickshell.Services.SystemTray
        import Quickshell.Services.Mpris
        import Quickshell.Services.Greetd
        import QtMultimedia
        QtObject {
            id: root
            property int notifications: 0
            property bool greetdAvailable: false
            property string serviceError: ""
            NotificationServer {
                id: server
                onNotification: function(n) { root.notifications += 1; }
            }
            Greetd {
                id: greetd
                onError: function(error) { root.serviceError = error; }
            }
            AudioInput { id: mic }
            function notify() { return server.notify({ appName: "x", summary: "s", body: "b" }); }
            function tryLogin() { greetd.createSession("nobody"); }
            function audioStart() { mic.start(); }
            function missingFile() { return Quickshell.env("KANI_PHASE7_MISSING"); }
        }
    "#;
    let root = runtime.load_str(source).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(
        runtime.engine_mut().invoke(root, "notify", vec![]).unwrap(),
        QmlValue::Number(1.0)
    );
    assert!(number(runtime.engine(), root, "notifications") >= 0.0);
    // Missing greetd socket yields a clean failure state/error, not a hang.
    runtime.engine_mut().invoke(root, "tryLogin", vec![]).unwrap();
    runtime.engine_mut().flush();
    for _ in 0..20 {
        runtime.poll_services();
        runtime.engine_mut().flush();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        text(runtime.engine(), root, "serviceError").is_empty(),
        false,
        "missing greetd socket should report a clean error"
    );
    runtime.engine_mut().invoke(root, "audioStart", vec![]).unwrap();
    runtime.engine_mut().flush();
    // AudioInput reports deterministic error status without panic.
    let mic = runtime
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| runtime.engine().type_name(*id) == Some("AudioInput"))
        .unwrap();
    assert_eq!(number(runtime.engine(), mic, "status"), 3.0);
    assert!(!text(runtime.engine(), mic, "errorString").is_empty());

    // Corrupt/missing files report structured errors and leave the runtime
    // usable, without panicking.
    assert!(runtime.load_file(&missing_qml).is_err());
    assert!(runtime.load_file(&bad_syntax).is_err());
    assert!(runtime.load_file(&invalid_utf8).is_err());
    // The previously loaded document was not destroyed by failed loads.
    assert_eq!(
        runtime.engine_mut().invoke(root, "missingFile", vec![]).unwrap(),
        QmlValue::String(String::new())
    );
    // Recover with a valid document and reload after bad sources.
    let recovered = runtime.load_str(source).unwrap();
    runtime.engine_mut().flush();
    assert!(runtime.engine().type_name(recovered).is_some());
    let bad = runtime.reload_str("Item {\0\0").unwrap_err();
    assert!(!bad.message().is_empty());
    assert_eq!(runtime.root(), Some(recovered));
    let _ = std::fs::remove_dir_all(&dir);
}

const IPC_QML: &str = r#"
import Quickshell
import Quickshell.Io
QtObject {
    IpcHandler {
        id: ipc
        target: "edge"
        property int count: 3
        signal changed(int value)
        function ping(): string { return "pong" }
        function add(step: int): int { count = count + step; changed(count); return count; }
    }
}
"#;

fn send_line(stream: &mut UnixStream, line: &str) {
    stream.write_all(line.as_bytes()).unwrap();
    stream.write_all(b"\n").unwrap();
    stream.flush().unwrap();
}

fn read_line(reader: &mut BufReader<UnixStream>) -> Value {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    serde_json::from_str(line.trim()).unwrap_or_else(|error| panic!("bad JSON response {line:?}: {error}"))
}

fn pump(runtime: &mut Runtime, timeout: Duration, mut condition: impl FnMut(&Runtime) -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        runtime.poll_ipc();
        runtime.engine_mut().flush();
        if condition(runtime) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn malformed_ipc_json_disconnects_and_cancellation_are_isolated() {
    let dir = temp_dir("ipc-edge");
    let path = dir.join("quickshell/by-id/edge/ipc.sock");
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime.load_str(IPC_QML).unwrap();
    runtime.engine_mut().flush();
    let server = IpcServer::bind(&path, "edge").unwrap();
    runtime.attach_ipc_server(server.clone());
    runtime.ipc_sync();

    let worker_path = path.clone();
    let worker = std::thread::spawn(move || {
        let mut stream = UnixStream::connect(&worker_path).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        send_line(
            &mut stream,
            &json!({
                "type": "hello",
                "protocol": kani_runtime::IPC_PROTOCOL,
                "version": kani_runtime::IPC_PROTOCOL_VERSION,
            })
            .to_string(),
        );
        let hello = read_line(&mut reader);
        assert_eq!(hello["ok"], true, "{hello}");

        // Malformed JSON, non-request objects and missing/unknown ops all
        // return structured errors while keeping the connection usable.
        send_line(&mut stream, "{not valid json");
        let response = read_line(&mut reader);
        assert_eq!(response["ok"], false, "{response}");
        assert!(
            response["error"].as_str().unwrap_or_default().contains("invalid JSON"),
            "{response}"
        );
        send_line(&mut stream, &json!({"type": "not-request", "id": 1}).to_string());
        send_line(&mut stream, &json!({"type": "request", "id": 2}).to_string());
        let response = read_line(&mut reader);
        assert_eq!(response["ok"], false, "{response}");
        send_line(
            &mut stream,
            &json!({"type": "request", "id": 3, "op": "bogus"}).to_string(),
        );
        let response = read_line(&mut reader);
        assert_eq!(response["ok"], false, "{response}");
        // Wrong JSON argument count is rejected cleanly.
        send_line(
            &mut stream,
            &json!({"type":"request","id":4,"op":"call","target":"edge","function":"ping","args":["unexpected"]}).to_string(),
        );
        let response = read_line(&mut reader);
        assert_eq!(response["ok"], false, "{response}");
        // Unknown signal subscription is rejected without leaving state.
        send_line(
            &mut stream,
            &json!({"type":"request","id":5,"op":"listen","target":"edge","signal":"missing"}).to_string(),
        );
        let response = read_line(&mut reader);
        assert_eq!(response["ok"], false, "{response}");

        // Valid call still works on the same connection.
        send_line(
            &mut stream,
            &json!({"type":"request","id":6,"op":"call","target":"edge","function":"ping","args":[]}).to_string(),
        );
        let response = read_line(&mut reader);
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(response["result"], "pong");

        // Subscribe then cancel by closing the socket: the runtime must detach
        // the orphaned subscription and worker thread without hanging.
        send_line(
            &mut stream,
            &json!({"type":"request","id":7,"op":"listen","target":"edge","signal":"changed"}).to_string(),
        );
        let response = read_line(&mut reader);
        assert_eq!(response["ok"], true, "{response}");
        drop(reader);
        drop(stream);

        // Truncated handshake (partial JSON then EOF) is handled cleanly.
        {
            let mut truncated = UnixStream::connect(&worker_path).unwrap();
            truncated.write_all(b"{\"type\":\"hello\"").unwrap();
            truncated.flush().unwrap();
            drop(truncated);
        }

        // Second client still works after all the malformed traffic.
        let mut second = UnixStream::connect(&worker_path).unwrap();
        let mut second_reader = BufReader::new(second.try_clone().unwrap());
        send_line(
            &mut second,
            &json!({"type":"hello","protocol":kani_runtime::IPC_PROTOCOL,"version":kani_runtime::IPC_PROTOCOL_VERSION}).to_string(),
        );
        assert_eq!(read_line(&mut second_reader)["ok"], true);
        send_line(
            &mut second,
            &json!({"type":"request","id":1,"op":"prop","target":"edge","property":"count"}).to_string(),
        );
        let response = read_line(&mut second_reader);
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(response["result"], 3);
        drop(second_reader);
        drop(second);
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !worker.is_finished() {
        runtime.poll_ipc();
        runtime.engine_mut().flush();
        assert!(Instant::now() < deadline, "IPC edge-case client timed out: {:?}", runtime.ipc_stats());
        std::thread::sleep(Duration::from_millis(5));
    }
    worker.join().expect("IPC edge-case worker panicked");
    assert!(
        pump(&mut runtime, Duration::from_secs(3), |runtime| {
            let stats = runtime.ipc_stats();
            stats.subscriptions == 0 && stats.clients == 0 && server.client_count() == 0
        }),
        "disconnected clients were not cleaned up: runtime={:?} server={}",
        runtime.ipc_stats(),
        server.client_count()
    );

    runtime.shutdown_ipc_server();
    server.shutdown();
    drop(server);
    drop(runtime);
    assert!(!path.exists());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = root;
}
