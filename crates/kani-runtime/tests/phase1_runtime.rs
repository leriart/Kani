use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kani_runtime::{Runtime, RuntimeConfig};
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

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kani-phase1-{tag}-{}-{}",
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

fn escape_qml(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn wait_for_file(path: &Path, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if path.exists() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn property_number(runtime: &Runtime, object: ObjectId, name: &str) -> f64 {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::Number(value) => value,
        other => panic!("expected number property {name}, got {other:?}"),
    }
}

fn property_string(runtime: &Runtime, object: ObjectId, name: &str) -> String {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::String(value) => value,
        other => panic!("expected string property {name}, got {other:?}"),
    }
}

#[test]
fn exec_detached_respects_real_process_flag() {
    let dir = temp_dir("exec-detached");
    let isolated_marker = dir.join("isolated.txt");
    let real_marker = dir.join("real.txt");
    let detached_marker = dir.join("detached.txt");

    let isolated_script = format!(
        "printf isolated > \"{}\"",
        isolated_marker.to_string_lossy()
    );
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(&format!(
            r#"
            import QtQuick
            import Quickshell
            QtObject {{
                id: root
                function run() {{
                    Quickshell.execDetached(["/bin/sh", "-c", "{}"]);
                }}
            }}
            "#,
            escape_qml(&isolated_script)
        ))
        .unwrap();
    runtime.engine_mut().invoke(root, "run", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert!(!isolated_marker.exists(), "isolated runtime must not spawn");
    assert_eq!(runtime.exec_log().len(), 1);
    assert_eq!(runtime.exec_log()[0][0], "/bin/sh");

    let real_script = format!(
        "printf real > \"{}\"",
        real_marker.to_string_lossy()
    );
    let detached_script = format!(
        "printf detached > \"{}\"",
        detached_marker.to_string_lossy()
    );
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated().with_real_processes(true));
    let root = runtime
        .load_str(&format!(
            r#"
            import QtQuick
            import Quickshell
            import Quickshell.Io
            QtObject {{
                id: root
                Process {{
                    id: proc
                    command: ["/bin/sh", "-c", "{}"]
                }}
                function runExec() {{
                    Quickshell.execDetached(["/bin/sh", "-c", "{}"]);
                }}
                function runStartDetached() {{
                    proc.startDetached();
                }}
            }}
            "#,
            escape_qml(&detached_script),
            escape_qml(&real_script)
        ))
        .unwrap();
    runtime.engine_mut().invoke(root, "runExec", vec![]).unwrap();
    runtime
        .engine_mut()
        .invoke(root, "runStartDetached", vec![])
        .unwrap();
    runtime.engine_mut().flush();
    assert!(
        wait_for_file(&real_marker, Duration::from_secs(3)),
        "execDetached should spawn a real detached process"
    );
    assert!(
        wait_for_file(&detached_marker, Duration::from_secs(3)),
        "Process.startDetached should spawn a real detached process"
    );
    assert_eq!(std::fs::read_to_string(&real_marker).unwrap(), "real");
    assert_eq!(
        std::fs::read_to_string(&detached_marker).unwrap(),
        "detached"
    );
    assert_eq!(runtime.exec_log().len(), 1);
    assert_eq!(runtime.process_log().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fileview_watch_poll_write_roots_atomic_and_errors() {
    let dir = temp_dir("fileview");
    let state_path = dir.join("state.json");
    std::fs::write(&state_path, r#"{"count": 1, "enabled": false}"#).unwrap();

    let mut config = RuntimeConfig::isolated().with_write_root(&dir);
    config.allow_real_reads = true;
    let mut runtime = Runtime::with_config(config);
    let root = runtime
        .load_str(&format!(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {{
                id: root
                property int loadedCount: 0
                property int changedCount: 0
                property int savedCount: 0
                property int failedCount: 0
                FileView {{
                    id: file
                    preload: false
                    path: "{}"
                    watchChanges: true
                    atomicWrites: true
                    onLoaded: root.loadedCount += 1
                    onFileChanged: root.changedCount += 1
                    onSaved: root.savedCount += 1
                    onSaveFailed: root.failedCount += 1
                    JsonAdapter {{
                        id: adapter
                        property int count: 0
                        property bool enabled: false
                    }}
                }}
                function load() {{ file.reload(); }}
                function writeViaAdapter() {{
                    adapter.count = 5;
                    adapter.enabled = true;
                    file.writeAdapter();
                }}
                function writeText(value) {{ file.setText(value); }}
                function writeData(value) {{ file.setData(value); }}
                function failWrite() {{
                    file.blockWrites = true;
                    file.setText("blocked");
                }}
            }}
            "#,
            escape_qml(&state_path.to_string_lossy())
        ))
        .unwrap();
    let file = find_id(&runtime, "file");
    let adapter = find_id(&runtime, "adapter");

    runtime.engine_mut().invoke(root, "load", vec![]).unwrap();
    runtime.engine_mut().flush();
    runtime.engine_mut().flush();
    assert_eq!(property_number(&runtime, root, "loadedCount"), 1.0);
    assert_eq!(property_number(&runtime, adapter, "count"), 1.0);
    assert_eq!(
        runtime.engine().get_property(file, "loaded").unwrap(),
        QmlValue::Bool(true)
    );

    // Respect the poll interval: no change before 1000ms even though the file
    // was modified externally.
    std::fs::write(&state_path, r#"{"count": 2, "enabled": true}"#).unwrap();
    runtime.engine_mut().tick(500.0);
    runtime.engine_mut().flush();
    assert_eq!(property_number(&runtime, root, "changedCount"), 0.0);
    assert_eq!(property_number(&runtime, adapter, "count"), 1.0);

    runtime.engine_mut().tick(500.0);
    runtime.engine_mut().flush();
    runtime.engine_mut().flush();
    assert_eq!(property_number(&runtime, root, "changedCount"), 1.0);
    assert_eq!(property_number(&runtime, adapter, "count"), 2.0);
    assert_eq!(
        runtime.engine().get_property(adapter, "enabled").unwrap(),
        QmlValue::Bool(true)
    );
    assert_eq!(
        runtime.engine().get_property(file, "text").unwrap(),
        QmlValue::String(r#"{"count": 2, "enabled": true}"#.into())
    );

    // Unchanged polls must not emit extra fileChanged signals.
    runtime.engine_mut().tick(1000.0);
    runtime.engine_mut().flush();
    runtime.engine_mut().flush();
    assert_eq!(property_number(&runtime, root, "changedCount"), 1.0);
    assert_eq!(property_number(&runtime, adapter, "count"), 2.0);

    // writeAdapter writes a real file through the configured write root.
    runtime
        .engine_mut()
        .invoke(root, "writeViaAdapter", vec![])
        .unwrap();
    runtime.engine_mut().flush();
    runtime.engine_mut().flush();
    assert_eq!(property_number(&runtime, root, "savedCount"), 1.0);
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_path).unwrap()).unwrap();
    assert_eq!(written["count"].as_f64(), Some(5.0));
    assert_eq!(written["enabled"].as_bool(), Some(true));
    let entries: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["state.json".to_string()], "no temp files left");

    // setText and setData also write real files in the configured root.
    runtime
        .engine_mut()
        .invoke(root, "writeText", vec![QmlValue::String("plain".into())])
        .unwrap();
    runtime.engine_mut().flush();
    runtime.engine_mut().flush();
    assert_eq!(std::fs::read_to_string(&state_path).unwrap(), "plain");
    assert_eq!(property_number(&runtime, root, "savedCount"), 2.0);

    runtime
        .engine_mut()
        .invoke(root, "writeData", vec![QmlValue::String("bytes".into())])
        .unwrap();
    runtime.engine_mut().flush();
    runtime.engine_mut().flush();
    assert_eq!(std::fs::read_to_string(&state_path).unwrap(), "bytes");
    assert_eq!(property_number(&runtime, root, "savedCount"), 3.0);

    // Failed writes propagate saveFailed and leave the real file untouched.
    runtime
        .engine_mut()
        .invoke(root, "failWrite", vec![])
        .unwrap();
    runtime.engine_mut().flush();
    runtime.engine_mut().flush();
    assert_eq!(property_number(&runtime, root, "failedCount"), 1.0);
    assert_eq!(std::fs::read_to_string(&state_path).unwrap(), "bytes");
    let entries: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["state.json".to_string()], "no temp files left");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn icon_path_fallback_and_check_overloads() {
    let dir = temp_dir("icons");
    let existing = dir.join("direct.png");
    std::fs::write(&existing, b"png").unwrap();
    let extension_guess = dir.join("guessed.png");
    std::fs::write(&extension_guess, b"png").unwrap();

    let config = RuntimeConfig::isolated()
        .with_icon("folder", "/usr/share/icons/folder.svg")
        .with_icon("fallback-icon", "/usr/share/icons/fallback.svg");
    let mut runtime = Runtime::with_config(config);
    let root = runtime
        .load_str(&format!(
            r#"
            import QtQuick
            import Quickshell
            QtObject {{
                id: root
                property string icon: Quickshell.iconPath("folder")
                property string fallback: Quickshell.iconPath("missing", "fallback.png")
                property string fallbackIcon: Quickshell.iconPath("missing", "fallback-icon")
                property string checkExisting: Quickshell.iconPath("folder", true)
                property string checkMissing: Quickshell.iconPath("missing", true)
                property string checkFalse: Quickshell.iconPath("missing", false)
                property string noFallback: Quickshell.iconPath("missing")
                property string directPath: Quickshell.iconPath("{}", true)
                property string guessedPath: Quickshell.iconPath("{}", true)
                property string missingPath: Quickshell.iconPath("{}/missing-icon", true)
                property bool hasFolder: Quickshell.hasThemeIcon("folder")
                property bool hasMissing: Quickshell.hasThemeIcon("missing")
            }}
            "#,
            escape_qml(&existing.to_string_lossy()),
            escape_qml(&dir.join("guessed").to_string_lossy()),
            escape_qml(&dir.to_string_lossy()),
        ))
        .unwrap();
    assert_eq!(
        property_string(&runtime, root, "icon"),
        "/usr/share/icons/folder.svg"
    );
    assert_eq!(property_string(&runtime, root, "fallback"), "fallback.png");
    assert_eq!(
        property_string(&runtime, root, "fallbackIcon"),
        "/usr/share/icons/fallback.svg"
    );
    assert_eq!(
        property_string(&runtime, root, "checkExisting"),
        "/usr/share/icons/folder.svg"
    );
    assert_eq!(property_string(&runtime, root, "checkMissing"), "");
    assert_eq!(property_string(&runtime, root, "checkFalse"), "");
    assert_eq!(property_string(&runtime, root, "noFallback"), "");
    assert_eq!(
        property_string(&runtime, root, "directPath"),
        existing.to_string_lossy()
    );
    assert_eq!(
        property_string(&runtime, root, "guessedPath"),
        dir.join("guessed.png").to_string_lossy()
    );
    assert_eq!(property_string(&runtime, root, "missingPath"), "");
    assert_eq!(
        runtime.engine().get_property(root, "hasFolder").unwrap(),
        QmlValue::Bool(true)
    );
    assert_eq!(
        runtime.engine().get_property(root, "hasMissing").unwrap(),
        QmlValue::Bool(false)
    );
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn qt_rgba_and_hsla_produce_parseable_color_strings() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r##"
            import QtQuick
            QtObject {
                id: root
                property color rgbaColor: Qt.rgba(1, 0.5, 0, 0.25)
                property color hslaColor: Qt.hsla(0.5, 1, 0.5, 0.5)
                property color darkerColor: Qt.darker("#ff0000", 2)
                property color alphaColor: Qt.alpha("#ff0000", 0.5)
            }
            "##,
        )
        .unwrap();
    assert_eq!(
        runtime.engine().get_property(root, "rgbaColor").unwrap(),
        QmlValue::String("rgba(255, 128, 0, 0.25)".into())
    );
    assert_eq!(
        runtime.engine().get_property(root, "hslaColor").unwrap(),
        QmlValue::String("rgba(0, 255, 255, 0.5)".into())
    );
    assert_eq!(
        runtime.engine().get_property(root, "darkerColor").unwrap(),
        QmlValue::String("#ff800000".into())
    );
    assert_eq!(
        runtime.engine().get_property(root, "alphaColor").unwrap(),
        QmlValue::String("#80ff0000".into())
    );
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
}

#[test]
fn qt_resolved_url_uses_declaring_file_directory_for_nested_components() {
    use std::path::PathBuf;
    let base = std::env::var_os("TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(format!("kani-phase1-resolved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("components")).unwrap();
    std::fs::create_dir_all(base.join("assets")).unwrap();
    std::fs::write(base.join("assets/icon.svg"), "<svg/>").unwrap();
    std::fs::write(
        base.join("components/Nested.qml"),
        r#"
        import QtQuick
        Item {
            readonly property string assetUrl: String(Qt.resolvedUrl("../assets/icon.svg"))
        }
        "#,
    )
    .unwrap();
    std::fs::write(
        base.join("shell.qml"),
        r#"
        import QtQuick
        import "components"
        Item {
            Nested { id: nested }
            readonly property string assetUrl: nested.assetUrl
        }
        "#,
    )
    .unwrap();
    let mut runtime = kani_runtime::Runtime::with_config(kani_runtime::RuntimeConfig::isolated());
    let root = runtime.load_file(base.join("shell.qml")).unwrap();
    let url = runtime
        .engine()
        .get_property(root, "assetUrl")
        .unwrap()
        .to_js_string();
    let expected = std::fs::canonicalize(base.join("assets/icon.svg")).unwrap();
    assert_eq!(url, format!("file://{}", expected.display()));
    assert!(
        runtime.diagnostics().iter().all(|d| d.severity != qml_runtime::Severity::Error),
        "{:?}",
        runtime.diagnostics()
    );
    let _ = std::fs::remove_dir_all(&base);
}
