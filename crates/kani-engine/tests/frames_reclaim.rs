use std::sync::atomic::{AtomicU64, Ordering};

use kani_engine::ShellRuntime;
use kani_runtime::RuntimeConfig;
use qml_runtime::QmlValue;

static NEXT: AtomicU64 = AtomicU64::new(0);

#[test]
fn shell_runtime_reload_preserves_frame_log_and_reclaim_keeps_root() {
    let dir = std::env::temp_dir().join(format!(
        "kani-engine-frames-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("frames.jsonl");
    let source = |version: i32| {
        format!(
            r#"
            import QtQuick
            import Quickshell
            ShellRoot {{
                id: root
                property int version: {version}
                PanelWindow {{ implicitWidth: 100; implicitHeight: 20 }}
            }}
            "#
        )
    };
    let mut runtime = ShellRuntime::new(RuntimeConfig::isolated());
    let root = runtime.load_str(&source(1)).unwrap();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    runtime
        .start_frame_log(log.to_str().unwrap())
        .unwrap();
    runtime.tick(16.0);
    runtime.flush();
    assert_eq!(runtime.frame_log_status().map(|s| s.1), Some(1));
    let _ = root;

    // Host-managed reload replaces the inner Runtime; the frame log stays open.
    runtime.load_str(&source(2)).unwrap();
    runtime.tick(16.0);
    runtime.flush();
    let status = runtime.frame_log_status().expect("frame log preserved");
    assert_eq!(status.1, 2, "{status:?}");
    assert!(status.3, "log remains open: {status:?}");

    // Reclaim flushes and trims caches without touching the active root.
    let report = runtime.reclaim_memory();
    assert_eq!(report["ok"], true);
    let root = runtime.engine().root().unwrap();
    assert_eq!(
        runtime
            .engine()
            .get_property(root, "version")
            .unwrap(),
        QmlValue::Number(2.0)
    );
    runtime.stop_frame_log();
    let lines = std::fs::read_to_string(&log).unwrap();
    assert_eq!(lines.lines().count(), 2);
    let first: kani_engine::serde_json::Value =
        kani_engine::serde_json::from_str(lines.lines().next().unwrap()).unwrap();
    assert!(first["timestamp_ms"].as_u64().unwrap() > 0);
    assert!(first["window"].is_object());
    let _ = std::fs::remove_dir_all(&dir);
}
