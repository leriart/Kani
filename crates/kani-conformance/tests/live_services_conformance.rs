//! Conformance checks for live desktop service signals/methods and dispatch
//! fallback behavior. No live session/system bus is used.

use kani_runtime::{Runtime, RuntimeConfig};
use qml_runtime::{ObjectId, QmlValue};

fn runtime() -> Runtime {
    Runtime::with_config(RuntimeConfig::isolated())
}

#[test]
fn live_service_metadata_exposes_control_signals_and_methods() {
    let runtime = runtime();
    let types = runtime.engine().types();

    for (type_name, methods) in [
        (
            "Notification",
            vec!["dismiss", "expire", "close", "invokeAction", "sendReply", "reply", "invokeReply"],
        ),
        (
            "NotificationServer",
            vec!["start", "notify", "dismiss", "closeNotification", "closeAll", "invokeAction", "sendReply"],
        ),
        (
            "PowerProfiles",
            vec!["holdProfile", "releaseProfile"],
        ),
        (
            "WifiNetwork",
            vec!["connect", "connectWithPsk", "forget"],
        ),
        (
            "Network",
            vec!["connect", "disconnect", "connectWithPsk", "forget"],
        ),
        (
            "BluetoothDevice",
            vec!["connect", "disconnect", "pair", "forget", "cancelPair"],
        ),
        (
            "BluetoothAdapter",
            vec!["setEnabled", "startDiscovery", "stopDiscovery"],
        ),
        (
            "SystemTrayItem",
            vec!["activate", "secondaryActivate", "display"],
        ),
        (
            "AuthFlow",
            vec!["request", "submit", "cancelAuthenticationRequest", "showError", "showInfo"],
        ),
        (
            "PamContext",
            vec!["start", "authenticate", "respond", "cancel", "abort"],
        ),
    ] {
        let meta = types.get(type_name).unwrap_or_else(|| panic!("missing type {type_name}"));
        for method in methods {
            assert!(
                meta.methods.iter().any(|m| m.name == method),
                "{type_name} missing method {method}"
            );
        }
    }

    for (type_name, signals) in [
        (
            "NotificationServer",
            vec!["notification", "actionInvoked", "closed"],
        ),
        (
            "Notification",
            vec!["closed", "expired", "dismissed", "replied"],
        ),
        (
            "MprisPlayer",
            vec!["metadataChanged", "playbackStateChanged", "trackTitleChanged"],
        ),
        (
            "SystemTrayItem",
            vec!["statusChanged", "hasMenuChanged", "ready"],
        ),
        (
            "DBusMenuItem",
            vec!["layoutUpdated"],
        ),
        (
            "PolkitAgent",
            vec![
                "authenticationRequestStarted",
                "flowChanged",
                "isActiveChanged",
                "isRegisteredChanged",
            ],
        ),
        (
            "AuthFlow",
            vec![
                "authenticationFailed",
                "authenticationRequestCancelled",
                "authenticationSucceeded",
                "failedChanged",
                "inputPromptChanged",
                "isCompletedChanged",
                "isSuccessfulChanged",
                "supplementaryMessageChanged",
            ],
        ),
        (
            "PamContext",
            vec![
                "pamMessage",
                "completed",
                "error",
                "messageChanged",
                "responseRequiredChanged",
                "responseVisibleChanged",
            ],
        ),
    ] {
        let meta = types.get(type_name).unwrap_or_else(|| panic!("missing type {type_name}"));
        for signal in signals {
            assert!(
                meta.signals.iter().any(|s| s.name == signal),
                "{type_name} missing signal {signal}"
            );
        }
    }
}

#[test]
fn notification_methods_dispatch_actions_close_and_inline_reply_locally() {
    let mut runtime = runtime();
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Services.Notifications
            QtObject {
                id: root
                property int notificationsSeen: 0
                property string lastAction: ""
                property int closedReason: -1
                property var server: NotificationServer {
                    onNotification: function(n) { root.notificationsSeen += 1; }
                    onActionInvoked: function(id, action) { root.lastAction = action; }
                    onClosed: function(id, reason) { root.closedReason = reason; }
                }
            }
            "#,
        )
        .unwrap();
    let server = match runtime.engine().get_property(root, "server").unwrap() {
        QmlValue::Object(id) => id,
        other => panic!("expected server, got {other:?}"),
    };
    let mut request = std::collections::BTreeMap::new();
    request.insert("appName".into(), QmlValue::String("test".into()));
    request.insert("summary".into(), QmlValue::String("Local".into()));
    request.insert("body".into(), QmlValue::String("Body".into()));
    request.insert("hasInlineReply".into(), QmlValue::Bool(true));
    runtime
        .engine_mut()
        .invoke(server, "notify", vec![QmlValue::Map(request)])
        .unwrap();
    runtime.engine_mut().flush();
    let notifications = runtime
        .engine()
        .get_property(server, "notifications")
        .unwrap()
        .as_array()
        .unwrap()
        .to_vec();
    let notification = match &notifications[0] {
        QmlValue::Object(id) => *id,
        other => panic!("expected notification object, got {other:?}"),
    };
    let notification_id = runtime
        .engine()
        .get_property(notification, "id")
        .unwrap()
        .as_f64()
        .unwrap();
    runtime
        .engine_mut()
        .invoke(
            server,
            "invokeAction",
            vec![
                QmlValue::Number(notification_id),
                QmlValue::String("default".into()),
            ],
        )
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(
        runtime.engine().get_property(root, "lastAction").unwrap().to_js_string(),
        "default"
    );
    runtime
        .engine_mut()
        .invoke(
            server,
            "sendReply",
            vec![
                QmlValue::Number(notification_id),
                QmlValue::String("hello back".into()),
            ],
        )
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(
        runtime.engine().get_property(root, "lastAction").unwrap().to_js_string(),
        "inline-reply"
    );
    runtime
        .engine_mut()
        .invoke(
            notification,
            "sendReply",
            vec![QmlValue::String("local reply".into())],
        )
        .unwrap();
    runtime
        .engine_mut()
        .invoke(notification, "dismiss", vec![])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(
        runtime.engine().get_property(root, "closedReason").unwrap().as_f64(),
        Some(2.0)
    );
}

#[test]
fn live_worker_role_defaults_keep_isolated_runtime_offline() {
    let config = RuntimeConfig::isolated();
    assert!(config.service_bus_address.is_none());
    assert!(config.service_session_bus_address.is_none());
    assert!(config.service_system_bus_address.is_none());
    assert!(!config.polkit_agent_enabled);
    let runtime = Runtime::with_config(config);
    assert!(runtime.take_service_errors().is_empty());
    let _ = ObjectId(0);
}
