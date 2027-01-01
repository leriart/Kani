//! Phase 4 conformance checks for desktop service QML surface parity.

use kani_runtime::Runtime;

fn assert_members(type_name: &str, properties: &[&str], signals: &[&str], methods: &[&str]) {
    let runtime = Runtime::new();
    let types = runtime.engine().types();
    let Some(meta) = types.get(type_name) else {
        panic!("missing service QML type {type_name}");
    };
    for prop in properties {
        assert!(
            meta.properties.iter().any(|p| p.name == *prop),
            "{type_name} missing property {prop}"
        );
    }
    for signal in signals {
        assert!(
            meta.signals.iter().any(|s| s.name == *signal),
            "{type_name} missing signal {signal}"
        );
    }
    for method in methods {
        assert!(
            meta.methods.iter().any(|m| m.name == *method),
            "{type_name} missing method {method}"
        );
    }
}

#[test]
fn service_types_expose_quickshell_properties_signals_and_methods() {
    assert_members(
        "MprisPlayer",
        &[
            "identity",
            "ready",
            "metadata",
            "playbackState",
            "isPlaying",
            "trackArtists",
            "trackAlbumArtist",
            "trackArtUrl",
            "trackTitle",
            "trackId",
            "length",
            "lengthSupported",
            "position",
            "positionSupported",
            "loopState",
            "shuffle",
            "volumeSupported",
            "canControl",
        ],
        &[
            "metadataChanged",
            "playbackStateChanged",
            "trackTitleChanged",
            "playerRemoved",
        ],
        &[
            "play",
            "pause",
            "togglePlaying",
            "next",
            "previous",
            "stop",
            "seek",
            "setPosition",
        ],
    );
    assert_members(
        "Notification",
        &[
            "id",
            "appName",
            "appIcon",
            "summary",
            "body",
            "image",
            "desktopEntry",
            "urgency",
            "actions",
            "expireTimeout",
            "transient",
            "resident",
            "hasInlineReply",
            "inlineReplyPlaceholder",
            "hints",
        ],
        &["closed", "actionsChanged", "hintsChanged"],
        &["dismiss", "expire"],
    );
    assert_members(
        "NotificationServer",
        &[
            "keepOnReload",
            "actionsSupported",
            "inlineReplySupported",
            "capabilities",
            "notifications",
            "trackedNotifications",
        ],
        &["notification", "actionInvoked", "closed"],
        &["start", "notify", "dismiss", "closeAll"],
    );
    assert_members(
        "UPower",
        &["onBattery", "lidIsClosed", "displayDevice", "devices"],
        &["onBatteryChanged"],
        &[],
    );
    assert_members(
        "UPowerDevice",
        &[
            "percentage",
            "state",
            "healthPercentage",
            "healthSupported",
            "iconName",
            "isPresent",
            "timeToEmpty",
            "timeToFull",
        ],
        &["percentageChanged", "stateChanged", "healthPercentageChanged"],
        &[],
    );
    assert_members(
        "PowerProfiles",
        &[
            "profile",
            "hasPerformanceProfile",
            "degradationReason",
            "holds",
        ],
        &["profileChanged", "holdsChanged"],
        &[],
    );
    assert_members(
        "Pipewire",
        &[
            "nodes",
            "links",
            "linkGroups",
            "defaultAudioSink",
            "defaultAudioSource",
            "preferredDefaultAudioSink",
            "preferredDefaultAudioSource",
            "ready",
        ],
        &["defaultAudioSinkChanged", "readyChanged"],
        &["onNodeAdded", "onNodeRemoved", "onLinkAdded"],
    );
    assert_members(
        "PwNode",
        &[
            "id",
            "name",
            "description",
            "type",
            "audio",
            "properties",
            "isSink",
            "isSource",
            "isStream",
            "ready",
        ],
        &["propertiesChanged", "readyChanged"],
        &[],
    );
    assert_members(
        "PwNodeAudio",
        &["volume", "muted", "volumes", "channels"],
        &["mutedChanged", "volumesChanged"],
        &[],
    );
    assert_members(
        "PwLink",
        &["id", "state", "source", "target"],
        &["stateChanged"],
        &[],
    );
    assert_members(
        "SystemTrayItem",
        &[
            "id",
            "title",
            "status",
            "category",
            "icon",
            "tooltipTitle",
            "tooltipDescription",
            "hasMenu",
            "onlyMenu",
            "menu",
        ],
        &["statusChanged", "hasMenuChanged", "ready"],
        &["activate", "secondaryActivate", "display"],
    );
    assert_members(
        "DBusMenuHandle",
        &["menu"],
        &["iconThemePathChanged"],
        &["onLayoutUpdated", "onItemPropertiesUpdated"],
    );
    assert_members(
        "DBusMenuItem",
        &["text", "enabled", "visible", "children"],
        &["layoutUpdated"],
        &["sendOpened", "sendClosed", "sendTriggered", "updateLayout"],
    );
    assert_members(
        "QsMenuOpener",
        &["menu", "children"],
        &["menuChanged", "childrenChanged"],
        &["onMenuDestroyed"],
    );
    assert_members(
        "Bluetooth",
        &["adapters", "devices", "defaultAdapter"],
        &["defaultAdapterChanged"],
        &[],
    );
    assert_members(
        "BluetoothAdapter",
        &["enabled", "discovering", "discoverable", "pairable", "state"],
        &["stateChanged", "enabledChanged"],
        &[],
    );
    assert_members(
        "BluetoothDevice",
        &[
            "address",
            "name",
            "alias",
            "paired",
            "trusted",
            "connected",
            "battery",
            "batteryAvailable",
            "state",
        ],
        &["connectedChanged", "stateChanged", "batteryChanged"],
        &["connect", "disconnect", "pair", "forget", "cancelPair"],
    );
    assert_members(
        "Networking",
        &[
            "wifiEnabled",
            "wifiHardwareEnabled",
            "connectivity",
            "devices",
            "backend",
            "canCheckConnectivity",
            "connectivityCheckEnabled",
        ],
        &["connectivityChanged", "wifiEnabledChanged"],
        &["checkConnectivity"],
    );
    assert_members(
        "NetworkDevice",
        &["name", "address", "type", "state", "connected", "networks"],
        &["connectedChanged", "stateChanged"],
        &["disconnect"],
    );
    assert_members(
        "WifiNetwork",
        &["security", "signalStrength"],
        &["securityChanged", "requestConnectWithPsk"],
        &["connectWithPsk"],
    );
    assert_members(
        "Greetd",
        &["available", "state", "user"],
        &[
            "authMessage",
            "authFailure",
            "readyToLaunch",
            "launched",
            "stateChanged",
            "userChanged",
        ],
        &["createSession", "cancelSession", "respond", "launch"],
    );
    assert_members("GreetdState", &[], &[], &["toString"]);
}

#[test]
fn greetd_state_enum_values_match_quickshell() {
    let runtime = Runtime::new();
    let value = runtime
        .engine()
        .global_value("GreetdState")
        .expect("GreetdState enum registered");
    let map = match value {
        qml_runtime::QmlValue::Map(map) => map,
        other => panic!("expected enum map, got {other:?}"),
    };
    for (name, expected) in [
        ("Inactive", 0.0),
        ("Authenticating", 1.0),
        ("ReadyToLaunch", 2.0),
        ("Launching", 3.0),
        ("Launched", 4.0),
    ] {
        assert_eq!(map.get(name), Some(&qml_runtime::QmlValue::Number(expected)));
    }
}
