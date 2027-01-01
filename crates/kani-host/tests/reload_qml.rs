// SPDX-License-Identifier: AGPL-3.0-only
//! HeadlessShell Quickshell.reload lifecycle reconciles the session plan and
//! preserves the previous generation on failure.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use kani_host::HeadlessShell;
use kani_runtime::RuntimeConfig;
use kani_session::ScreenInfo;
use kani_runtime::QmlValue;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn temp_dir(tag: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "kani-host-reload-{tag}-{}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn source(version: u32, windows: usize) -> String {
    let windows_qml: String = (0..windows)
        .map(|i| {
            format!(
                "PanelWindow {{ objectName: \"win{i}\"; implicitWidth: 100; implicitHeight: 30; anchors {{ top: true; left: true }} }}\n"
            )
        })
        .collect();
    format!(
        r##"
import QtQuick
import Quickshell
import Quickshell.Wayland
ShellRoot {{
    id: root
    property int version: {version}
    property int completed: 0
    property int failed: 0
    Connections {{
        target: Quickshell
        function onReloadCompleted() {{ root.completed += 1 }}
        function onReloadFailed(message) {{ root.failed += 1 }}
    }}
    {windows_qml}
}}
"##
    )
}

fn prop(host: &HeadlessShell, name: &str) -> QmlValue {
    let engine = host.runtime().engine();
    let root = engine.root().unwrap();
    engine
        .get_property(root, name)
        .unwrap_or_else(|e| panic!("missing {name}: {e}"))
}

#[test]
fn headless_shell_reload_reconciles_windows_and_emits_signals() {
    let dir = temp_dir("shell");
    let path = dir.join("shell.qml");
    fs::write(&path, source(1, 1)).unwrap();
    let screens = vec![ScreenInfo::new("DP-1", 800, 600, 1.0).primary()];
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens);
    host.load_file(&path).unwrap();
    assert_eq!(host.report().session_windows, 1);
    assert_eq!(prop(&host, "version").as_f64(), Some(1.0));

    // Quickshell.reload() -> tick reloads and reconciles the session plan.
    fs::write(&path, source(2, 2)).unwrap();
    let qs = host.runtime().runtime().quickshell_object();
    host.runtime_mut()
        .engine_mut()
        .invoke(qs, "reload", vec![])
        .unwrap();
    host.tick(16.0);
    assert_eq!(prop(&host, "version").as_f64(), Some(2.0));
    assert_eq!(prop(&host, "completed").as_f64(), Some(1.0));
    assert_eq!(host.report().session_windows, 2);

    // Broken reload keeps the old root and windows, emits reloadFailed.
    fs::write(&path, "import QtQuick\nShellRoot { PanelWindow { width: 1").unwrap();
    host.runtime_mut()
        .engine_mut()
        .invoke(qs, "reload", vec![])
        .unwrap();
    host.tick(16.0);
    assert_eq!(prop(&host, "version").as_f64(), Some(2.0));
    assert_eq!(prop(&host, "failed").as_f64(), Some(1.0));
    assert_eq!(host.report().session_windows, 2);

    // Inhibit & watchFiles hooks work on the headless host runtime.
    host.runtime_mut().inhibit_reload_popup();
    assert!(host.runtime().reload_popup_inhibited());

    host.shutdown().unwrap();
    let _ = fs::remove_dir_all(&dir);
}
