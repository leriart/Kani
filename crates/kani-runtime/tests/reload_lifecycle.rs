// SPDX-License-Identifier: AGPL-3.0-only
//! Reload request/complete/fail/watchFiles/inhibit lifecycle tests for the
//! headless runtime and host-managed mode.

use kani_runtime::{Runtime, RuntimeConfig};
use qml_runtime::{ObjectId, QmlValue};

fn prop(runtime: &Runtime, object: ObjectId, name: &str) -> QmlValue {
    runtime
        .engine()
        .get_property(object, name)
        .unwrap_or_else(|e| panic!("missing {name}: {e}"))
}

const SRC: &str = r#"
import QtQuick
import Quickshell
ShellRoot {
    id: root
    property int reloads: 0
    property int failures: 0
    property bool watchFlag: Quickshell.watchFiles
    property bool inhibitFlag: false
    property string lastError: ""
    property var tempChild: tempItem
    Item { id: tempItem; objectName: "retired" }
    Connections {
        target: Quickshell
        function onReloadCompleted() { root.reloads += 1 }
        function onReloadFailed(message) { root.failures += 1; root.lastError = message }
    }
    function doReload() { Quickshell.reload() }
    function doInhibit() { Quickshell.inhibitReloadPopup() }
    function setWatch(v) { Quickshell.watchFiles = v }
    function retireChild() { Quickshell._retire(tempItem); GC() }
}
"#;

#[test]
fn managed_reload_request_complete_failure_watch_inhibit_and_retire() {
    let mut config = RuntimeConfig::isolated().with_managed_reload(true);
    config.managed_reload = true;
    let mut runtime = Runtime::with_config(config);
    let root = runtime.load_str(SRC).unwrap();
    runtime.engine_mut().flush();
    let qs = runtime.quickshell_object();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());

    // Quickshell.reload() queues a host-managed request instead of pretending
    // the reload already completed.
    runtime
        .engine_mut()
        .invoke(root, "doReload", vec![])
        .unwrap();
    assert!(runtime.reload_requested());
    assert!(runtime.take_reload_request());
    assert!(!runtime.reload_requested());
    runtime.notify_reload_completed();
    runtime.engine_mut().flush();
    assert_eq!(prop(&runtime, root, "reloads").as_f64(), Some(1.0));
    assert_eq!(prop(&runtime, qs, "__reloadCompletedCount").as_f64(), Some(1.0));
    assert_eq!(prop(&runtime, qs, "__reloadRequested").is_truthy(), false);

    // Failed reload keeps the previous root and delivers reloadFailed with the
    // error message.
    runtime.notify_reload_failed("broken QML");
    runtime.engine_mut().flush();
    assert_eq!(prop(&runtime, root, "failures").as_f64(), Some(1.0));
    assert_eq!(prop(&runtime, root, "lastError").to_js_string(), "broken QML");
    assert_eq!(prop(&runtime, qs, "__reloadFailedCount").as_f64(), Some(1.0));
    assert_eq!(
        prop(&runtime, qs, "__lastReloadError").to_js_string(),
        "broken QML"
    );

    // watchFiles is shared with QuickshellSettings and reports explicit sets.
    let (value, explicit) = runtime.watch_files_setting();
    assert!(value && !explicit);
    runtime
        .engine_mut()
        .invoke(root, "setWatch", vec![QmlValue::Bool(false)])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(runtime.watch_files_setting(), (false, true));
    assert!(!runtime.watch_files_enabled());
    runtime
        .engine_mut()
        .invoke(root, "setWatch", vec![QmlValue::Bool(true)])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(runtime.watch_files_setting(), (true, true));
    assert!(runtime.watch_files_enabled());

    // inhibitReloadPopup sets a meaningful flag.
    assert!(!runtime.reload_popup_inhibited());
    runtime
        .engine_mut()
        .invoke(root, "doInhibit", vec![])
        .unwrap();
    runtime.engine_mut().flush();
    assert!(runtime.reload_popup_inhibited());
    assert!(prop(&runtime, qs, "__reloadPopupInhibited").is_truthy());

    // _retire + GC safely destroys an unreferenced object but keeps the root.
    let child = runtime
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            runtime
                .engine()
                .object(*id)
                .and_then(|o| o.id_name.as_deref())
                == Some("tempItem")
        })
        .unwrap();
    runtime
        .engine_mut()
        .invoke(root, "retireChild", vec![])
        .unwrap();
    runtime.engine_mut().flush();
    assert!(runtime.engine().object(child).is_none() || runtime.engine().object(child).is_some_and(|o| o.destroyed));
    assert!(runtime.engine().object(root).is_some_and(|o| !o.destroyed));
}

#[test]
fn standalone_runtime_reload_still_emits_completed_immediately() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime.load_str(SRC).unwrap();
    runtime.engine_mut().flush();
    runtime
        .engine_mut()
        .invoke(root, "doReload", vec![])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(prop(&runtime, root, "reloads").as_f64(), Some(1.0));
}

#[test]
fn programmatic_request_reload_and_transactional_reload_str() {
    let mut config = RuntimeConfig::isolated();
    config.managed_reload = true;
    let mut runtime = Runtime::with_config(config);
    let v1 = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            ShellRoot {
                id: root
                property int version: 1
                property int reloads: 0
                Connections { target: Quickshell; function onReloadCompleted() { root.reloads += 1 } }
            }
            "#,
        )
        .unwrap();
    runtime.request_reload();
    assert!(runtime.take_reload_request());
    let v2 = runtime
        .reload_str(
            r#"
            import QtQuick
            import Quickshell
            ShellRoot {
                id: root
                property int version: 2
                property int reloads: 0
                Connections { target: Quickshell; function onReloadCompleted() { root.reloads += 1 } }
            }
            "#,
        )
        .unwrap();
    assert!(runtime.engine().object(v1).is_none() || runtime.engine().object(v1).is_some_and(|o| o.destroyed));
    runtime.notify_reload_completed();
    runtime.engine_mut().flush();
    assert_eq!(prop(&runtime, v2, "version").as_f64(), Some(2.0));
    assert_eq!(prop(&runtime, v2, "reloads").as_f64(), Some(1.0));

    // Corrupt reload leaves generation 2 alive.
    let bad = runtime.reload_str("import QtQuick\nRectangle { width: 10\n");
    assert!(bad.is_err());
    assert_eq!(runtime.engine().root(), Some(v2));
    runtime.notify_reload_failed("bad source");
    runtime.engine_mut().flush();
    assert_eq!(prop(&runtime, v2, "version").as_f64(), Some(2.0));
}
