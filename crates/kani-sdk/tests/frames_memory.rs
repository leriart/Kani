use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use kani_sdk::{KaniApp, ShutdownPolicy};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kani-sdk-frames-memory-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const SHELL: &str = r#"
import QtQuick
import Quickshell
ShellRoot {
    id: root
    property int value: 42
    PanelWindow {
        implicitWidth: 200
        implicitHeight: 40
    }
}
"#;

#[test]
fn sdk_frame_log_records_frames_across_reload_and_reclaim_preserves_root() {
    let dir = temp_dir();
    let root = dir.join("shell.qml");
    std::fs::write(&root, SHELL).unwrap();
    let log = dir.join("frames.jsonl");
    let mut app = KaniApp::builder()
        .with_root_file(&root)
        .with_frame_log(&log)
        .with_shutdown_policy(ShutdownPolicy::Manual)
        .build();
    app.load().unwrap();
    app.start().unwrap();
    app.step(16.0).unwrap();
    app.step(16.0).unwrap();
    let status = app.frame_log_status().expect("frame log status");
    assert_eq!(status.0, log.to_string_lossy());
    assert!(status.1 >= 2, "{status:?}");
    assert!(status.3, "log should be open");

    // Reload keeps the same open log and appends new frames.
    assert!(app.reload().unwrap());
    app.step(16.0).unwrap();
    let after_reload = app.frame_log_status().unwrap();
    assert!(after_reload.1 > status.1, "{after_reload:?}");

    let reclaim = app.reclaim_memory();
    assert_eq!(reclaim["ok"], true);
    assert_eq!(reclaim["action"], "reclaim");
    assert!(reclaim["before"]["objects"].as_u64().unwrap() > 0);
    assert!(reclaim["after"]["objects"].as_u64().unwrap() > 0);
    assert!(reclaim["js_gc"].is_string());
    let engine = app.engine().expect("document stays loaded");
    let root_id = engine.root().expect("root stays alive");
    assert_eq!(
        engine.get_property(root_id, "value").unwrap().as_f64(),
        Some(42.0)
    );

    app.stop().unwrap();
    let closed = app.frame_log_status().unwrap();
    assert!(!closed.3, "log closed on stop");

    let contents = std::fs::read_to_string(&log).unwrap();
    let lines: Vec<kani_engine::serde_json::Value> = contents
        .lines()
        .map(|line| serde_json_parse(line))
        .collect();
    assert_eq!(lines.len() as u64, after_reload.1);
    for line in &lines {
        assert!(line["timestamp_ms"].as_u64().unwrap() > 0);
        assert!(line["frame"].as_u64().unwrap() >= 1);
        assert!(line["frame_ms"].as_f64().unwrap() >= 0.0);
        assert!(line["avg_ms"].as_f64().unwrap() >= 0.0);
        assert!(line["window"].is_object(), "{line}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn serde_json_parse(line: &str) -> kani_engine::serde_json::Value {
    kani_engine::serde_json::from_str(line).expect("valid JSONL")
}
