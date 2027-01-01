// SPDX-License-Identifier: AGPL-3.0-only
//! SDK reload lifecycle connected to QML Quickshell.reload(), reloadCompleted,
//! reloadFailed, watchFiles and inhibitReloadPopup.

use kani_sdk::{FakeClock, FakeWatcher, KaniApp, KaniEvent, LifecycleState};
use qml_runtime::QmlValue;

mod common;
use common::TempShell;

fn source(version: u32) -> String {
    format!(
        r##"
import QtQuick
import Quickshell
Rectangle {{
    id: root
    width: 120
    height: 60
    color: "#112233"
    property int version: {version}
    property int completed: 0
    property int failed: 0
    property string lastError: ""
    Connections {{
        target: Quickshell
        function onReloadCompleted() {{ root.completed += 1 }}
        function onReloadFailed(message) {{ root.failed += 1; root.lastError = message }}
    }}
    function doReload() {{ Quickshell.reload() }}
    function setWatch(v) {{ Quickshell.watchFiles = v }}
}}
"##
    )
}

fn root_prop(app: &KaniApp, name: &str) -> QmlValue {
    let engine = app.engine().expect("engine");
    let root = engine.root().expect("root");
    engine
        .get_property(root, name)
        .unwrap_or_else(|e| panic!("missing {name}: {e}"))
}

fn invoke_root(app: &mut KaniApp, function: &str, args: Vec<QmlValue>) -> QmlValue {
    let engine = app.engine_mut().expect("engine");
    let root = engine.root().expect("root");
    engine.invoke(root, function, args).unwrap()
}

#[test]
fn sdk_quickshell_reload_complete_fail_watch_inhibit() {
    let shell = TempShell::new("sdk-qml-reload");
    shell.write_shell(source(1));
    let watcher = FakeWatcher::new();
    let trigger = watcher.clone();
    let clock = FakeClock::new(0);
    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_clock(clock.clone())
        .with_watcher(watcher)
        .with_watch_interval_ms(1)
        .build();
    app.start().unwrap();
    assert_eq!(app.state(), LifecycleState::Running);
    assert_eq!(root_prop(&app, "version").as_f64(), Some(1.0));
    assert_eq!(app.take_events().len() > 0, true);

    // QML Quickshell.reload() drives a real host reload generation.
    shell.write_shell(source(2));
    invoke_root(&mut app, "doReload", vec![]);
    let report = app.step(16.0).unwrap();
    assert!(report.reloaded, "QML reload request must reload the host");
    assert_eq!(app.generation(), 2);
    assert_eq!(root_prop(&app, "version").as_f64(), Some(2.0));
    assert_eq!(root_prop(&app, "completed").as_f64(), Some(1.0));
    let events = app.take_events();
    assert!(events
        .iter()
        .any(|event| matches!(event, KaniEvent::Reloaded { generation: 2, .. })));

    // Broken edit: old generation stays alive and receives reloadFailed.
    shell.write_shell("import QtQuick\nRectangle { width: 10\n");
    invoke_root(&mut app, "doReload", vec![]);
    let report = app.step(16.0).unwrap();
    assert!(!report.reloaded);
    assert_eq!(app.state(), LifecycleState::Running);
    assert_eq!(app.generation(), 2);
    assert_eq!(root_prop(&app, "version").as_f64(), Some(2.0));
    assert_eq!(root_prop(&app, "failed").as_f64(), Some(1.0));
    assert!(!root_prop(&app, "lastError").to_js_string().is_empty());
    assert!(app.last_reload_error().is_some());
    let events = app.take_events();
    assert!(events
        .iter()
        .any(|event| matches!(event, KaniEvent::ReloadFailed { generation: 3, .. })));

    // Programmatic SDK request hook recovers with generation 3.
    shell.write_shell(source(3));
    assert!(app.request_reload());
    let report = app.step(16.0).unwrap();
    assert!(report.reloaded);
    assert_eq!(app.generation(), 3);
    assert_eq!(root_prop(&app, "version").as_f64(), Some(3.0));
    assert_eq!(root_prop(&app, "completed").as_f64(), Some(1.0));
    assert!(app.last_reload_error().is_none());
    app.take_events();

    // watchFiles=false disables watcher-driven reloads; true re-enables them.
    invoke_root(&mut app, "setWatch", vec![QmlValue::Bool(false)]);
    app.step(0.0).unwrap();
    let (value, explicit) = app.watch_files();
    assert_eq!((value, explicit), (false, true));
    shell.write_shell(source(4));
    trigger.trigger(shell.shell_qml());
    let report = app.step(16.0).unwrap();
    assert!(!report.reloaded, "watchFiles=false must suppress watcher reload");
    assert_eq!(app.generation(), 3);
    assert_eq!(root_prop(&app, "version").as_f64(), Some(3.0));

    invoke_root(&mut app, "setWatch", vec![QmlValue::Bool(true)]);
    app.step(0.0).unwrap();
    trigger.trigger(shell.shell_qml());
    let report = app.step(16.0).unwrap();
    assert!(report.reloaded, "watchFiles=true must allow watcher reload");
    assert_eq!(app.generation(), 4);
    assert_eq!(root_prop(&app, "version").as_f64(), Some(4.0));

    // inhibitReloadPopup is a real flag.
    assert!(!app.reload_popup_inhibited());
    assert!(app.inhibit_reload_popup());
    assert!(app.reload_popup_inhibited());

    app.stop().unwrap();
    assert_eq!(app.state(), LifecycleState::Stopped);
}
