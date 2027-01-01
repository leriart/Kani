// SPDX-License-Identifier: AGPL-3.0-only
//! ShellRuntime reload lifecycle: Quickshell.reload() drives a transactional
//! reload of the last loaded file, emitting completed/failed on the right root.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use kani_engine::ShellRuntime;
use kani_runtime::RuntimeConfig;
use qml_runtime::{QmlValue, Severity};
use kani_session::ScreenInfo;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn temp_dir(tag: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "kani-engine-reload-{tag}-{}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn shell_source(version: u32) -> String {
    format!(
        r#"
import QtQuick
import Quickshell
ShellRoot {{
    id: root
    property int version: {version}
    property int completed: 0
    property int failed: 0
    property string lastError: ""
    Connections {{
        target: Quickshell
        function onReloadCompleted() {{ root.completed += 1 }}
        function onReloadFailed(message) {{ root.failed += 1; root.lastError = message }}
    }}
}}
"#
    )
}

fn prop(runtime: &ShellRuntime, object: qml_runtime::ObjectId, name: &str) -> QmlValue {
    runtime
        .engine()
        .get_property(object, name)
        .unwrap_or_else(|e| panic!("missing {name}: {e}"))
}

#[test]
fn shell_runtime_reload_success_failure_and_watch_inhibit() {
    let dir = temp_dir("shell");
    let path = dir.join("shell.qml");
    fs::write(&path, shell_source(1)).unwrap();
    let screens = vec![ScreenInfo::new("DP-1", 800, 600, 1.0).primary()];
    let mut runtime = ShellRuntime::with_screens(RuntimeConfig::isolated(), &screens);
    runtime.load_file(&path).unwrap();
    runtime.flush();
    assert!(runtime.diagnostics().iter().all(|d| d.severity != Severity::Error), "{:?}", runtime.diagnostics());
    let root1 = runtime.engine().root().unwrap();
    assert_eq!(prop(&runtime, root1, "version").as_f64(), Some(1.0));
    let _ = root1;

    // watchFiles / inhibitReloadPopup forwarded from the runtime.
    assert!(runtime.watch_files_enabled());
    runtime.inhibit_reload_popup();
    assert!(runtime.reload_popup_inhibited());

    // Quickshell.reload() queues a request; tick loads the new file and emits
    // reloadCompleted on the new generation.
    fs::write(&path, shell_source(2)).unwrap();
    let qs = runtime.runtime().quickshell_object();
    runtime
        .engine_mut()
        .invoke(qs, "reload", vec![])
        .unwrap();
    assert!(runtime.reload_requested());
    runtime.tick(16.0);
    runtime.flush();
    let root2 = runtime.engine().root().unwrap();
    assert_eq!(prop(&runtime, root2, "version").as_f64(), Some(2.0));
    assert_eq!(prop(&runtime, root2, "completed").as_f64(), Some(1.0));

    // Broken file: reload fails transactionally, old root stays alive and
    // receives reloadFailed with the error.
    fs::write(&path, "import QtQuick\nRectangle { width: 10\n").unwrap();
    let qs = runtime.runtime().quickshell_object();
    runtime
        .engine_mut()
        .invoke(qs, "reload", vec![])
        .unwrap();
    runtime.tick(16.0);
    runtime.flush();
    assert_eq!(runtime.engine().root(), Some(root2));
    assert_eq!(prop(&runtime, root2, "version").as_f64(), Some(2.0));
    assert_eq!(prop(&runtime, root2, "failed").as_f64(), Some(1.0));
    assert!(!prop(&runtime, root2, "lastError").to_js_string().is_empty());

    let _ = fs::remove_dir_all(&dir);
}
