//! Quickshell.Services.*, Networking, Bluetooth, Wayland, DBusMenu and
//! Quickshell.Widgets type stubs plus injectable headless singletons.
//!
//! Defaults are empty models (`{ values: [] }`) and null devices; no real
//! D-Bus, BlueZ, NetworkManager, PipeWire, Polkit, PAM or audio access is
//! performed. Methods are safe no-ops or update the in-memory properties.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kani_shell::services::pipewire_client::{PipeWireClient, PipeWireRequest, PipeWireSnapshot};
use kani_shell::services::{
    BluetoothSnapshot, CavaProcess, FallbackSource, GreetdEvent, GreetdSession, GreetdState,
    LiveCommand, LiveNotificationServer, LivePamSession, LivePolkitAgent, LiveWorkerHandle,
    MemoryGreetdTransport, NetworkSnapshot, NotificationEventInfo, ServiceEvent, TraySnapshot,
    UPowerSnapshot,
};
use qml_runtime::{Engine, ObjectId, QmlValue};
use qml_syntax::PropertyKind;

use crate::state::SharedState;
use crate::types::{add_prop, install_enum, mutate_type};

fn empty_model() -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert("values".into(), QmlValue::Array(Vec::new()));
    map.insert("count".into(), QmlValue::Number(0.0));
    QmlValue::Map(map)
}

fn model_with(values: Vec<QmlValue>) -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert("count".into(), QmlValue::Number(values.len() as f64));
    map.insert("values".into(), QmlValue::Array(values));
    QmlValue::Map(map)
}

fn add_props(
    engine: &mut Engine,
    name: &str,
    props: &[(&str, PropertyKind, QmlValue)],
) {
    mutate_type(engine, name, |meta| {
        for (prop, kind, default) in props {
            add_prop(meta, prop, *kind, default.clone(), false);
        }
    });
}

fn add_methods(engine: &mut Engine, name: &str, methods: &[&str]) {
    mutate_type(engine, name, |meta| {
        for method in methods {
            if !meta.methods.iter().any(|m| m.name == *method) {
                meta.methods.push(qml_runtime::MethodMeta {
                    name: (*method).into(),
                    params: vec![],
                    description: String::new(),
                });
            }
        }
    });
}

fn s(text: &str) -> QmlValue {
    QmlValue::String(text.to_string())
}
fn b(value: bool) -> QmlValue {
    QmlValue::Bool(value)
}
fn n(value: f64) -> QmlValue {
    QmlValue::Number(value)
}
fn l() -> QmlValue {
    QmlValue::Array(Vec::new())
}

pub fn install_service_types(engine: &mut Engine) {
    register_desktop_entries(engine);
    register_mpris(engine);
    register_notifications(engine);
    register_upower(engine);
    register_pipewire(engine);
    register_systemtray(engine);
    register_bluetooth(engine);
    register_networking(engine);
    register_polkit_pam(engine);
    register_clipboard(engine);
    register_dbusmenu(engine);
    register_greetd(engine);
    register_wayland_and_widgets(engine);
    register_service_conformance_extras(engine);
}

fn ensure_prop(
    engine: &mut Engine,
    type_name: &str,
    prop: &str,
    kind: PropertyKind,
    default: QmlValue,
) {
    mutate_type(engine, type_name, |meta| {
        if meta.property(prop).is_none() {
            add_prop(meta, prop, kind, default, false);
        }
    });
}

fn ensure_signals(engine: &mut Engine, type_name: &str, names: &[&str]) {
    mutate_type(engine, type_name, |meta| {
        for name in names {
            if !meta.signals.iter().any(|s| s.name == *name) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: (*name).into(),
                    params: vec![],
                });
            }
        }
    });
}

fn ensure_methods_present(engine: &mut Engine, type_name: &str, names: &[&str]) {
    add_methods(engine, type_name, names);
}

fn register_service_conformance_extras(engine: &mut Engine) {
    // MPRIS
    for (prop, kind, default) in [
        ("fullscreen", PropertyKind::Bool, b(false)),
        ("maxRate", PropertyKind::Real, n(1.0)),
        ("minRate", PropertyKind::Real, n(1.0)),
        ("supportedMimeTypes", PropertyKind::List, l()),
        ("supportedUriSchemes", PropertyKind::List, l()),
    ] {
        ensure_prop(engine, "MprisPlayer", prop, kind, default);
    }
    ensure_signals(
        engine,
        "MprisPlayer",
        &[
            "canControlChanged",
            "canGoNextChanged",
            "canGoPreviousChanged",
            "canPauseChanged",
            "canPlayChanged",
            "canQuitChanged",
            "canRaiseChanged",
            "canSeekChanged",
            "canSetFullscreenChanged",
            "canTogglePlayingChanged",
            "desktopEntryChanged",
            "fullscreenChanged",
            "identityChanged",
            "isPlayingChanged",
            "lengthChanged",
            "lengthSupportedChanged",
            "loopStateChanged",
            "loopSupportedChanged",
            "maxRateChanged",
            "metadataChanged",
            "minRateChanged",
            "playbackStateChanged",
            "positionChanged",
            "positionSupportedChanged",
            "postTrackChanged",
            "rateChanged",
            "ready",
            "shuffleChanged",
            "shuffleSupportedChanged",
            "supportedMimeTypesChanged",
            "supportedUriSchemesChanged",
            "trackAlbumArtistChanged",
            "trackAlbumChanged",
            "trackArtUrlChanged",
            "trackArtistChanged",
            "trackChanged",
            "trackTitleChanged",
            "uniqueIdChanged",
            "volumeChanged",
            "volumeSupportedChanged",
        ],
    );
    ensure_methods_present(
        engine,
        "MprisPlayer",
        &[
            "quit",
            "raise",
            "onExportedPositionChanged",
            "onGetAllFinished",
        ],
    );

    // Notifications
    ensure_signals(
        engine,
        "Notification",
        &[
            "actionsChanged",
            "appIconChanged",
            "appNameChanged",
            "bodyChanged",
            "desktopEntryChanged",
            "expireTimeoutChanged",
            "hasActionIconsChanged",
            "hasInlineReplyChanged",
            "hintsChanged",
            "imageChanged",
            "inlineReplyPlaceholderChanged",
            "residentChanged",
            "summaryChanged",
            "trackedChanged",
            "transientChanged",
            "urgencyChanged",
        ],
    );
    ensure_signals(engine, "NotificationAction", &["textChanged"]);
    ensure_signals(
        engine,
        "NotificationServer",
        &[
            "actionIconsSupportedChanged",
            "actionsSupportedChanged",
            "bodyHyperlinksSupportedChanged",
            "bodyImagesSupportedChanged",
            "bodyMarkupSupportedChanged",
            "bodySupportedChanged",
            "extraHintsChanged",
            "imageSupportedChanged",
            "inlineReplySupportedChanged",
            "keepOnReloadChanged",
            "persistenceSupportedChanged",
            "trackedNotificationsChanged",
        ],
    );
    ensure_methods_present(engine, "NotificationUrgency", &["toString"]);
    ensure_methods_present(engine, "NotificationCloseReason", &["toString"]);

    // UPower / PowerProfiles
    ensure_signals(engine, "UPower", &["onBatteryChanged"]);
    ensure_signals(
        engine,
        "UPowerDevice",
        &[
            "changeRateChanged",
            "energyCapacityChanged",
            "energyChanged",
            "healthPercentageChanged",
            "healthSupportedChanged",
            "iconNameChanged",
            "isLaptopBatteryChanged",
            "isPresentChanged",
            "modelChanged",
            "nativePathChanged",
            "percentageChanged",
            "powerSupplyChanged",
            "readyChanged",
            "stateChanged",
            "timeToEmptyChanged",
            "timeToFullChanged",
            "typeChanged",
        ],
    );
    ensure_methods_present(engine, "UPowerDevice", &["onGetAllFinished"]);
    ensure_prop(
        engine,
        "powerProfileHold",
        "applicationId",
        PropertyKind::String,
        s(""),
    );
    ensure_prop(engine, "powerProfileHold", "profile", PropertyKind::Var, QmlValue::Null);
    for enum_name in [
        "UPowerDeviceState",
        "UPowerDeviceType",
        "PowerProfile",
        "PerformanceDegradationReason",
    ] {
        ensure_methods_present(engine, enum_name, &["toString"]);
    }

    // Pipewire
    ensure_prop(engine, "Pipewire", "ready", PropertyKind::Bool, b(false));
    ensure_signals(
        engine,
        "Pipewire",
        &[
            "defaultAudioSinkChanged",
            "defaultAudioSourceChanged",
            "defaultConfiguredAudioSinkChanged",
            "defaultConfiguredAudioSourceChanged",
            "readyChanged",
        ],
    );
    ensure_methods_present(
        engine,
        "Pipewire",
        &[
            "onNodeAdded",
            "onNodeRemoved",
            "onLinkAdded",
            "onLinkRemoved",
            "onLinkGroupAdded",
            "onLinkGroupRemoved",
        ],
    );
    ensure_signals(engine, "PwNode", &["propertiesChanged", "readyChanged"]);
    ensure_signals(
        engine,
        "PwNodeAudio",
        &["mutedChanged", "channelsChanged", "volumesChanged"],
    );
    ensure_signals(engine, "PwLink", &["stateChanged"]);
    ensure_signals(engine, "PwLinkGroup", &["stateChanged"]);
    add_props(
        engine,
        "PwAudioChannel",
        &[("toString", PropertyKind::Var, QmlValue::Undefined)],
    );
    ensure_methods_present(engine, "PwAudioChannel", &["toString"]);
    for (name, props) in [
        (
            "PwNodeLinkTracker",
            vec![
                ("linkGroups", PropertyKind::List, l()),
                ("node", PropertyKind::Var, QmlValue::Null),
            ],
        ),
        (
            "PwNodePeakMonitor",
            vec![
                ("channels", PropertyKind::List, l()),
                ("enabled", PropertyKind::Bool, b(false)),
                ("node", PropertyKind::Var, QmlValue::Null),
                ("peak", PropertyKind::Real, n(0.0)),
                ("peaks", PropertyKind::List, l()),
            ],
        ),
    ] {
        mutate_type(engine, name, |meta| {
            for (prop, kind, default) in &props {
                add_prop(meta, prop, *kind, default.clone(), false);
            }
        });
    }
    ensure_signals(
        engine,
        "PwNodeLinkTracker",
        &["linkGroupsChanged", "nodeChanged"],
    );
    ensure_methods_present(
        engine,
        "PwNodeLinkTracker",
        &["onLinkGroupDestroyed", "onNodeDestroyed"],
    );
    ensure_signals(
        engine,
        "PwNodePeakMonitor",
        &[
            "channelsChanged",
            "enabledChanged",
            "nodeChanged",
            "peakChanged",
            "peaksChanged",
        ],
    );
    ensure_methods_present(engine, "PwNodePeakMonitor", &["onNodeDestroyed"]);
    ensure_signals(engine, "PwObjectTracker", &["objectsChanged"]);
    ensure_methods_present(engine, "PwObjectTracker", &["objectDestroyed"]);
    for enum_name in [
        "PwNodeType",
        "PwLinkState",
        "PwAudioChannel",
    ] {
        ensure_methods_present(engine, enum_name, &["toString"]);
    }

    // SystemTray
    ensure_methods_present(
        engine,
        "SystemTray",
        &["onItemRegistered", "onItemUnregistered"],
    );
    ensure_signals(
        engine,
        "SystemTrayItem",
        &[
            "categoryChanged",
            "hasMenuChanged",
            "iconChanged",
            "idChanged",
            "onlyMenuChanged",
            "ready",
            "statusChanged",
            "titleChanged",
            "tooltipDescriptionChanged",
            "tooltipTitleChanged",
        ],
    );
    ensure_methods_present(
        engine,
        "SystemTrayItem",
        &["display", "onGetAllFailed", "onGetAllFinished"],
    );

    // Bluetooth
    ensure_signals(engine, "Bluetooth", &["defaultAdapterChanged"]);
    ensure_signals(
        engine,
        "BluetoothAdapter",
        &[
            "discoverableChanged",
            "discoverableTimeoutChanged",
            "discoveringChanged",
            "enabledChanged",
            "nameChanged",
            "pairableChanged",
            "pairableTimeoutChanged",
            "stateChanged",
        ],
    );
    ensure_signals(
        engine,
        "BluetoothDevice",
        &[
            "adapterChanged",
            "addressChanged",
            "batteryAvailableChanged",
            "batteryChanged",
            "blockedChanged",
            "bondedChanged",
            "connectedChanged",
            "deviceNameChanged",
            "iconChanged",
            "nameChanged",
            "pairedChanged",
            "pairingChanged",
            "stateChanged",
            "trustedChanged",
            "wakeAllowedChanged",
        ],
    );
    ensure_methods_present(engine, "BluetoothDevice", &["cancelPair"]);
    for enum_name in [
        "BluetoothAdapterState",
        "BluetoothDeviceState",
    ] {
        ensure_methods_present(engine, enum_name, &["toString"]);
    }

    // Networking
    for name in ["Networking", "NetworkManager"] {
        ensure_prop(
            engine,
            name,
            "canCheckConnectivity",
            PropertyKind::Bool,
            b(true),
        );
        ensure_prop(
            engine,
            name,
            "connectivityCheckEnabled",
            PropertyKind::Bool,
            b(true),
        );
        ensure_signals(
            engine,
            name,
            &[
                "canCheckConnectivityChanged",
                "connectivityChanged",
                "connectivityCheckEnabledChanged",
                "wifiEnabledChanged",
                "wifiHardwareEnabledChanged",
            ],
        );
        ensure_methods_present(engine, name, &["checkConnectivity"]);
    }
    ensure_signals(
        engine,
        "Network",
        &[
            "connectedChanged",
            "connectionFailed",
            "knownChanged",
            "nameChanged",
            "nmSettingsChanged",
            "requestConnect",
            "requestDisconnect",
            "requestForget",
            "stateChanged",
            "stateChangingChanged",
        ],
    );
    ensure_signals(
        engine,
        "NetworkDevice",
        &[
            "addressChanged",
            "autoconnectChanged",
            "connectedChanged",
            "nameChanged",
            "nmManagedChanged",
            "requestDisconnect",
            "requestSetNmManaged",
            "stateChanged",
        ],
    );
    ensure_signals(engine, "WifiDevice", &["modeChanged"]);
    ensure_signals(
        engine,
        "WifiNetwork",
        &[
            "requestConnectWithPsk",
            "securityChanged",
            "signalStrengthChanged",
        ],
    );
    ensure_methods_present(engine, "WifiNetwork", &["connect", "connectWithPsk", "forget"]);
    ensure_signals(
        engine,
        "WiredDevice",
        &["hasLinkChanged", "linkSpeedChanged", "networkChanged"],
    );
    for enum_name in [
        "DeviceType",
        "WifiSecurityType",
        "NetworkBackendType",
        "NetworkConnectivity",
        "ConnectionState",
        "ConnectionFailReason",
        "WifiDeviceMode",
    ] {
        ensure_methods_present(engine, enum_name, &["toString"]);
    }

    // Polkit / PAM
    ensure_prop(engine, "PolkitAgent", "flow", PropertyKind::Var, QmlValue::Null);
    ensure_prop(engine, "PolkitAgent", "isActive", PropertyKind::Bool, b(false));
    ensure_prop(engine, "PolkitAgent", "path", PropertyKind::String, s(""));
    ensure_signals(
        engine,
        "PolkitAgent",
        &[
            "authenticationRequestStarted",
            "flowChanged",
            "isActiveChanged",
            "isRegisteredChanged",
        ],
    );
    ensure_signals(
        engine,
        "AuthFlow",
        &[
            "authenticationFailed",
            "authenticationRequestCancelled",
            "authenticationSucceeded",
            "failedChanged",
            "inputPromptChanged",
            "isCancelledChanged",
            "isCompletedChanged",
            "isResponseRequiredChanged",
            "isSuccessfulChanged",
            "responseVisibleChanged",
            "selectedIdentityChanged",
            "supplementaryIsErrorChanged",
            "supplementaryMessageChanged",
        ],
    );
    ensure_methods_present(
        engine,
        "AuthFlow",
        &["completed", "request", "showError", "showInfo"],
    );
    for (prop, kind, default) in [
        ("config", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
        ("configDirectory", PropertyKind::String, s("")),
        ("message", PropertyKind::String, s("")),
        ("messageIsError", PropertyKind::Bool, b(false)),
        ("responseRequired", PropertyKind::Bool, b(false)),
        ("responseVisible", PropertyKind::Bool, b(false)),
    ] {
        ensure_prop(engine, "PamContext", prop, kind, default);
    }
    ensure_signals(
        engine,
        "PamContext",
        &[
            "activeChanged",
            "configChanged",
            "configDirectoryChanged",
            "messageChanged",
            "messageIsErrorChanged",
            "pamMessage",
            "responseRequiredChanged",
            "responseVisibleChanged",
            "userChanged",
        ],
    );
    ensure_methods_present(
        engine,
        "PamContext",
        &["abort", "onCompleted", "onError", "onMessage"],
    );
    for enum_name in ["PamError", "PamResult"] {
        ensure_methods_present(engine, enum_name, &["toString"]);
    }

    // DBusMenu / QsMenu
    ensure_prop(
        engine,
        "DBusMenuHandle",
        "iconThemePath",
        PropertyKind::String,
        s(""),
    );
    ensure_signals(engine, "DBusMenuHandle", &["iconThemePathChanged"]);
    ensure_methods_present(
        engine,
        "DBusMenuHandle",
        &["onItemPropertiesUpdated", "onLayoutUpdated"],
    );
    ensure_prop(
        engine,
        "DBusMenuItem",
        "menuHandle",
        PropertyKind::Var,
        QmlValue::Null,
    );
    ensure_signals(engine, "DBusMenuItem", &["layoutUpdated"]);
    ensure_methods_present(engine, "DBusMenuItem", &["sendOpened", "sendClosed"]);
    add_props(
        engine,
        "QsMenuAnchor",
        &[
            ("anchor", PropertyKind::Var, QmlValue::Undefined),
            ("menu", PropertyKind::Var, QmlValue::Null),
            ("visible", PropertyKind::Var, QmlValue::Undefined),
        ],
    );
    ensure_signals(
        engine,
        "QsMenuAnchor",
        &["closed", "menuChanged", "opened", "visibleChanged"],
    );
    ensure_methods_present(
        engine,
        "QsMenuAnchor",
        &[
            "close",
            "open",
            "onMenuChanged",
            "onMenuDestroyed",
            "updateAnchor",
        ],
    );
    add_props(
        engine,
        "QsMenuHandle",
        &[("menu", PropertyKind::Var, QmlValue::Null)],
    );
    ensure_signals(engine, "QsMenuHandle", &["menuChanged"]);
    ensure_signals(engine, "QsMenuOpener", &["childrenChanged", "menuChanged"]);
    ensure_methods_present(engine, "QsMenuOpener", &["onMenuDestroyed"]);
    ensure_methods_present(engine, "QsMenuEntry", &["display"]);
    ensure_methods_present(engine, "QsMenuButtonType", &["toString"]);
}

fn register_greetd(engine: &mut Engine) {
    add_props(
        engine,
        "Greetd",
        &[
            ("available", PropertyKind::Bool, b(false)),
            ("state", PropertyKind::Int, n(0.0)),
            ("user", PropertyKind::String, s("")),
        ],
    );
    add_methods(
        engine,
        "Greetd",
        &["createSession", "cancelSession", "respond", "launch"],
    );
    mutate_type(engine, "Greetd", |meta| {
        for (name, params) in [
            (
                "authMessage",
                vec![
                    "message".into(),
                    "error".into(),
                    "responseRequired".into(),
                    "echoResponse".into(),
                ],
            ),
            ("authFailure", vec!["message".into()]),
            ("readyToLaunch", vec![]),
            ("launched", vec![]),
            ("error", vec!["error".into()]),
            ("stateChanged", vec![]),
            ("userChanged", vec![]),
        ] {
            if !meta.signals.iter().any(|s| s.name == name) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: name.into(),
                    params,
                });
            }
        }
    });
    install_enum(
        engine,
        "GreetdState",
        &[
            ("Inactive", 0.0),
            ("Authenticating", 1.0),
            ("ReadyToLaunch", 2.0),
            ("Launching", 3.0),
            ("Launched", 4.0),
        ],
    );
    mutate_type(engine, "GreetdState", |meta| {
        if !meta.methods.iter().any(|m| m.name == "toString") {
            meta.methods.push(qml_runtime::MethodMeta {
                name: "toString".into(),
                params: vec!["value".into()],
                description: String::new(),
            });
        }
    });
}

fn register_desktop_entries(engine: &mut Engine) {
    add_props(
        engine,
        "DesktopEntries",
        &[
            ("applications", PropertyKind::Var, empty_model()),
            ("all", PropertyKind::Var, empty_model()),
        ],
    );
    add_methods(
        engine,
        "DesktopEntries",
        &["byId", "heuristicLookup", "reload", "lookup", "launch"],
    );
    add_props(
        engine,
        "DesktopEntry",
        &[
            ("id", PropertyKind::String, s("")),
            ("name", PropertyKind::String, s("")),
            ("genericName", PropertyKind::String, s("")),
            ("comment", PropertyKind::String, s("")),
            ("icon", PropertyKind::String, s("")),
            ("exec", PropertyKind::String, s("")),
            ("workingDirectory", PropertyKind::String, s("")),
            ("categories", PropertyKind::List, l()),
            ("keywords", PropertyKind::List, l()),
            ("actions", PropertyKind::List, l()),
            ("terminal", PropertyKind::Bool, b(false)),
            ("noDisplay", PropertyKind::Bool, b(false)),
            ("hidden", PropertyKind::Bool, b(false)),
            ("filePath", PropertyKind::String, s("")),
        ],
    );
    add_props(
        engine,
        "DesktopAction",
        &[
            ("id", PropertyKind::String, s("")),
            ("name", PropertyKind::String, s("")),
            ("exec", PropertyKind::String, s("")),
            ("icon", PropertyKind::String, s("")),
        ],
    );
    add_props(
        engine,
        "DesktopEntriesService",
        &[("applications", PropertyKind::Var, empty_model())],
    );
}

fn register_mpris(engine: &mut Engine) {
    add_props(
        engine,
        "Mpris",
        &[
            ("players", PropertyKind::Var, empty_model()),
            ("activePlayer", PropertyKind::Var, QmlValue::Null),
        ],
    );
    add_props(
        engine,
        "MprisPlayer",
        &[
            ("identity", PropertyKind::String, s("")),
            ("ready", PropertyKind::Bool, b(false)),
            ("metadata", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("rate", PropertyKind::Real, n(1.0)),
            ("volumeSupported", PropertyKind::Bool, b(false)),
            ("trackArtists", PropertyKind::String, s("")),
            ("trackAlbumArtist", PropertyKind::String, s("")),
            ("uniqueId", PropertyKind::Int, n(0.0)),
            ("canQuit", PropertyKind::Bool, b(false)),
            ("canRaise", PropertyKind::Bool, b(false)),
            ("canSetFullscreen", PropertyKind::Bool, b(false)),
            ("desktopEntry", PropertyKind::String, s("")),
            ("dbusName", PropertyKind::String, s("")),
            ("busName", PropertyKind::String, s("")),
            ("playbackState", PropertyKind::Int, n(0.0)),
            ("playbackStatus", PropertyKind::Int, n(0.0)),
            ("isPlaying", PropertyKind::Bool, b(false)),
            ("canTogglePlaying", PropertyKind::Bool, b(false)),
            ("canPlay", PropertyKind::Bool, b(false)),
            ("canPause", PropertyKind::Bool, b(false)),
            ("canGoNext", PropertyKind::Bool, b(false)),
            ("canGoPrevious", PropertyKind::Bool, b(false)),
            ("canSeek", PropertyKind::Bool, b(false)),
            ("canControl", PropertyKind::Bool, b(false)),
            ("trackTitle", PropertyKind::String, s("")),
            ("trackArtist", PropertyKind::String, s("")),
            ("trackAlbum", PropertyKind::String, s("")),
            ("trackArtUrl", PropertyKind::String, s("")),
            ("trackId", PropertyKind::String, s("")),
            ("length", PropertyKind::Real, n(0.0)),
            ("lengthSupported", PropertyKind::Bool, b(false)),
            ("position", PropertyKind::Real, n(0.0)),
            ("positionSupported", PropertyKind::Bool, b(false)),
            ("seekable", PropertyKind::Bool, b(false)),
            ("loopState", PropertyKind::Int, n(0.0)),
            ("loopSupported", PropertyKind::Bool, b(false)),
            ("shuffle", PropertyKind::Bool, b(false)),
            ("shuffleSupported", PropertyKind::Bool, b(false)),
            ("volume", PropertyKind::Real, n(1.0)),
            ("hasVideo", PropertyKind::Bool, b(false)),
        ],
    );
    add_methods(
        engine,
        "MprisPlayer",
        &[
            "play",
            "pause",
            "togglePlaying",
            "playPause",
            "next",
            "previous",
            "stop",
            "seek",
            "setPosition",
        ],
    );
    mutate_type(engine, "MprisPlayer", |meta| {
        for signal in [
            ("metadataChanged", vec![]),
            ("trackTitleChanged", vec![]),
            ("playbackStateChanged", vec![]),
            ("playerRemoved", vec![]),
        ] {
            if !meta.signals.iter().any(|s| s.name == signal.0) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.0.into(),
                    params: signal.1.clone(),
                });
            }
        }
    });
    install_enum(
        engine,
        "MprisPlaybackState",
        &[("Stopped", 0.0), ("Playing", 1.0), ("Paused", 2.0)],
    );
    install_enum(
        engine,
        "MprisLoopState",
        &[("None", 0.0), ("Track", 1.0), ("Playlist", 2.0)],
    );
}

fn register_notifications(engine: &mut Engine) {
    add_props(
        engine,
        "NotificationServer",
        &[
            ("keepOnReload", PropertyKind::Bool, b(true)),
            ("persistenceSupported", PropertyKind::Bool, b(false)),
            ("bodySupported", PropertyKind::Bool, b(true)),
            ("bodyMarkupSupported", PropertyKind::Bool, b(false)),
            ("bodyHyperlinksSupported", PropertyKind::Bool, b(false)),
            ("bodyImagesSupported", PropertyKind::Bool, b(false)),
            ("actionsSupported", PropertyKind::Bool, b(false)),
            ("actionIconsSupported", PropertyKind::Bool, b(false)),
            ("imageSupported", PropertyKind::Bool, b(false)),
            ("inlineReplySupported", PropertyKind::Bool, b(false)),
            ("extraHints", PropertyKind::List, l()),
            ("capabilities", PropertyKind::List, l()),
            ("notifications", PropertyKind::List, l()),
            ("trackedNotifications", PropertyKind::Var, empty_model()),
        ],
    );
    add_methods(
        engine,
        "NotificationServer",
        &[
            "start",
            "closeNotification",
            "closeAll",
            "notify",
            "dismiss",
            "invokeAction",
            "sendReply",
        ],
    );
    mutate_type(engine, "NotificationServer", |meta| {
        for signal in [
            ("notification", vec!["notification".into()]),
            ("closed", vec!["reason".into()]),
            ("actionInvoked", vec!["id".into(), "action".into()]),
        ] {
            if !meta.signals.iter().any(|s| s.name == signal.0) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.0.into(),
                    params: signal.1.clone(),
                });
            }
        }
    });
    add_props(
        engine,
        "Notification",
        &[
            ("id", PropertyKind::Int, n(0.0)),
            ("appName", PropertyKind::String, s("")),
            ("appIcon", PropertyKind::String, s("")),
            ("summary", PropertyKind::String, s("")),
            ("body", PropertyKind::String, s("")),
            ("image", PropertyKind::String, s("")),
            ("desktopEntry", PropertyKind::String, s("")),
            ("urgency", PropertyKind::Int, n(1.0)),
            ("actions", PropertyKind::List, l()),
            ("expireTimeout", PropertyKind::Int, n(5000.0)),
            ("tracked", PropertyKind::Bool, b(false)),
            ("lastGeneration", PropertyKind::Bool, b(false)),
            ("transient", PropertyKind::Bool, b(false)),
            ("resident", PropertyKind::Bool, b(false)),
            ("hasActionIcons", PropertyKind::Bool, b(false)),
            ("hasInlineReply", PropertyKind::Bool, b(false)),
            ("inlineReplyPlaceholder", PropertyKind::String, s("")),
            ("hints", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
        ],
    );
    add_methods(
        engine,
        "Notification",
        &[
            "dismiss",
            "expire",
            "close",
            "invokeAction",
            "sendReply",
            "reply",
            "invokeReply",
        ],
    );
    mutate_type(engine, "Notification", |meta| {
        for signal in ["closed", "expired", "dismissed", "replied"] {
            if !meta.signals.iter().any(|s| s.name == signal) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.into(),
                    params: if signal == "closed" {
                        vec!["reason".into()]
                    } else if signal == "replied" {
                        vec!["text".into()]
                    } else {
                        vec![]
                    },
                });
            }
        }
    });
    add_props(
        engine,
        "NotificationAction",
        &[
            ("identifier", PropertyKind::String, s("")),
            ("id", PropertyKind::String, s("")),
            ("text", PropertyKind::String, s("")),
            ("label", PropertyKind::String, s("")),
        ],
    );
    add_methods(engine, "NotificationAction", &["invoke", "trigger"]);
    for name in [
        "NotificationServerCore",
        "NotificationUpdates",
        "NotificationChanged",
        "NotificationBase",
    ] {
        add_props(
            engine,
            name,
            &[
                ("notifications", PropertyKind::List, l()),
                ("notification", PropertyKind::Var, QmlValue::Undefined),
                ("changed", PropertyKind::Var, QmlValue::Undefined),
            ],
        );
    }
    install_enum(
        engine,
        "NotificationUrgency",
        &[("Low", 0.0), ("Normal", 1.0), ("Critical", 2.0)],
    );
    install_enum(
        engine,
        "NotificationCloseReason",
        &[
            ("Expired", 1.0),
            ("Dismissed", 2.0),
            ("CloseRequested", 3.0),
            ("ClosedByCall", 3.0),
            ("Undefined", 4.0),
        ],
    );
}

fn register_upower(engine: &mut Engine) {
    add_props(
        engine,
        "UPower",
        &[
            ("onBattery", PropertyKind::Bool, b(false)),
            ("lidIsClosed", PropertyKind::Bool, b(false)),
            ("displayDevice", PropertyKind::Var, QmlValue::Null),
            ("devices", PropertyKind::Var, empty_model()),
            ("percentage", PropertyKind::Real, n(0.0)),
            ("charging", PropertyKind::Bool, b(false)),
        ],
    );
    add_props(
        engine,
        "UPowerDevice",
        &[
            ("path", PropertyKind::String, s("")),
            ("model", PropertyKind::String, s("")),
            ("nativePath", PropertyKind::String, s("")),
            ("name", PropertyKind::String, s("")),
            ("percentage", PropertyKind::Real, n(0.0)),
            ("state", PropertyKind::Int, n(0.0)),
            ("type", PropertyKind::Int, n(0.0)),
            ("isPresent", PropertyKind::Bool, b(false)),
            ("ready", PropertyKind::Bool, b(false)),
            ("timeToEmpty", PropertyKind::Int, n(0.0)),
            ("timeToFull", PropertyKind::Int, n(0.0)),
            ("energy", PropertyKind::Real, n(0.0)),
            ("energyFull", PropertyKind::Real, n(0.0)),
            ("energyRate", PropertyKind::Real, n(0.0)),
            ("capacity", PropertyKind::Real, n(0.0)),
            ("iconName", PropertyKind::String, s("battery-missing-symbolic")),
            ("powerSupply", PropertyKind::Bool, b(false)),
            ("energyCapacity", PropertyKind::Real, n(0.0)),
            ("changeRate", PropertyKind::Real, n(0.0)),
            ("healthPercentage", PropertyKind::Real, n(0.0)),
            ("healthSupported", PropertyKind::Bool, b(false)),
            ("isLaptopBattery", PropertyKind::Bool, b(false)),
        ],
    );
    add_props(
        engine,
        "UPowerCore",
        &[("devices", PropertyKind::Var, empty_model())],
    );
    add_props(
        engine,
        "PowerProfiles",
        &[
            ("degradationReason", PropertyKind::String, s("")),
            ("hasPerformanceProfile", PropertyKind::Bool, b(false)),
            ("holds", PropertyKind::List, l()),
            ("profile", PropertyKind::Int, n(1.0)),
        ],
    );
    mutate_type(engine, "PowerProfiles", |meta| {
        for signal in [
            "degradationReasonChanged",
            "hasPerformanceProfileChanged",
            "holdsChanged",
            "profileChanged",
        ] {
            if !meta.signals.iter().any(|s| s.name == signal) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.into(),
                    params: vec![],
                });
            }
        }
    });
    install_enum(
        engine,
        "UPowerDeviceState",
        &[
            ("Unknown", 0.0),
            ("Charging", 1.0),
            ("Discharging", 2.0),
            ("Empty", 3.0),
            ("FullyCharged", 4.0),
            ("PendingCharge", 5.0),
            ("PendingDischarge", 6.0),
        ],
    );
    install_enum(
        engine,
        "UPowerDeviceType",
        &[
            ("Unknown", 0.0),
            ("LinePower", 1.0),
            ("Battery", 2.0),
            ("Ups", 3.0),
            ("Monitor", 4.0),
            ("Mouse", 5.0),
            ("Keyboard", 6.0),
            ("Pda", 7.0),
            ("Phone", 8.0),
            ("MediaPlayer", 9.0),
            ("Tablet", 10.0),
            ("Computer", 11.0),
            ("GamingInput", 12.0),
            ("Pen", 13.0),
            ("Touchpad", 14.0),
            ("Touchscreen", 15.0),
            ("Modem", 15.0),
            ("Network", 16.0),
            ("Headset", 17.0),
            ("Speakers", 18.0),
            ("Headphones", 19.0),
            ("Video", 20.0),
            ("OtherAudio", 21.0),
            ("RemoteControl", 22.0),
            ("Printer", 23.0),
            ("Scanner", 24.0),
            ("Camera", 25.0),
            ("Wearable", 26.0),
            ("Toy", 27.0),
            ("BluetoothGeneric", 28.0),
            ("Display", 17.0),
        ],
    );
}

fn register_pipewire(engine: &mut Engine) {
    add_props(
        engine,
        "Pipewire",
        &[
            ("nodes", PropertyKind::Var, empty_model()),
            ("linkGroups", PropertyKind::Var, empty_model()),
            ("links", PropertyKind::Var, empty_model()),
            ("defaultAudioSink", PropertyKind::Var, QmlValue::Null),
            ("defaultAudioSource", PropertyKind::Var, QmlValue::Null),
            ("preferredDefaultAudioSink", PropertyKind::Var, QmlValue::Null),
            ("preferredDefaultAudioSource", PropertyKind::Var, QmlValue::Null),
            ("maxVolume", PropertyKind::Real, n(1.5)),
        ],
    );
    add_methods(engine, "Pipewire", &["setVolume", "setMuted", "setDefaultSink", "setDefaultSource"]);
    add_props(
        engine,
        "PwObject",
        &[
            ("id", PropertyKind::Int, n(0.0)),
            ("name", PropertyKind::String, s("")),
            ("description", PropertyKind::String, s("")),
            ("properties", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("type", PropertyKind::Int, n(0.0)),
        ],
    );
    add_props(
        engine,
        "PwNodeAudio",
        &[
            ("volume", PropertyKind::Real, n(0.0)),
            ("muted", PropertyKind::Bool, b(false)),
            ("volumes", PropertyKind::List, l()),
            ("channels", PropertyKind::List, l()),
        ],
    );
    add_props(
        engine,
        "PwNode",
        &[
            ("id", PropertyKind::Int, n(0.0)),
            ("name", PropertyKind::String, s("")),
            ("description", PropertyKind::String, s("")),
            ("type", PropertyKind::Int, n(0.0)),
            ("audio", PropertyKind::Var, QmlValue::Undefined),
            ("isStream", PropertyKind::Bool, b(false)),
            ("isSink", PropertyKind::Bool, b(false)),
            ("isSource", PropertyKind::Bool, b(false)),
            ("nickname", PropertyKind::String, s("")),
            ("state", PropertyKind::String, s("")),
            ("ready", PropertyKind::Bool, b(false)),
            ("properties", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("parent", PropertyKind::Var, QmlValue::Null),
        ],
    );
    add_props(
        engine,
        "PwLink",
        &[
            ("id", PropertyKind::Int, n(0.0)),
            ("state", PropertyKind::Int, n(0.0)),
            ("source", PropertyKind::Var, QmlValue::Null),
            ("target", PropertyKind::Var, QmlValue::Null),
            ("group", PropertyKind::Var, QmlValue::Null),
            ("properties", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
        ],
    );
    add_props(
        engine,
        "PwLinkGroup",
        &[
            ("id", PropertyKind::Int, n(0.0)),
            ("source", PropertyKind::Var, QmlValue::Null),
            ("target", PropertyKind::Var, QmlValue::Null),
            ("links", PropertyKind::List, l()),
            ("state", PropertyKind::Int, n(-1.0)),
        ],
    );
    add_props(
        engine,
        "PwObjectTracker",
        &[("objects", PropertyKind::List, l())],
    );
    add_props(
        engine,
        "PwCore",
        &[("nodes", PropertyKind::Var, empty_model())],
    );
    install_enum(
        engine,
        "PwNodeType",
        &[
            ("Untracked", 0.0),
            ("Audio", 1.0),
            ("Video", 2.0),
            ("Stream", 4.0),
            ("Source", 8.0),
            ("Sink", 16.0),
            ("AudioSink", 17.0),
            ("AudioSource", 9.0),
            ("AudioDuplex", 25.0),
            ("AudioOutStream", 21.0),
            ("AudioInStream", 13.0),
            ("VideoSource", 10.0),
            ("VideoSink", 18.0),
            ("Midi", 32.0),
        ],
    );
    install_enum(
        engine,
        "PwLinkState",
        &[
            ("Error", -2.0),
            ("Unlinked", -1.0),
            ("Init", 0.0),
            ("Negotiating", 1.0),
            ("Allocating", 2.0),
            ("Paused", 3.0),
            ("Active", 4.0),
        ],
    );
}

fn register_systemtray(engine: &mut Engine) {
    add_props(
        engine,
        "SystemTray",
        &[("items", PropertyKind::Var, empty_model())],
    );
    add_props(
        engine,
        "SystemTrayItem",
        &[
            ("id", PropertyKind::String, s("")),
            ("title", PropertyKind::String, s("")),
            ("status", PropertyKind::Int, n(1.0)),
            ("category", PropertyKind::Int, n(2.0)),
            ("icon", PropertyKind::String, s("")),
            ("attentionIcon", PropertyKind::String, s("")),
            ("menuPath", PropertyKind::String, s("")),
            ("itemIsMenu", PropertyKind::Bool, b(false)),
            ("hasMenu", PropertyKind::Bool, b(false)),
            ("tooltipTitle", PropertyKind::String, s("")),
            ("tooltipDescription", PropertyKind::String, s("")),
            ("onlyMenu", PropertyKind::Bool, b(false)),
            ("menu", PropertyKind::Var, QmlValue::Null),
        ],
    );
    add_methods(engine, "SystemTrayItem", &["activate", "secondaryActivate"]);
    install_enum(
        engine,
        "Status",
        &[("Passive", 0.0), ("Active", 1.0), ("NeedsAttention", 2.0)],
    );
    install_enum(
        engine,
        "Category",
        &[
            ("Hardware", 0.0),
            ("SystemServices", 1.0),
            ("ApplicationStatus", 2.0),
            ("Communications", 3.0),
        ],
    );
    add_props(
        engine,
        "SystemTrayCore",
        &[("items", PropertyKind::Var, empty_model())],
    );
}

fn register_bluetooth(engine: &mut Engine) {
    add_props(
        engine,
        "Bluetooth",
        &[
            ("adapters", PropertyKind::Var, empty_model()),
            ("devices", PropertyKind::Var, empty_model()),
            ("defaultAdapter", PropertyKind::Var, QmlValue::Null),
        ],
    );
    add_props(
        engine,
        "BluetoothAdapter",
        &[
            ("path", PropertyKind::String, s("")),
            ("address", PropertyKind::String, s("")),
            ("name", PropertyKind::String, s("")),
            ("alias", PropertyKind::String, s("")),
            ("state", PropertyKind::Int, n(0.0)),
            ("enabled", PropertyKind::Bool, b(false)),
            ("discovering", PropertyKind::Bool, b(false)),
            ("discoverable", PropertyKind::Bool, b(false)),
            ("discoverableTimeout", PropertyKind::Int, n(0.0)),
            ("pairable", PropertyKind::Bool, b(false)),
            ("pairableTimeout", PropertyKind::Int, n(0.0)),
            ("dbusPath", PropertyKind::String, s("")),
            ("adapterId", PropertyKind::String, s("")),
            ("devices", PropertyKind::Var, empty_model()),
        ],
    );
    add_methods(
        engine,
        "BluetoothAdapter",
        &["startDiscovery", "stopDiscovery", "setEnabled"],
    );
    add_props(
        engine,
        "BluetoothDevice",
        &[
            ("path", PropertyKind::String, s("")),
            ("address", PropertyKind::String, s("")),
            ("name", PropertyKind::String, s("")),
            ("alias", PropertyKind::String, s("")),
            ("deviceName", PropertyKind::String, s("")),
            ("icon", PropertyKind::String, s("")),
            ("iconNames", PropertyKind::List, l()),
            ("paired", PropertyKind::Bool, b(false)),
            ("bonded", PropertyKind::Bool, b(false)),
            ("trusted", PropertyKind::Bool, b(false)),
            ("connected", PropertyKind::Bool, b(false)),
            ("connectable", PropertyKind::Bool, b(true)),
            ("pairing", PropertyKind::Bool, b(false)),
            ("batteryAvailable", PropertyKind::Bool, b(false)),
            ("battery", PropertyKind::Real, n(-1.0)),
            ("state", PropertyKind::Int, n(0.0)),
            ("blocked", PropertyKind::Bool, b(false)),
            ("wakeAllowed", PropertyKind::Bool, b(false)),
            ("dbusPath", PropertyKind::String, s("")),
            ("adapter", PropertyKind::Var, QmlValue::Null),
        ],
    );
    add_methods(
        engine,
        "BluetoothDevice",
        &["connect", "disconnect", "pair", "forget", "cancelPairing", "cancelPair"],
    );
    add_props(
        engine,
        "BluetoothGeneric",
        &[("adapter", PropertyKind::Var, QmlValue::Null)],
    );
    add_props(
        engine,
        "BluetoothScan",
        &[("adapter", PropertyKind::Var, QmlValue::Null)],
    );
    install_enum(
        engine,
        "BluetoothAdapterState",
        &[
            ("Disabled", 0.0),
            ("Enabled", 1.0),
            ("Enabling", 2.0),
            ("Disabling", 3.0),
            ("Blocked", 4.0),
        ],
    );
    install_enum(
        engine,
        "BluetoothDeviceState",
        &[
            ("Disconnected", 0.0),
            ("Connected", 1.0),
            ("Disconnecting", 2.0),
            ("Connecting", 3.0),
        ],
    );
}

fn register_networking(engine: &mut Engine) {
    for name in ["Networking", "NetworkManager"] {
        add_props(
            engine,
            name,
            &[
                ("wifiEnabled", PropertyKind::Bool, b(false)),
                ("wifiHardwareEnabled", PropertyKind::Bool, b(false)),
                ("connectivity", PropertyKind::Int, n(0.0)),
                ("devices", PropertyKind::Var, empty_model()),
                ("networks", PropertyKind::Var, empty_model()),
                ("backend", PropertyKind::Int, n(0.0)),
            ],
        );
    }
    add_props(
        engine,
        "Network",
        &[
            ("name", PropertyKind::String, s("")),
            ("ssid", PropertyKind::String, s("")),
            ("uuid", PropertyKind::String, s("")),
            ("device", PropertyKind::Var, QmlValue::Null),
            ("connected", PropertyKind::Bool, b(false)),
            ("known", PropertyKind::Bool, b(false)),
            ("saved", PropertyKind::Bool, b(false)),
            ("security", PropertyKind::Int, n(5.0)),
            ("signalStrength", PropertyKind::Real, n(0.0)),
            ("strength", PropertyKind::Real, n(0.0)),
            ("state", PropertyKind::Int, n(0.0)),
            ("active", PropertyKind::Bool, b(false)),
            ("nmSettings", PropertyKind::List, l()),
            ("stateChanging", PropertyKind::Bool, b(false)),
            ("type", PropertyKind::String, s("wifi")),
        ],
    );
    add_methods(
        engine,
        "Network",
        &["connect", "disconnect", "connectWithPsk", "forget"],
    );
    add_props(
        engine,
        "NetworkDevice",
        &[
            ("name", PropertyKind::String, s("")),
            ("address", PropertyKind::String, s("")),
            ("type", PropertyKind::Int, n(0.0)),
            ("state", PropertyKind::Int, n(0.0)),
            ("connected", PropertyKind::Bool, b(false)),
            ("networks", PropertyKind::Var, empty_model()),
            ("wireless", PropertyKind::Bool, b(false)),
            ("nmManaged", PropertyKind::Bool, b(false)),
            ("autoconnect", PropertyKind::Bool, b(false)),
            ("dbusPath", PropertyKind::String, s("")),
            ("linkSpeed", PropertyKind::Int, n(0.0)),
            ("hasLink", PropertyKind::Bool, b(false)),
        ],
    );
    add_methods(engine, "NetworkDevice", &["disconnect", "scan", "connect"]);
    add_props(
        engine,
        "Networks",
        &[("values", PropertyKind::List, l())],
    );
    add_props(
        engine,
        "NetworkKey",
        &[
            ("ssid", PropertyKind::String, s("")),
            ("password", PropertyKind::String, s("")),
            ("security", PropertyKind::Int, n(0.0)),
        ],
    );
    add_props(
        engine,
        "NetworkAction",
        &[
            ("kind", PropertyKind::String, s("")),
            ("id", PropertyKind::String, s("")),
            ("success", PropertyKind::Bool, b(false)),
        ],
    );
    for name in ["WifiDevice", "WiredDevice", "WifiNetwork", "NMSettings"] {
        add_props(
            engine,
            name,
            &[
                ("scannerEnabled", PropertyKind::Bool, b(false)),
                ("mode", PropertyKind::Int, n(4.0)),
                ("signalStrength", PropertyKind::Real, n(0.0)),
                ("security", PropertyKind::Int, n(11.0)),
                ("dbusPath", PropertyKind::String, s("")),
                ("id", PropertyKind::String, s("")),
                ("uuid", PropertyKind::String, s("")),
            ],
        );
    }
    add_props(
        engine,
        "NetworkConnection",
        &[
            ("id", PropertyKind::String, s("")),
            ("uuid", PropertyKind::String, s("")),
            ("type", PropertyKind::String, s("")),
            ("state", PropertyKind::Int, n(0.0)),
            ("active", PropertyKind::Bool, b(false)),
            ("ipv4", PropertyKind::String, s("")),
        ],
    );
    install_enum(
        engine,
        "DeviceType",
        &[
            ("None", 0.0),
            ("Wifi", 1.0),
            ("Wired", 2.0),
        ],
    );
    install_enum(
        engine,
        "WifiSecurityType",
        &[
            ("Wpa3SuiteB192", 0.0),
            ("Sae", 1.0),
            ("Wpa2Eap", 2.0),
            ("Wpa2Psk", 3.0),
            ("WpaEap", 4.0),
            ("WpaPsk", 5.0),
            ("StaticWep", 6.0),
            ("DynamicWep", 7.0),
            ("Leap", 8.0),
            ("Owe", 9.0),
            ("Open", 10.0),
            ("Unknown", 11.0),
        ],
    );
    install_enum(
        engine,
        "NetworkBackendType",
        &[
            ("None", 0.0),
            ("NetworkManager", 1.0),
        ],
    );
    install_enum(
        engine,
        "NetworkConnectivity",
        &[
            ("Unknown", 0.0),
            ("None", 1.0),
            ("Portal", 2.0),
            ("Limited", 3.0),
            ("Full", 4.0),
        ],
    );    install_enum(
        engine,
        "ConnectionState",
        &[
            ("Unknown", 0.0),
            ("Connecting", 1.0),
            ("Connected", 2.0),
            ("Disconnecting", 3.0),
            ("Disconnected", 4.0),
        ],
    );
    install_enum(
        engine,
        "ConnectionFailReason",
        &[
            ("Unknown", 0.0),
            ("NoSecrets", 1.0),
            ("WifiClientDisconnected", 2.0),
            ("WifiClientFailed", 3.0),
            ("WifiAuthTimeout", 4.0),
            ("WifiNetworkLost", 5.0),
        ],
    );
    install_enum(
        engine,
        "WifiDeviceMode",
        &[
            ("AdHoc", 0.0),
            ("Station", 1.0),
            ("AccessPoint", 2.0),
            ("Mesh", 3.0),
            ("Unknown", 4.0),
        ],
    );
}

fn register_polkit_pam(engine: &mut Engine) {
    add_props(
        engine,
        "PolkitAgentBase",
        &[
            ("actionId", PropertyKind::String, s("")),
            ("message", PropertyKind::String, s("")),
            ("user", PropertyKind::String, s("")),
            ("icon", PropertyKind::String, s("")),
            ("active", PropertyKind::Bool, b(false)),
        ],
    );
    add_props(
        engine,
        "AuthFlow",
        &[
            ("message", PropertyKind::String, s("")),
            ("iconName", PropertyKind::String, s("")),
            ("actionId", PropertyKind::String, s("")),
            ("cookie", PropertyKind::String, s("")),
            ("identities", PropertyKind::List, l()),
            ("selectedIdentity", PropertyKind::Var, QmlValue::Null),
            ("isResponseRequired", PropertyKind::Bool, b(false)),
            ("inputPrompt", PropertyKind::String, s("")),
            ("responseVisible", PropertyKind::Bool, b(false)),
            ("supplementaryMessage", PropertyKind::String, s("")),
            ("supplementaryIsError", PropertyKind::Bool, b(false)),
            ("isCompleted", PropertyKind::Bool, b(false)),
            ("isSuccessful", PropertyKind::Bool, b(false)),
            ("isCancelled", PropertyKind::Bool, b(false)),
            ("failed", PropertyKind::Bool, b(false)),
        ],
    );
    add_methods(engine, "AuthFlow", &["submit", "cancelAuthenticationRequest"]);
    add_methods(engine, "PowerProfiles", &["holdProfile", "releaseProfile"]);
    add_props(
        engine,
        "PolkitAgent",
        &[
            ("actionId", PropertyKind::String, s("")),
            ("message", PropertyKind::String, s("")),
            ("user", PropertyKind::String, s("")),
        ],
    );
    add_methods(engine, "PolkitAgent", &["authorize", "cancel", "respond"]);
    add_props(
        engine,
        "Polkit",
        &[
            ("agentAvailable", PropertyKind::Bool, b(false)),
            ("available", PropertyKind::Bool, b(false)),
        ],
    );
    add_props(
        engine,
        "PamContextBase",
        &[
            ("service", PropertyKind::String, s("")),
            ("user", PropertyKind::String, s("")),
            ("prompt", PropertyKind::String, s("")),
            ("error", PropertyKind::String, s("")),
            ("active", PropertyKind::Bool, b(false)),
        ],
    );
    add_props(
        engine,
        "PamContext",
        &[
            ("service", PropertyKind::String, s("")),
            ("user", PropertyKind::String, s("")),
        ],
    );
    add_methods(
        engine,
        "PamContext",
        &["authenticate", "respond", "cancel", "start"],
    );
    mutate_type(engine, "PamContext", |meta| {
        for signal in ["finished", "completed", "error"] {
            if !meta.signals.iter().any(|s| s.name == signal) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.into(),
                    params: vec![],
                });
            }
        }
    });
    add_props(
        engine,
        "Pam",
        &[
            ("available", PropertyKind::Bool, b(false)),
            ("service", PropertyKind::String, s("")),
        ],
    );
    install_enum(
        engine,
        "PamResult",
        &[
            ("Success", 0.0),
            ("Failed", 1.0),
            ("Error", 2.0),
            ("MaxTries", 3.0),
        ],
    );
    install_enum(
        engine,
        "PamError",
        &[
            ("StartFailed", 1.0),
            ("TryAuthFailed", 2.0),
            ("InternalError", 3.0),
        ],
    );
    install_enum(
        engine,
        "PowerProfile",
        &[
            ("PowerSaver", 0.0),
            ("Balanced", 1.0),
            ("Performance", 2.0),
        ],
    );
    install_enum(
        engine,
        "PerformanceDegradationReason",
        &[
            ("None", 0.0),
            ("LapDetected", 1.0),
            ("HighTemperature", 2.0),
        ],
    );
}

fn register_clipboard(engine: &mut Engine) {
    add_props(
        engine,
        "Clipboard",
        &[
            ("text", PropertyKind::String, s("")),
            ("mimeTypes", PropertyKind::List, l()),
            ("currentText", PropertyKind::String, s("")),
            ("history", PropertyKind::List, l()),
        ],
    );
    add_methods(engine, "Clipboard", &["copy", "paste", "clear", "getText"]);
    add_props(
        engine,
        "ClipboardHistory",
        &[
            ("items", PropertyKind::List, l()),
            ("values", PropertyKind::List, l()),
            ("enabled", PropertyKind::Bool, b(true)),
            ("count", PropertyKind::Int, n(0.0)),
        ],
    );
    add_methods(engine, "ClipboardHistory", &["clear", "remove", "add", "pin", "unpin"]);
    add_props(
        engine,
        "ClipboardEntry",
        &[
            ("text", PropertyKind::String, s("")),
            ("mimeType", PropertyKind::String, s("text/plain")),
            ("timestamp", PropertyKind::Int, n(0.0)),
            ("pinned", PropertyKind::Bool, b(false)),
        ],
    );
    add_props(
        engine,
        "Clipboard",
        &[
            ("currentText", PropertyKind::String, s("")),
            ("history", PropertyKind::List, l()),
        ],
    );
}

fn register_dbusmenu(engine: &mut Engine) {
    add_props(
        engine,
        "DBusMenu",
        &[
            ("root", PropertyKind::Var, QmlValue::Undefined),
            ("revision", PropertyKind::Int, n(1.0)),
        ],
    );
    add_methods(engine, "DBusMenu", &["click", "trigger"]);
    mutate_type(engine, "DBusMenu", |meta| {
        if !meta.signals.iter().any(|s| s.name == "provided") {
            meta.signals.push(qml_runtime::SignalMeta {
                name: "provided".into(),
                params: vec![],
            });
        }
    });
    add_props(
        engine,
        "DBusMenuItem",
        &[
            ("text", PropertyKind::String, s("")),
            ("label", PropertyKind::String, s("")),
            ("icon", PropertyKind::String, s("")),
            ("enabled", PropertyKind::Bool, b(true)),
            ("visible", PropertyKind::Bool, b(true)),
            ("checkable", PropertyKind::Bool, b(false)),
            ("checked", PropertyKind::Bool, b(false)),
            ("separator", PropertyKind::Bool, b(false)),
            ("children", PropertyKind::List, l()),
            ("submenu", PropertyKind::Var, QmlValue::Undefined),
            ("handle", PropertyKind::Var, QmlValue::Undefined),
        ],
    );
    add_methods(
        engine,
        "DBusMenuItem",
        &["sendTriggered", "updateLayout", "trigger"],
    );
    add_props(
        engine,
        "QsMenuOpener",
        &[
            ("menu", PropertyKind::Var, QmlValue::Undefined),
            ("opened", PropertyKind::Bool, b(false)),
            ("menuHandle", PropertyKind::Var, QmlValue::Undefined),
            ("anchorItem", PropertyKind::Var, QmlValue::Undefined),
            ("currentMenu", PropertyKind::Var, QmlValue::Undefined),
            ("children", PropertyKind::List, l()),
        ],
    );
    add_methods(
        engine,
        "QsMenuOpener",
        &["open", "close", "openChild", "closeChild", "updateLayout"],
    );
    add_props(
        engine,
        "DBusMenuHandle",
        &[
            ("menu", PropertyKind::Var, QmlValue::Null),
            ("_service", PropertyKind::String, s("")),
            ("_path", PropertyKind::String, s("")),
        ],
    );
    install_enum(
        engine,
        "QsMenuButtonType",
        &[("None", 0.0), ("CheckBox", 1.0), ("RadioButton", 2.0)],
    );
    add_props(
        engine,
        "QsMenuEntry",
        &[
            ("text", PropertyKind::String, s("")),
            ("icon", PropertyKind::String, s("")),
            ("enabled", PropertyKind::Bool, b(true)),
            ("visible", PropertyKind::Bool, b(true)),
            ("isSeparator", PropertyKind::Bool, b(false)),
            ("hasChildren", PropertyKind::Bool, b(false)),
            ("buttonType", PropertyKind::Int, n(0.0)),
            ("checkState", PropertyKind::Int, n(0.0)),
            ("children", PropertyKind::Var, empty_model()),
            ("triggered", PropertyKind::Var, QmlValue::Undefined),
        ],
    );
    mutate_type(engine, "QsMenuEntry", |meta| {
        for signal in ["triggered", "opened", "closed"] {
            if !meta.signals.iter().any(|s| s.name == signal) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.into(),
                    params: vec![],
                });
            }
        }
    });
    add_props(
        engine,
        "QsMenuAction",
        &[
            ("text", PropertyKind::String, s("")),
            ("identifier", PropertyKind::String, s("")),
            ("enabled", PropertyKind::Bool, b(true)),
        ],
    );
}

fn register_wayland_and_widgets(engine: &mut Engine) {
    for name in [
        "ScreencopyView",
        "ScreencopyFrame",
        "Wayland",
        "WrapperItem",
        "Ids",
        "PanelWindowBackground",
    ] {
        add_props(
            engine,
            name,
            &[
                ("objectName", PropertyKind::String, s("")),
                ("sourceItem", PropertyKind::Var, QmlValue::Undefined),
                ("item", PropertyKind::Var, QmlValue::Undefined),
            ],
        );
    }
    for (name, props) in [
        (
            "HyprlandWorkspace",
            vec![("id", PropertyKind::Int), ("name", PropertyKind::String), ("focused", PropertyKind::Bool), ("active", PropertyKind::Bool), ("monitor", PropertyKind::Var)],
        ),
        (
            "HyprlandMonitor",
            vec![("id", PropertyKind::Int), ("name", PropertyKind::String), ("focused", PropertyKind::Bool), ("activeWorkspace", PropertyKind::Var), ("width", PropertyKind::Int), ("height", PropertyKind::Int), ("scale", PropertyKind::Real)],
        ),
        (
            "HyprlandToplevel",
            vec![("address", PropertyKind::String), ("title", PropertyKind::String), ("appClass", PropertyKind::String), ("workspace", PropertyKind::Var), ("monitor", PropertyKind::Var), ("focused", PropertyKind::Bool)],
        ),
        (
            "HyprlandEvent",
            vec![("name", PropertyKind::String), ("data", PropertyKind::String)],
        ),
        (
            "WlrLayershell",
            vec![("layer", PropertyKind::Int), ("namespace", PropertyKind::String), ("keyboardFocus", PropertyKind::Int)],
        ),
        (
            "ScreenCorner",
            vec![("corner", PropertyKind::String), ("size", PropertyKind::Int), ("color", PropertyKind::Color)],
        ),
        (
            "ToplevelManager",
            vec![("toplevels", PropertyKind::Var), ("activeToplevel", PropertyKind::Var)],
        ),
        ("Toplevel", vec![("title", PropertyKind::String), ("appId", PropertyKind::String), ("activated", PropertyKind::Bool), ("maximized", PropertyKind::Bool), ("fullscreen", PropertyKind::Bool), ("minimized", PropertyKind::Bool), ("visible", PropertyKind::Bool)]),
    ] {
        mutate_type(engine, name, |meta| {
            for (prop, kind) in props {
                let default = match kind {
                    PropertyKind::Int => n(0.0),
                    PropertyKind::Real => n(0.0),
                    PropertyKind::Bool => b(false),
                    PropertyKind::String => s(""),
                    PropertyKind::Color => s("transparent"),
                    _ => QmlValue::Undefined,
                };
                add_prop(meta, prop, kind, default, false);
            }
        });
    }
}

pub fn install_service_singletons(
    engine: &mut Engine,
    shared: SharedState,
) -> BTreeMap<&'static str, ObjectId> {
    let mut ids = BTreeMap::new();
    let desktop = engine.create_object("DesktopEntries", None);
    let _ = engine.set_property(desktop, "applications", empty_model());
    let _ = engine.set_property(desktop, "all", empty_model());
    engine.install_singleton("DesktopEntries", desktop);
    ids.insert("DesktopEntries", desktop);
    for method in ["byId", "heuristicLookup", "reload", "lookup", "launch"] {
        engine.register_native_method(desktop, method, |_engine, _object, _args| {
            Ok(QmlValue::Null)
        });
    }
    let mpris = engine.create_object("Mpris", None);
    let _ = engine.set_property(mpris, "players", empty_model());
    let _ = engine.set_property(mpris, "activePlayer", QmlValue::Null);
    engine.install_singleton("Mpris", mpris);
    ids.insert("Mpris", mpris);
    shared.borrow_mut().services.mpris = Some(mpris);

    let upower = engine.create_object("UPower", None);
    let display_device = engine.create_object("UPowerDevice", None);
    let _ = engine.set_property(display_device, "ready", b(false));
    let _ = engine.set_property(display_device, "isPresent", b(false));
    let _ = engine.set_property(upower, "displayDevice", QmlValue::Object(display_device));
    let _ = engine.set_property(upower, "devices", empty_model());
    engine.install_singleton("UPower", upower);
    ids.insert("UPower", upower);
    shared.borrow_mut().services.upower = Some(upower);
    shared.borrow_mut().services.upower_display = Some(display_device);
    let profiles = engine.create_object("PowerProfiles", None);
    engine.install_singleton("PowerProfiles", profiles);
    ids.insert("PowerProfiles", profiles);
    shared.borrow_mut().services.power_profiles = Some(profiles);
    {
        let shared_profiles = shared.clone();
        engine.register_native_property_listener(
            profiles,
            "profile",
            move |_engine, _object, _name, value| {
                let profile = match value.as_f64().unwrap_or(1.0) as i64 {
                    0 => "power-saver",
                    2 => "performance",
                    _ => "balanced",
                };
                shared_profiles
                    .borrow()
                    .services
                    .send_command(LiveCommand::SetPowerProfile {
                        profile: profile.to_string(),
                    });
            },
        );
    }
    {
        let shared_profiles = shared.clone();
        engine.register_native_method(profiles, "holdProfile", move |_engine, _object, args| {
            let profile = match args.first() {
                Some(QmlValue::String(value)) => value.clone(),
                Some(value) => match value.as_f64().unwrap_or(1.0) as i64 {
                    0 => "power-saver".to_string(),
                    2 => "performance".to_string(),
                    _ => "balanced".to_string(),
                },
                None => "balanced".to_string(),
            };
            let reason = args
                .get(1)
                .map(QmlValue::to_js_string)
                .unwrap_or_else(|| "application hold".into());
            let application_id = args
                .get(2)
                .or_else(|| args.get(1))
                .map(QmlValue::to_js_string)
                .unwrap_or_else(|| "kani".into());
            shared_profiles
                .borrow()
                .services
                .send_command(LiveCommand::PowerProfileHold {
                    profile,
                    reason,
                    application_id,
                });
            Ok(QmlValue::Undefined)
        });
        let shared_release = shared.clone();
        engine.register_native_method(profiles, "releaseProfile", move |_engine, _object, args| {
            let cookie = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
            shared_release
                .borrow()
                .services
                .send_command(LiveCommand::PowerProfileRelease { cookie });
            Ok(QmlValue::Undefined)
        });
    }

    let pipewire = engine.create_object("Pipewire", None);
    let _ = engine.set_property(pipewire, "nodes", empty_model());
    let _ = engine.set_property(pipewire, "linkGroups", empty_model());
    let _ = engine.set_property(pipewire, "links", empty_model());
    let _ = engine.set_property(pipewire, "ready", b(false));
    engine.install_singleton("Pipewire", pipewire);
    ids.insert("Pipewire", pipewire);
    shared.borrow_mut().services.pipewire = Some(pipewire);
    register_pipewire_singleton_methods(engine, pipewire, shared.clone());

    let systemtray = engine.create_object("SystemTray", None);
    let _ = engine.set_property(systemtray, "items", empty_model());
    engine.install_singleton("SystemTray", systemtray);
    ids.insert("SystemTray", systemtray);
    shared.borrow_mut().services.systemtray = Some(systemtray);

    let bluetooth = engine.create_object("Bluetooth", None);
    let _ = engine.set_property(bluetooth, "adapters", empty_model());
    let _ = engine.set_property(bluetooth, "devices", empty_model());
    engine.install_singleton("Bluetooth", bluetooth);
    ids.insert("Bluetooth", bluetooth);
    shared.borrow_mut().services.bluetooth = Some(bluetooth);

    for name in ["Networking", "NetworkManager"] {
        let network = engine.create_object(name, None);
        let _ = engine.set_property(network, "devices", empty_model());
        let _ = engine.set_property(network, "networks", empty_model());
        let _ = engine.set_property(network, "backend", n(1.0));
        engine.install_singleton(name, network);
        ids.insert(if name == "Networking" { "Networking" } else { "NetworkManager" }, network);
        if name == "Networking" {
            shared.borrow_mut().services.networking = Some(network);
        } else {
            shared.borrow_mut().services.network_manager = Some(network);
        }
    }
    let greetd = engine.create_object("Greetd", None);
    engine.install_singleton("Greetd", greetd);
    ids.insert("Greetd", greetd);
    shared.borrow_mut().services.greetd = Some(greetd);
    register_greetd_methods(engine, greetd, shared.clone());

    let clipboard = engine.create_object("Clipboard", None);
    let initial = shared.borrow().clipboard.clone();
    let _ = engine.set_property(clipboard, "text", s(&initial));
    let _ = engine.set_property(clipboard, "currentText", s(&initial));
    let _ = engine.set_property(
        clipboard,
        "mimeTypes",
        QmlValue::Array(vec![QmlValue::String("text/plain;charset=utf-8".into())]),
    );
    engine.install_singleton("Clipboard", clipboard);
    ids.insert("Clipboard", clipboard);
    {
        let shared = shared.clone();
        engine.register_native_method(clipboard, "copy", move |engine, object, args| {
            let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            {
                let mut state = shared.borrow_mut();
                state.clipboard = text.clone();
                if state.clipboard_history.last() != Some(&text) {
                    state.clipboard_history.push(text.clone());
                    if state.clipboard_history.len() > 20 {
                        let excess = state.clipboard_history.len() - 20;
                        state.clipboard_history.drain(..excess);
                    }
                }
            }
            let _ = engine.set_property(object, "text", s(&text));
            let _ = engine.set_property(object, "currentText", s(&text));
            let history = shared.borrow().services.clipboard_history;
            if let Some(history) = history {
                let entries: Vec<QmlValue> = shared
                    .borrow()
                    .clipboard_history
                    .iter()
                    .cloned()
                    .map(QmlValue::String)
                    .collect();
                let _ = engine.set_property(history, "items", QmlValue::Array(entries.clone()));
                let _ = engine.set_property(history, "values", QmlValue::Array(entries.clone()));
                let _ = engine.set_property(history, "count", n(entries.len() as f64));
            }
            Ok(QmlValue::Undefined)
        });
    }
    {
        let shared = shared.clone();
        engine.register_native_method(clipboard, "paste", move |_engine, _object, _args| {
            Ok(QmlValue::String(shared.borrow().clipboard.clone()))
        });
    }
    {
        let shared = shared.clone();
        engine.register_native_method(clipboard, "getText", move |_engine, _object, _args| {
            Ok(QmlValue::String(shared.borrow().clipboard.clone()))
        });
    }
    {
        let shared = shared.clone();
        engine.register_native_method(clipboard, "clear", move |engine, object, _args| {
            shared.borrow_mut().clipboard.clear();
            let _ = engine.set_property(object, "text", s(""));
            let _ = engine.set_property(object, "currentText", s(""));
            Ok(QmlValue::Undefined)
        });
    }
    {
        let shared = shared.clone();
        engine.register_native_property_listener(
            clipboard,
            "text",
            move |_engine, _object, _name, value| {
                shared.borrow_mut().clipboard = value.to_js_string();
            },
        );
    }

    let history = engine.create_object("ClipboardHistory", None);
    engine.install_singleton("ClipboardHistory", history);
    ids.insert("ClipboardHistory", history);
    shared.borrow_mut().services.clipboard_history = Some(history);
    for (method, action) in [
        ("clear", "clear"),
        ("remove", "remove"),
        ("add", "add"),
        ("pin", "pin"),
        ("unpin", "unpin"),
    ] {
        let shared = shared.clone();
        engine.register_native_method(history, method, move |engine, object, args| {
            {
                let mut state = shared.borrow_mut();
                match action {
                    "clear" => state.clipboard_history.clear(),
                    "remove" => {
                        let index = args.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as usize;
                        if index < state.clipboard_history.len() {
                            state.clipboard_history.remove(index);
                        }
                    }
                    "add" => {
                        let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                        if !text.is_empty() && state.clipboard_history.last() != Some(&text) {
                            state.clipboard_history.push(text);
                        }
                    }
                    _ => {}
                }
            }
            let entries: Vec<QmlValue> = shared
                .borrow()
                .clipboard_history
                .iter()
                .cloned()
                .map(QmlValue::String)
                .collect();
            let _ = engine.set_property(object, "items", QmlValue::Array(entries.clone()));
            let _ = engine.set_property(object, "values", QmlValue::Array(entries.clone()));
            let _ = engine.set_property(object, "count", n(entries.len() as f64));
            Ok(QmlValue::Undefined)
        });
    }

    let polkit = engine.create_object("Polkit", None);
    engine.install_singleton("Polkit", polkit);
    ids.insert("Polkit", polkit);
    shared.borrow_mut().services.polkit = Some(polkit);
    let pam = engine.create_object("Pam", None);
    engine.install_singleton("Pam", pam);
    ids.insert("Pam", pam);
    shared.borrow_mut().services.pam = Some(pam);
    let dbusmenu = engine.create_object("DBusMenu", None);
    engine.install_singleton("DBusMenu", dbusmenu);
    ids.insert("DBusMenu", dbusmenu);
    shared.borrow_mut().services.dbusmenu = Some(dbusmenu);

    ids
}

/// Install native no-op methods on service object instances created from QML.
pub fn register_service_factories(engine: &mut Engine) {
    for (type_name, methods) in [
        (
            "MprisPlayer",
            vec!["play", "pause", "togglePlaying", "playPause", "next", "previous", "stop", "seek", "setPosition"],
        ),
        ("NotificationServer", vec!["start", "closeNotification", "closeAll", "dismiss"]),
        ("Notification", vec!["dismiss", "expire", "close", "invokeAction"]),
        ("NotificationAction", vec!["invoke", "trigger"]),
        ("BluetoothDevice", vec!["connect", "disconnect", "pair", "forget", "cancelPairing"]),
        ("BluetoothAdapter", vec!["startDiscovery", "stopDiscovery", "setEnabled"]),
        ("Network", vec!["connect", "disconnect", "connectWithPsk", "forget"]),
        ("NetworkDevice", vec!["disconnect", "scan", "connect"]),
        ("PolkitAgent", vec!["authorize", "cancel", "respond"]),
        ("PamContext", vec!["authenticate", "respond", "cancel", "start"]),
        ("QsMenuOpener", vec!["open", "close", "openChild", "closeChild", "updateLayout"]),
        ("DBusMenuItem", vec!["sendTriggered", "updateLayout", "trigger"]),
        ("DBusMenu", vec!["click", "trigger"]),
        ("MediaPlayer", vec!["play", "pause", "stop", "setPosition"]),
    ] {
        let methods: Vec<String> = methods.into_iter().map(str::to_string).collect();
        engine.register_native_factory(type_name, move |engine, object| {
            let methods = methods.clone();
            for method in methods {
                engine.register_native_method(
                    object,
                    method,
                    |_engine, _object, _args| Ok(QmlValue::Undefined),
                );
            }
        });
    }
    // NotificationServer minimal in-memory notify hook.
    engine.register_native_factory("NotificationServer", |engine, object| {
        engine.register_native_method(object, "notify", |engine, object, args| {
            let summary = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let body = args.get(1).map(QmlValue::to_js_string).unwrap_or_default();
            let notification = engine.create_object("Notification", None);
            let id = engine
                .get_property(object, "notifications")
                .ok()
                .and_then(|value| value.as_array().map(|a| a.len() as f64))
                .unwrap_or(0.0)
                + 1.0;
            let _ = engine.set_property(notification, "id", n(id));
            let _ = engine.set_property(notification, "summary", s(&summary));
            let _ = engine.set_property(notification, "body", s(&body));
            let model = model_with(vec![QmlValue::Object(notification)]);
            let _ = engine.set_property(object, "trackedNotifications", model);
            let _ = engine.emit_signal(
                object,
                "notification",
                vec![QmlValue::Object(notification)],
            );
            Ok(QmlValue::Number(id))
        });
    });
    // Mpris player controls update isPlaying/playbackState locally.
    engine.register_native_factory("MprisPlayer", |engine, object| {
        for (method, playing) in [("play", true), ("pause", false), ("stop", false)] {
            engine.register_native_method(
                object,
                method,
                move |engine, object, _args| {
                    let _ = engine.set_property(
                        object,
                        "isPlaying",
                        QmlValue::Bool(playing),
                    );
                    let _ = engine.set_property(
                        object,
                        "playbackState",
                        QmlValue::Number(if playing { 1.0 } else { 0.0 }),
                    );
                    Ok(QmlValue::Undefined)
                },
            );
        }
        engine.register_native_method(object, "togglePlaying", |engine, object, _args| {
            let playing = engine
                .get_property(object, "isPlaying")
                .map(|value| value.is_truthy())
                .unwrap_or(false);
            let next = !playing;
            let _ = engine.set_property(object, "isPlaying", QmlValue::Bool(next));
            let _ = engine.set_property(
                object,
                "playbackState",
                QmlValue::Number(if next { 1.0 } else { 2.0 }),
            );
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "playPause", |engine, object, _args| {
            let playing = engine
                .get_property(object, "isPlaying")
                .map(|value| value.is_truthy())
                .unwrap_or(false);
            let _ = engine.set_property(object, "isPlaying", QmlValue::Bool(!playing));
            Ok(QmlValue::Undefined)
        });
    });
    // Notification dismiss/expire emits closed signal with reason 2.
    engine.register_native_factory("Notification", |engine, object| {
        for method in ["dismiss", "expire", "close"] {
            engine.register_native_method(object, method, |engine, object, _args| {
                let id = engine
                    .get_property(object, "id")
                    .ok()
                    .and_then(|value| value.as_f64())
                    .unwrap_or(0.0);
                let _ = engine.emit_signal(
                    object,
                    "closed",
                    vec![QmlValue::Number(id), QmlValue::Number(2.0)],
                );
                Ok(QmlValue::Undefined)
            });
        }
    });
}

// ===========================================================================
// Phase 4: live/injectable service backend bridge
// ===========================================================================

pub(crate) enum GreetdCommand {
    CreateSession(String),
    Respond(String),
    CancelSession,
    Launch(Vec<String>, Vec<String>, bool),
}

pub(crate) enum GreetdWireEvent {
    Event(GreetdEvent),
    Error(String),
}

pub(crate) struct GreetdWorker {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    commands: Option<Sender<GreetdCommand>>,
}

impl Drop for GreetdWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.commands.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

pub(crate) struct PipeWireRuntime {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    requests: Option<Sender<PipeWireRequest>>,
}

impl Drop for PipeWireRuntime {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.requests.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// Per-runtime state for service objects materialized from backend events.
pub(crate) struct ServiceRuntimeState {
    pub event_tx: Option<Sender<ServiceEvent>>,
    pub event_rx: Option<Receiver<ServiceEvent>>,
    pub worker: Option<LiveWorkerHandle>,
    pub pam_sessions: BTreeMap<ObjectId, LivePamSession>,
    pub polkit_agents: BTreeMap<ObjectId, LivePolkitAgent>,
    pub polkit_agent_flows: BTreeMap<ObjectId, ObjectId>,
    pub polkit_flow_agents: BTreeMap<ObjectId, ObjectId>,
    pub pipewire_runtime: Option<PipeWireRuntime>,
    pub pending_events: Vec<ServiceEvent>,
    pub errors: Vec<String>,
    pub mpris: Option<ObjectId>,
    pub upower: Option<ObjectId>,
    pub upower_display: Option<ObjectId>,
    pub power_profiles: Option<ObjectId>,
    pub pipewire: Option<ObjectId>,
    pub systemtray: Option<ObjectId>,
    pub bluetooth: Option<ObjectId>,
    pub networking: Option<ObjectId>,
    pub network_manager: Option<ObjectId>,
    pub clipboard_history: Option<ObjectId>,
    pub polkit: Option<ObjectId>,
    pub pam: Option<ObjectId>,
    pub dbusmenu: Option<ObjectId>,
    pub greetd: Option<ObjectId>,
    pub greetd_objects: Vec<ObjectId>,
    pub greetd_session: Option<GreetdSession<MemoryGreetdTransport>>,
    pub greetd_events: Vec<GreetdEvent>,
    pub greetd_state: GreetdState,
    pub greetd_user: String,
    pub greetd_worker: Option<GreetdWorker>,
    pub greetd_wire_rx: Option<Receiver<GreetdWireEvent>>,
    pub greetd_commands: Option<Sender<GreetdCommand>>,
    pub mpris_objects: BTreeMap<String, ObjectId>,
    pub upower_devices: BTreeMap<String, ObjectId>,
    pub tray_items: BTreeMap<String, ObjectId>,
    pub tray_handles: BTreeMap<String, ObjectId>,
    pub pw_nodes: BTreeMap<u32, ObjectId>,
    pub pw_links: BTreeMap<u32, ObjectId>,
    pub network_devices: BTreeMap<String, ObjectId>,
    pub network_networks: BTreeMap<String, ObjectId>,
    pub bluetooth_adapters: BTreeMap<String, ObjectId>,
    pub bluetooth_devices: BTreeMap<String, ObjectId>,
    pub notifications: BTreeMap<u32, ObjectId>,
    pub notification_servers: Vec<ObjectId>,
    pub last_pipewire: Option<PipeWireSnapshot>,
    pub raw_processes: BTreeMap<ObjectId, CavaProcess>,
    pub raw_fallbacks: BTreeMap<ObjectId, FallbackSource>,
    pub notifications_daemon: Option<LiveNotificationServer>,
}

impl Default for ServiceRuntimeState {
    fn default() -> Self {
        Self {
            event_tx: None,
            event_rx: None,
            worker: None,
            pam_sessions: BTreeMap::new(),
            polkit_agents: BTreeMap::new(),
            polkit_agent_flows: BTreeMap::new(),
            polkit_flow_agents: BTreeMap::new(),
            pipewire_runtime: None,
            pending_events: Vec::new(),
            errors: Vec::new(),
            mpris: None,
            upower: None,
            upower_display: None,
            power_profiles: None,
            pipewire: None,
            systemtray: None,
            bluetooth: None,
            networking: None,
            network_manager: None,
            clipboard_history: None,
            polkit: None,
            pam: None,
            dbusmenu: None,
            greetd: None,
            greetd_objects: Vec::new(),
            greetd_session: None,
            greetd_events: Vec::new(),
            greetd_state: GreetdState::Inactive,
            greetd_user: String::new(),
            greetd_worker: None,
            greetd_wire_rx: None,
            greetd_commands: None,
            mpris_objects: BTreeMap::new(),
            upower_devices: BTreeMap::new(),
            tray_items: BTreeMap::new(),
            tray_handles: BTreeMap::new(),
            pw_nodes: BTreeMap::new(),
            pw_links: BTreeMap::new(),
            network_devices: BTreeMap::new(),
            network_networks: BTreeMap::new(),
            bluetooth_adapters: BTreeMap::new(),
            bluetooth_devices: BTreeMap::new(),
            notifications: BTreeMap::new(),
            notification_servers: Vec::new(),
            last_pipewire: None,
            raw_processes: BTreeMap::new(),
            raw_fallbacks: BTreeMap::new(),
            notifications_daemon: None,
        }
    }
}

impl ServiceRuntimeState {
    pub(crate) fn push_event(&mut self, event: ServiceEvent) {
        self.pending_events.push(event);
    }

    fn ensure_event_channel(&mut self) -> Sender<ServiceEvent> {
        if self.event_tx.is_none() {
            let (tx, rx) = mpsc::channel();
            self.event_tx = Some(tx);
            self.event_rx = Some(rx);
        }
        self.event_tx.as_ref().expect("channel just created").clone()
    }

    pub(crate) fn send_command(&self, command: LiveCommand) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| worker.request(command))
    }

    fn send_pipewire(&self, request: PipeWireRequest) -> bool {
        self.pipewire_runtime
            .as_ref()
            .and_then(|runtime| runtime.requests.as_ref())
            .is_some_and(|tx| tx.send(request).is_ok())
    }
}

/// Sends a live service command from a QML/native hook, returning false when
/// no live worker is configured (callers keep their local fallback state).
pub(crate) fn send_live_command(shared: &SharedState, command: LiveCommand) -> bool {
    shared.borrow().services.send_command(command)
}

fn session_bus_address(config: &crate::state::RuntimeConfig) -> Option<String> {
    config
        .service_session_bus_address
        .clone()
        .or_else(|| config.service_bus_address.clone())
}

fn system_bus_address(config: &crate::state::RuntimeConfig) -> Option<String> {
    config
        .service_system_bus_address
        .clone()
        .or_else(|| config.service_bus_address.clone())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Installs live backend workers (when configured) and the flush hook that
/// applies queued service events on the main thread.
pub fn register_service_runtime_hooks(engine: &mut Engine, shared: SharedState) {
    {
        let mut state = shared.borrow_mut();
        let poll_ms = state.config.service_poll_interval_ms.max(20);
        let session_address = session_bus_address(&state.config);
        let system_address = system_bus_address(&state.config);
        if session_address.is_some() || system_address.is_some() {
            let tx = state.services.ensure_event_channel();
            let worker = kani_shell::services::spawn_live_workers(
                session_address.clone(),
                system_address,
                Duration::from_millis(poll_ms),
                tx.clone(),
            );
            state.services.worker = Some(worker);
            if let Some(address) = session_address {
                if state.services.notifications_daemon.is_none() {
                    match kani_shell::services::spawn_live_notification_server(address, tx) {
                        Ok(handle) => state.services.notifications_daemon = Some(handle),
                        Err(err) => state.services.errors.push(format!("notifications: {err}")),
                    }
                }
            }
        }
        if let Some(dump) = state.config.pipewire_dump.clone() {
            match kani_shell::services::parse_pw_dump(&dump) {
                Ok(snapshot) => state.services.push_event(ServiceEvent::PipeWire(snapshot)),
                Err(err) => state
                    .services
                    .errors
                    .push(format!("injected pipewire dump: {err}")),
            }
        } else if state.config.allow_real_processes {
            let tx = state.services.ensure_event_channel();
            let (request_tx, request_rx) = mpsc::channel::<PipeWireRequest>();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_flag = stop.clone();
            let interval = Duration::from_millis(poll_ms.max(250));
            let join = thread::Builder::new()
                .name("kani-runtime-pipewire".into())
                .spawn(move || {
                    let mut client = PipeWireClient::system();
                    let mut last = PipeWireSnapshot::default();
                    let mut last_refresh = std::time::Instant::now() - interval;
                    // Adaptive: pw-dump is a subprocess, so back off ×2 up
                    // to 30s while the snapshot is unchanged; commands and
                    // changes reset to the base interval.
                    let mut current_interval = interval;
                    while !stop_flag.load(Ordering::Relaxed) {
                        let wait = current_interval.saturating_sub(last_refresh.elapsed());
                        match request_rx.recv_timeout(wait.max(Duration::from_millis(5))) {
                            Ok(request) => {
                                let _ = client.apply_request(&request);
                                current_interval = interval;
                                if client.snapshot() != &last {
                                    last = client.snapshot().clone();
                                    if tx.send(ServiceEvent::PipeWire(last.clone())).is_err() {
                                        return;
                                    }
                                }
                                last_refresh = std::time::Instant::now();
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                        if last_refresh.elapsed() >= current_interval {
                            last_refresh = std::time::Instant::now();
                            let before = client.snapshot().clone();
                            if client.refresh().is_ok() && client.snapshot() != &last {
                                last = client.snapshot().clone();
                                current_interval = interval;
                                if tx.send(ServiceEvent::PipeWire(last.clone())).is_err() {
                                    return;
                                }
                            } else {
                                let _ = before;
                                current_interval =
                                    (current_interval * 2).min(Duration::from_secs(30));
                            }
                        }
                    }
                })
                .ok();
            state.services.pipewire_runtime = Some(PipeWireRuntime {
                stop,
                join,
                requests: Some(request_tx),
            });
        }
        if let Some(socket) = state.config.greetd_socket.clone() {
            let (command_tx, command_rx) = mpsc::channel::<GreetdCommand>();
            let (wire_tx, wire_rx) = mpsc::channel::<GreetdWireEvent>();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_flag = stop.clone();
            let join = thread::Builder::new()
                .name("kani-runtime-greetd".into())
                .spawn(move || {
                    let mut session: Option<GreetdSession<
                        kani_shell::services::UnixGreetdClient,
                    >> = None;
                    while !stop_flag.load(Ordering::Relaxed) {
                        // Purely command-driven: block until a command
                        // arrives (shutdown drops the sender side in
                        // `GreetdWorker::stop`), no 50ms polling loop.
                        let command = match command_rx.recv() {
                            Ok(command) => command,
                            Err(_) => return,
                        };
                        if session.is_none() {
                            match GreetdSession::connect(&socket) {
                                Ok(connected) => session = Some(connected),
                                Err(err) => {
                                    let _ = wire_tx.send(GreetdWireEvent::Error(err));
                                    continue;
                                }
                            }
                        }
                        let active = session.as_mut().expect("connected above");
                        let result = match command {
                            GreetdCommand::CreateSession(user) => active.create_session(user),
                            GreetdCommand::Respond(response) => active.respond(response),
                            GreetdCommand::CancelSession => active.cancel_session(),
                            GreetdCommand::Launch(command, environment, quit) => {
                                active.launch(command, environment, quit)
                            }
                        };
                        let mut events = active.drain_events();
                        if let Err(err) = result {
                            if !events.iter().any(|e| matches!(e, GreetdEvent::Error { .. })) {
                                events.push(GreetdEvent::Error { error: err });
                            }
                        }
                        for event in events {
                            if wire_tx.send(GreetdWireEvent::Event(event)).is_err() {
                                return;
                            }
                        }
                        // Drop the session after launch/fatal errors so a new
                        // login can reconnect cleanly.
                        if active.state() == GreetdState::Launched
                            || (active.state() == GreetdState::Inactive
                                && active.last_error().is_some())
                        {
                            session = None;
                        }
                    }
                })
                .ok();
            state.services.greetd_commands = Some(command_tx);
            state.services.greetd_wire_rx = Some(wire_rx);
            state.services.greetd_worker = Some(GreetdWorker {
                stop,
                join,
                commands: state.services.greetd_commands.clone(),
            });
        }
    }
    register_service_backend_factories(engine, shared.clone());
    register_real_raw_level_factory(engine, shared.clone());
    engine.register_native_flush_hook(move |engine| {
        poll_service_events(engine, &shared);
        poll_raw_level_sources(engine, &shared);
    });
}

fn register_real_raw_level_factory(engine: &mut Engine, shared: SharedState) {
    // Runs after kani-runtime's pure factory; augments it with real cava or
    // synthetic fallback frames and bounded child cleanup without touching the
    // io module.
    engine.register_native_factory("RawLevelSource", {
        let shared = shared.clone();
        move |engine, object| {
            {
                let shared = shared.clone();
                engine.register_native_property_listener(
                    object,
                    "running",
                    move |engine, object, _name, value| {
                        if value.is_truthy() {
                            let (command, bands, framerate, real) = {
                                let state = shared.borrow_mut();
                                let real = state.config.allow_real_processes;
                                let (command, bands, framerate) = state
                                    .services
                                    .raw_processes
                                    .get(&object)
                                    .map(|_| (String::new(), 0, 0))
                                    .unwrap_or_else(|| {
                                        state
                                            .raw_levels
                                            .get(&object)
                                            .map(|model| {
                                                (
                                                    model.command().to_string(),
                                                    model.bands(),
                                                    model.framerate(),
                                                )
                                            })
                                            .unwrap_or((String::from("cava"), 128, 30))
                                    });
                                (command, bands, framerate, real)
                            };
                            let already_running = {
                                let state = shared.borrow();
                                state.services.raw_processes.contains_key(&object)
                                    || state.services.raw_fallbacks.contains_key(&object)
                            };
                            if already_running {
                                return;
                            }
                            let mut spawn_error = None;
                            if real {
                                match CavaProcess::spawn(&command, bands, framerate) {
                                    Ok(process) => {
                                        let pid = process.pid();
                                        shared
                                            .borrow_mut()
                                            .services
                                            .raw_processes
                                            .insert(object, process);
                                        {
                                            let mut state = shared.borrow_mut();
                                            if let Some(model) = state.raw_levels.get_mut(&object)
                                            {
                                                model.stop_child();
                                                model.request_start();
                                                let _ = model.take_start_order();
                                                model.mark_started(pid);
                                            }
                                        }
                                    }
                                    Err(err) => spawn_error = Some(err),
                                }
                            }
                            if !shared.borrow().services.raw_processes.contains_key(&object) {
                                let mut state = shared.borrow_mut();
                                state
                                    .services
                                    .raw_fallbacks
                                    .insert(object, FallbackSource::new(bands.max(1) as usize, framerate));
                                if let Some(model) = state.raw_levels.get_mut(&object) {
                                    model.set_error(
                                        spawn_error
                                            .map(|e| format!("{e}; using pure level fallback"))
                                            .unwrap_or_else(|| {
                                                "using pure level fallback (real processes disabled)"
                                                    .into()
                                            }),
                                    );
                                }
                                let error = state
                                    .raw_levels
                                    .get(&object)
                                    .map(|m| m.error().to_string())
                                    .unwrap_or_default();
                                drop(state);
                                let _ = engine.set_property(
                                    object,
                                    "errorString",
                                    QmlValue::String(error),
                                );
                                let _ = engine.emit_signal(
                                    object,
                                    "errorChanged",
                                    vec![QmlValue::String(
                                        shared
                                            .borrow()
                                            .services
                                            .raw_fallbacks
                                            .get(&object)
                                            .map(|_| "fallback".to_string())
                                            .unwrap_or_default(),
                                    )],
                                );
                            }
                        } else {
                            let mut state = shared.borrow_mut();
                            if let Some(mut process) = state.services.raw_processes.remove(&object) {
                                process.stop();
                            }
                            state.services.raw_fallbacks.remove(&object);
                        }
                    },
                );
            }
            {
                let shared = shared.clone();
                engine.register_native_destroy_hook(object, move |_engine, object| {
                    let mut state = shared.borrow_mut();
                    if let Some(mut process) = state.services.raw_processes.remove(&object) {
                        process.stop();
                    }
                    state.services.raw_fallbacks.remove(&object);
                });
            }
        }
    });
}

fn poll_raw_level_sources(engine: &mut Engine, shared: &SharedState) {
    struct Update {
        object: ObjectId,
        levels: Vec<f32>,
        peak: f64,
        count: i64,
        error: String,
        running: Option<bool>,
        exit: Option<(f64, bool)>,
    }
    let updates: Vec<Update> = {
        let mut state = shared.borrow_mut();
        let state = &mut *state;
        let raw_processes = &mut state.services.raw_processes;
        let raw_fallbacks = &mut state.services.raw_fallbacks;
        let raw_levels = &mut state.raw_levels;
        let mut updates = Vec::new();
        let mut objects: Vec<ObjectId> = raw_processes.keys().copied().collect();
        objects.extend(raw_fallbacks.keys().copied());
        for object in objects {
            let mut changed = false;
            let mut exited = None;
            let mut error = String::new();
            if let Some(process) = raw_processes.get_mut(&object) {
                let snapshot = process.snapshot();
                let alive = process.is_running();
                if let Some(model) = raw_levels.get_mut(&object) {
                    if !snapshot.levels.is_empty()
                        && model.feed_normalized(&snapshot.levels, snapshot.frame_count)
                    {
                        changed = true;
                    }
                    if !alive {
                        error = format!(
                            "audio level command exited (status {})",
                            snapshot.exit_code.unwrap_or(-1)
                        );
                        model.set_error(error.clone());
                        model.child_exited();
                        exited = Some((snapshot.exit_code.unwrap_or(-1) as f64, true));
                        changed = true;
                    }
                }
                if !alive {
                    raw_processes.remove(&object);
                }
            } else if let Some(fallback) = raw_fallbacks.get_mut(&object) {
                // Gate synthetic fallback frames to the source's framerate.
                // Previously a frame was fabricated on *every* engine flush
                // (initial load flushes included), each one setting `levels`
                // and incrementing `frameCount`, which dirtied every bound
                // visualizer binding and made startup cost seconds.
                let now = engine.clock_ms();
                let due = match raw_levels.get(&object) {
                    Some(model) => {
                        let interval = if fallback.framerate > 0 {
                            1000.0 / fallback.framerate as f64
                        } else {
                            33.0
                        };
                        match model.last_frame_clock() {
                            Some(last) => now - last >= interval,
                            None => true,
                        }
                    }
                    None => false,
                };
                if due {
                    let frame = fallback.next_frame();
                    if let Some(model) = raw_levels.get_mut(&object) {
                        model.set_last_frame_clock(now);
                        let count = model.frame_count() + 1;
                        model.feed_normalized(&frame, count);
                        changed = true;
                    }
                }
            }
            if changed {
                if let Some(model) = raw_levels.get(&object) {
                    updates.push(Update {
                        object,
                        levels: model.levels().to_vec(),
                        peak: model.peak(),
                        count: model.frame_count(),
                        error: model.error().to_string(),
                        running: if exited.is_some() { Some(false) } else { None },
                        exit: exited,
                    });
                }
                let _ = error;
            }
        }
        updates
    };
    for update in updates {
        let _ = engine.set_property(
            update.object,
            "levels",
            QmlValue::Array(
                update
                    .levels
                    .into_iter()
                    .map(|v| QmlValue::Number(v as f64))
                    .collect(),
            ),
        );
        let _ = engine.set_property(update.object, "peak", QmlValue::Number(update.peak));
        let _ = engine.set_property(
            update.object,
            "frameCount",
            QmlValue::Number(update.count as f64),
        );
        let _ = engine.set_property(
            update.object,
            "errorString",
            QmlValue::String(update.error),
        );
        let _ = engine.emit_signal(update.object, "levelsChanged", Vec::new());
        if let Some((code, crashed)) = update.exit {
            if let Some(running) = update.running {
                let _ = engine.set_property(update.object, "running", QmlValue::Bool(running));
            }
            let _ = engine.emit_signal(
                update.object,
                "exited",
                vec![QmlValue::Number(code), QmlValue::Bool(crashed)],
            );
        }
    }
}

/// Drains queued backend events and applies them to QML objects.
pub fn poll_service_events(engine: &mut Engine, shared: &SharedState) {
    let events: Vec<ServiceEvent> = {
        let mut state = shared.borrow_mut();
        let mut events = std::mem::take(&mut state.services.pending_events);
        if let Some(rx) = &state.services.event_rx {
            events.extend(rx.try_iter());
        }
        events
    };
    for event in events {
        apply_service_event(engine, shared, event);
    }
    let greetd_events = {
        let mut state = shared.borrow_mut();
        let wire = state
            .services
            .greetd_wire_rx
            .as_ref()
            .map(|rx| rx.try_iter().collect::<Vec<_>>())
            .unwrap_or_default();
        for item in wire {
            match item {
                GreetdWireEvent::Event(event) => {
                    match &event {
                        GreetdEvent::StateChanged(new_state) => {
                            state.services.greetd_state = *new_state;
                        }
                        GreetdEvent::UserChanged(user) => {
                            state.services.greetd_user = user.clone();
                        }
                        _ => {}
                    }
                    state.services.greetd_events.push(event);
                }
                GreetdWireEvent::Error(error) => {
                    state.services.errors.push(format!("greetd: {error}"));
                    state
                        .services
                        .greetd_events
                        .push(GreetdEvent::Error { error });
                }
            }
        }
        if state.services.greetd_events.is_empty() {
            None
        } else if let Some(object) = state.services.greetd {
            Some(object)
        } else {
            None
        }
    };
    if let Some(object) = greetd_events {
        apply_greetd_events(engine, object, shared);
    }
    crate::parity::poll_live_auth(engine, shared);
}

fn model_values(values: Vec<QmlValue>) -> QmlValue {
    model_with(values)
}

fn emit(engine: &mut Engine, object: ObjectId, signal: &str, args: Vec<QmlValue>) {
    let _ = engine.emit_signal(object, signal, args);
}

fn set_value(engine: &mut Engine, object: ObjectId, name: &str, value: QmlValue) {
    let _ = engine.set_property(object, name, value);
}

fn apply_service_event(engine: &mut Engine, shared: &SharedState, event: ServiceEvent) {
    match event {
        ServiceEvent::Error { service, message } => {
            shared
                .borrow_mut()
                .services
                .errors
                .push(format!("{service}: {message}"));
        }
        ServiceEvent::Mpris(players) => apply_mpris(engine, shared, players),
        ServiceEvent::UPower(snapshot) => apply_upower(engine, shared, snapshot),
        ServiceEvent::Tray(snapshot) => apply_tray(engine, shared, snapshot),
        ServiceEvent::Network(snapshot) => apply_network(engine, shared, snapshot),
        ServiceEvent::Bluetooth(snapshot) => apply_bluetooth(engine, shared, snapshot),
        ServiceEvent::PipeWire(snapshot) => apply_pipewire(engine, shared, snapshot),
        ServiceEvent::Notifications(snapshot) => {
            apply_notifications(engine, shared, snapshot);
        }
    }
}

// ---------------------------------------------------------------------------
// MPRIS
// ---------------------------------------------------------------------------

fn install_mpris_player_methods(
    engine: &mut Engine,
    object: ObjectId,
    shared: SharedState,
    bus_name: String,
) {
    let commands: [(&str, fn(&[QmlValue]) -> Option<kani_shell::services::MprisCommand>); 7] = [
        ("play", |_| Some(kani_shell::services::MprisCommand::Play)),
        ("pause", |_| Some(kani_shell::services::MprisCommand::Pause)),
        ("stop", |_| Some(kani_shell::services::MprisCommand::Stop)),
        ("next", |_| Some(kani_shell::services::MprisCommand::Next)),
        ("previous", |_| Some(kani_shell::services::MprisCommand::Previous)),
        ("playPause", |_| Some(kani_shell::services::MprisCommand::PlayPause)),
        ("togglePlaying", |_| Some(kani_shell::services::MprisCommand::PlayPause)),
    ];
    for (name, map) in commands {
        let shared = shared.clone();
        let bus = bus_name.clone();
        engine.register_native_method(object, name, move |engine, object, args| {
            if let Some(command) = map(args) {
                let sent = shared
                    .borrow()
                    .services
                    .send_command(LiveCommand::Mpris {
                        bus_name: bus.clone(),
                        command,
                    });
                if !sent {
                    // Isolated/local fallback updates the model directly.
                    match name {
                        "play" => {
                            let _ = engine.set_property(object, "isPlaying", QmlValue::Bool(true));
                            let _ = engine.set_property(object, "playbackState", QmlValue::Number(1.0));
                            emit(engine, object, "playbackStateChanged", Vec::new());
                        }
                        "pause" | "stop" => {
                            let _ = engine.set_property(object, "isPlaying", QmlValue::Bool(false));
                            let _ = engine.set_property(
                                object,
                                "playbackState",
                                QmlValue::Number(if name == "pause" { 2.0 } else { 0.0 }),
                            );
                            emit(engine, object, "playbackStateChanged", Vec::new());
                        }
                        "playPause" | "togglePlaying" => {
                            let playing = engine
                                .get_property(object, "isPlaying")
                                .ok()
                                .map(|value| value.is_truthy())
                                .unwrap_or(false);
                            let _ = engine.set_property(object, "isPlaying", QmlValue::Bool(!playing));
                            let _ = engine.set_property(
                                object,
                                "playbackState",
                                QmlValue::Number(if !playing { 1.0 } else { 2.0 }),
                            );
                            emit(engine, object, "playbackStateChanged", Vec::new());
                        }
                        _ => {}
                    }
                }
            }
            Ok(QmlValue::Undefined)
        });
    }
    {
        let shared = shared.clone();
        let bus = bus_name.clone();
        engine.register_native_method(object, "seek", move |_engine, _object, args| {
            let offset = args.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as i64;
            shared.borrow().services.send_command(LiveCommand::Mpris {
                bus_name: bus.clone(),
                command: kani_shell::services::MprisCommand::Seek(offset),
            });
            Ok(QmlValue::Undefined)
        });
    }
    {
        let shared = shared.clone();
        let bus = bus_name.clone();
        engine.register_native_method(object, "setPosition", move |_engine, _object, args| {
            let track_id = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let position = args.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0) as i64;
            shared.borrow().services.send_command(LiveCommand::Mpris {
                bus_name: bus.clone(),
                command: kani_shell::services::MprisCommand::SetPosition {
                    track_id,
                    position_us: position,
                },
            });
            Ok(QmlValue::Undefined)
        });
    }
}

fn variant_to_qml(value: &kani_shell::services::VariantValue) -> QmlValue {
    use kani_shell::services::VariantValue;
    match value {
        VariantValue::String(v) => QmlValue::String(v.clone()),
        VariantValue::Bool(v) => QmlValue::Bool(*v),
        VariantValue::Int(v) => QmlValue::Number(*v as f64),
        VariantValue::UInt(v) => QmlValue::Number(*v as f64),
        VariantValue::Double(v) => QmlValue::Number(*v),
        VariantValue::StringList(values) => {
            QmlValue::Array(values.iter().cloned().map(QmlValue::String).collect())
        }
        VariantValue::Other(v) => QmlValue::String(v.clone()),
    }
}

fn apply_mpris(
    engine: &mut Engine,
    shared: &SharedState,
    players: Vec<kani_shell::services::MprisPlayerModel>,
) {
    let singleton = shared.borrow().services.mpris;
    let current_names: Vec<String> = players.iter().map(|p| p.bus_name.clone()).collect();
    let stale: Vec<(String, ObjectId)> = {
        let mut state = shared.borrow_mut();
        let stale: Vec<(String, ObjectId)> = state
            .services
            .mpris_objects
            .iter()
            .filter(|(name, _)| !current_names.contains(name))
            .map(|(name, id)| (name.clone(), *id))
            .collect();
        for pair in &stale {
            state.services.mpris_objects.remove(&pair.0);
        }
        stale
    };
    for (_, object) in stale {
        engine.destroy_object(object);
    }
    let mut values = Vec::new();
    let mut active: Option<ObjectId> = None;
    for player in &players {
        let object = {
            let mut state = shared.borrow_mut();
            if let Some(object) = state.services.mpris_objects.get(&player.bus_name) {
                *object
            } else {
                let object = engine.create_object("MprisPlayer", None);
                install_mpris_player_methods(
                    engine,
                    object,
                    shared.clone(),
                    player.bus_name.clone(),
                );
                state
                    .services
                    .mpris_objects
                    .insert(player.bus_name.clone(), object);
                object
            }
        };
        let previous_is_playing = engine
            .get_property(object, "isPlaying")
            .ok()
            .map(|v| v.is_truthy());
        let previous_title = engine
            .get_property(object, "trackTitle")
            .ok()
            .and_then(|v| match v {
                QmlValue::String(s) => Some(s),
                _ => None,
            });
        let previous_status = engine
            .get_property(object, "playbackState")
            .ok()
            .and_then(|v| v.as_f64());
        let playback = match player.playback_status {
            kani_shell::services::PlaybackStatus::Playing => 1.0,
            kani_shell::services::PlaybackStatus::Paused => 2.0,
            kani_shell::services::PlaybackStatus::Stopped => 0.0,
        };
        let loop_state = match player.loop_status {
            kani_shell::services::LoopStatus::Track => 1.0,
            kani_shell::services::LoopStatus::Playlist => 2.0,
            kani_shell::services::LoopStatus::None => 0.0,
        };
        let is_playing = matches!(
            player.playback_status,
            kani_shell::services::PlaybackStatus::Playing
        );
        let length_ms = player.metadata.length_ms().unwrap_or(0) as f64;
        let position_ms = player.position_at(now_ms()) as f64 / 1000.0;
        set_value(engine, object, "identity", s(&player.identity));
        set_value(engine, object, "ready", b(player.ready));
        set_value(engine, object, "rate", n(player.rate));
        set_value(engine, object, "volume", n(player.volume));
        set_value(engine, object, "volumeSupported", b(player.can_control));
        set_value(engine, object, "trackArtists", s(&player.metadata.artist_line()));
        set_value(
            engine,
            object,
            "trackAlbumArtist",
            s(&player
                .metadata
                .album
                .clone()
                .unwrap_or_default()),
        );
        set_value(engine, object, "canQuit", b(player.can_quit));
        set_value(engine, object, "canRaise", b(player.can_raise));
        set_value(
            engine,
            object,
            "desktopEntry",
            s(player.desktop_entry.as_deref().unwrap_or("")),
        );
        set_value(engine, object, "dbusName", s(&player.bus_name));
        set_value(engine, object, "busName", s(&player.bus_name));
        set_value(engine, object, "playbackState", n(playback));
        set_value(engine, object, "playbackStatus", n(playback));
        set_value(engine, object, "isPlaying", b(is_playing));
        set_value(
            engine,
            object,
            "canTogglePlaying",
            b(player.can_play || player.can_pause),
        );
        set_value(engine, object, "canPlay", b(player.can_play));
        set_value(engine, object, "canPause", b(player.can_pause));
        set_value(engine, object, "canGoNext", b(player.can_go_next));
        set_value(engine, object, "canGoPrevious", b(player.can_go_previous));
        set_value(engine, object, "canSeek", b(player.can_seek));
        set_value(engine, object, "canControl", b(player.can_control));
        set_value(
            engine,
            object,
            "trackTitle",
            s(player.metadata.title.as_deref().unwrap_or("")),
        );
        set_value(engine, object, "trackArtist", s(&player.metadata.artist_line()));
        set_value(
            engine,
            object,
            "trackAlbum",
            s(player.metadata.album.as_deref().unwrap_or("")),
        );
        set_value(
            engine,
            object,
            "trackArtUrl",
            s(player.metadata.art_url.as_deref().unwrap_or("")),
        );
        set_value(
            engine,
            object,
            "trackId",
            s(player.metadata.track_id.as_deref().unwrap_or("")),
        );
        set_value(engine, object, "length", n(length_ms));
        set_value(
            engine,
            object,
            "lengthSupported",
            b(player.metadata.length_us.is_some()),
        );
        set_value(engine, object, "position", n(position_ms));
        set_value(engine, object, "positionSupported", b(player.can_seek));
        set_value(engine, object, "seekable", b(player.can_seek));
        set_value(engine, object, "loopState", n(loop_state));
        set_value(engine, object, "loopSupported", b(player.can_control));
        set_value(engine, object, "shuffle", b(player.shuffle));
        set_value(engine, object, "shuffleSupported", b(player.can_control));
        set_value(engine, object, "hasVideo", b(false));
        let mut metadata = BTreeMap::new();
        if let Some(title) = &player.metadata.title {
            metadata.insert("title".into(), QmlValue::String(title.clone()));
        }
        if !player.metadata.artists.is_empty() {
            metadata.insert(
                "artist".into(),
                QmlValue::String(player.metadata.artist_line()),
            );
        }
        if let Some(album) = &player.metadata.album {
            metadata.insert("album".into(), QmlValue::String(album.clone()));
        }
        if let Some(art) = &player.metadata.art_url {
            metadata.insert("artUrl".into(), QmlValue::String(art.clone()));
        }
        if let Some(track) = &player.metadata.track_id {
            metadata.insert("trackId".into(), QmlValue::String(track.clone()));
        }
        if let Some(length) = player.metadata.length_ms() {
            metadata.insert("length".into(), QmlValue::Number(length as f64));
        }
        set_value(engine, object, "metadata", QmlValue::Map(metadata));
        if previous_is_playing != Some(is_playing) {
            emit(engine, object, "playbackStateChanged", Vec::new());
        }
        if previous_title != player.metadata.title {
            emit(engine, object, "trackTitleChanged", Vec::new());
            emit(engine, object, "metadataChanged", Vec::new());
        }
        if previous_status != Some(playback) {
            emit(engine, object, "playbackStateChanged", Vec::new());
        }
        if is_playing && active.is_none() {
            active = Some(object);
        }
        if active.is_none() {
            active = Some(object);
        }
        values.push(QmlValue::Object(object));
    }
    if let Some(singleton) = singleton {
        set_value(engine, singleton, "players", model_values(values));
        set_value(
            engine,
            singleton,
            "activePlayer",
            active
                .map(QmlValue::Object)
                .unwrap_or(QmlValue::Null),
        );
    }
    let _ = variant_to_qml;
}

// ---------------------------------------------------------------------------
// UPower + PowerProfiles
// ---------------------------------------------------------------------------

fn apply_upower(engine: &mut Engine, shared: &SharedState, snapshot: UPowerSnapshot) {
    let (upower, display_slot, profiles_slot) = {
        let state = shared.borrow();
        (
            state.services.upower,
            state.services.upower_display,
            state.services.power_profiles,
        )
    };
    let current: Vec<String> = snapshot.model.devices.keys().cloned().collect();
    let stale: Vec<(String, ObjectId)> = {
        let mut state = shared.borrow_mut();
        let stale: Vec<(String, ObjectId)> = state
            .services
            .upower_devices
            .iter()
            .filter(|(path, _)| !current.contains(path))
            .map(|(path, id)| (path.clone(), *id))
            .collect();
        for pair in &stale {
            state.services.upower_devices.remove(&pair.0);
        }
        stale
    };
    for (_, object) in stale {
        engine.destroy_object(object);
    }
    let mut device_values = Vec::new();
    for (path, device) in &snapshot.model.devices {
        let object = {
            let mut state = shared.borrow_mut();
            if let Some(object) = state.services.upower_devices.get(path) {
                *object
            } else {
                let object = engine.create_object("UPowerDevice", None);
                state.services.upower_devices.insert(path.clone(), object);
                object
            }
        };
        set_value(engine, object, "path", s(path));
        set_value(engine, object, "model", s(&device.model));
        set_value(engine, object, "nativePath", s(&device.native_path));
        set_value(engine, object, "name", s(&device.model));
        set_value(engine, object, "percentage", n(device.percentage));
        set_value(engine, object, "state", n(device.state as u32 as f64));
        set_value(engine, object, "type", n(2.0));
        set_value(engine, object, "isPresent", b(device.is_present));
        set_value(engine, object, "ready", b(true));
        set_value(engine, object, "timeToEmpty", n(device.time_to_empty_s as f64));
        set_value(engine, object, "timeToFull", n(device.time_to_full_s as f64));
        set_value(engine, object, "energy", n(device.energy));
        set_value(engine, object, "energyFull", n(device.energy_full));
        set_value(engine, object, "energyRate", n(device.energy_rate));
        set_value(engine, object, "capacity", n(device.capacity));
        set_value(engine, object, "iconName", s(&device.icon_name));
        set_value(engine, object, "powerSupply", b(true));
        set_value(engine, object, "energyCapacity", n(device.energy_full));
        set_value(engine, object, "changeRate", n(device.energy_rate));
        set_value(engine, object, "healthPercentage", n(device.capacity.clamp(0.0, 100.0)));
        set_value(engine, object, "healthSupported", b(device.capacity > 0.0));
        set_value(engine, object, "isLaptopBattery", b(true));
        device_values.push(QmlValue::Object(object));
    }
    let display_object = snapshot
        .model
        .display_device
        .as_deref()
        .and_then(|path| shared.borrow().services.upower_devices.get(path).copied())
        .or_else(|| {
            shared
                .borrow()
                .services
                .upower_devices
                .values()
                .next()
                .copied()
        });
    if let Some(upower) = upower {
        let previous_on_battery = engine
            .get_property(upower, "onBattery")
            .ok()
            .map(|v| v.is_truthy());
        set_value(engine, upower, "onBattery", b(snapshot.model.on_battery));
        set_value(engine, upower, "lidIsClosed", b(snapshot.model.lid_is_closed));
        set_value(
            engine,
            upower,
            "devices",
            model_values(device_values),
        );
        set_value(
            engine,
            upower,
            "percentage",
            n(snapshot.model.percentage().unwrap_or(0.0)),
        );
        set_value(engine, upower, "charging", b(snapshot.model.is_charging()));
        if let Some(object) = display_object {
            set_value(engine, upower, "displayDevice", QmlValue::Object(object));
        } else if let Some(placeholder) = display_slot {
            set_value(engine, upower, "displayDevice", QmlValue::Object(placeholder));
        }
        if previous_on_battery != Some(snapshot.model.on_battery) {
            emit(engine, upower, "onBatteryChanged", Vec::new());
        }
    }
    if let Some(profiles) = profiles_slot {
        let profile = match snapshot.power_profiles.active_profile.as_str() {
            "power-saver" => 0.0,
            "performance" => 2.0,
            "balanced" => 1.0,
            _ => 1.0,
        };
        let previous_profile = engine
            .get_property(profiles, "profile")
            .ok()
            .and_then(|v| v.as_f64());
        set_value(engine, profiles, "profile", n(profile));
        set_value(
            engine,
            profiles,
            "hasPerformanceProfile",
            b(snapshot
                .power_profiles
                .profiles
                .iter()
                .any(|p| p == "performance")),
        );
        set_value(
            engine,
            profiles,
            "degradationReason",
            s(&snapshot.power_profiles.degradation_reason),
        );
        let holds: Vec<QmlValue> = snapshot
            .power_profiles
            .holds
            .iter()
            .map(|(app, prof, reason)| {
                let mut map = BTreeMap::new();
                map.insert("applicationId".into(), QmlValue::String(app.clone()));
                map.insert("profile".into(), QmlValue::String(prof.clone()));
                map.insert("reason".into(), QmlValue::String(reason.clone()));
                QmlValue::Map(map)
            })
            .collect();
        set_value(engine, profiles, "holds", QmlValue::Array(holds));
        if previous_profile != Some(profile) {
            emit(engine, profiles, "profileChanged", Vec::new());
        }
    }
}

// ---------------------------------------------------------------------------
// SystemTray + DBusMenu / QsMenu
// ---------------------------------------------------------------------------

fn qsmenu_entry_to_qml(
    engine: &mut Engine,
    shared: &SharedState,
    entry: &kani_shell::services::QsMenuEntryData,
    service: &str,
    menu_path: &str,
) -> ObjectId {
    let object = engine.create_object("QsMenuEntry", None);
    set_value(engine, object, "text", s(&entry.text));
    set_value(engine, object, "label", s(&entry.text));
    set_value(engine, object, "icon", s(&entry.icon));
    set_value(engine, object, "enabled", b(entry.enabled));
    set_value(engine, object, "visible", b(entry.visible));
    set_value(engine, object, "isSeparator", b(entry.is_separator));
    set_value(engine, object, "separator", b(entry.is_separator));
    set_value(engine, object, "hasChildren", b(entry.has_children));
    set_value(
        engine,
        object,
        "buttonType",
        n(entry.button_type.as_i32() as f64),
    );
    set_value(engine, object, "checkState", n(entry.check_state as f64));
    set_value(engine, object, "checkable", b(entry.button_type != kani_shell::services::QsMenuButtonType::None));
    set_value(engine, object, "checked", b(entry.check_state == 1));
    let children: Vec<QmlValue> = entry
        .children
        .iter()
        .map(|child| {
            QmlValue::Object(qsmenu_entry_to_qml(
                engine, shared, child, service, menu_path,
            ))
        })
        .collect();
    set_value(engine, object, "children", model_values(children));
    {
        let shared = shared.clone();
        let service = service.to_string();
        let menu_path = menu_path.to_string();
        let item_id = entry.id;
        engine.register_native_method(object, "trigger", move |_engine, _object, _args| {
            shared.borrow().services.send_command(LiveCommand::MenuEvent {
                service: service.clone(),
                menu_path: menu_path.clone(),
                item_id,
                event: "clicked".into(),
            });
            Ok(QmlValue::Undefined)
        });
    }
    {
        let shared = shared.clone();
        let service = service.to_string();
        let menu_path = menu_path.to_string();
        let item_id = entry.id;
        engine.register_native_method(object, "sendTriggered", move |_engine, _object, _args| {
            shared.borrow().services.send_command(LiveCommand::MenuEvent {
                service: service.clone(),
                menu_path: menu_path.clone(),
                item_id,
                event: "clicked".into(),
            });
            Ok(QmlValue::Undefined)
        });
    }
    object
}

fn apply_tray(engine: &mut Engine, shared: &SharedState, snapshot: TraySnapshot) {
    let singleton = shared.borrow().services.systemtray;
    let current: Vec<String> = snapshot.items.iter().map(|i| i.id.clone()).collect();
    let stale: Vec<(String, ObjectId, Option<ObjectId>)> = {
        let mut state = shared.borrow_mut();
        let stale: Vec<(String, ObjectId, Option<ObjectId>)> = state
            .services
            .tray_items
            .iter()
            .filter(|(id, _)| !current.contains(id))
            .map(|(id, object)| {
                (
                    id.clone(),
                    *object,
                    state.services.tray_handles.get(id).copied(),
                )
            })
            .collect();
        for pair in &stale {
            state.services.tray_items.remove(&pair.0);
        }
        stale
    };
    for (_id, object, handle) in stale {
        if let Some(handle) = handle {
            engine.destroy_object(handle);
        }
        engine.destroy_object(object);
    }
    let mut item_values = Vec::new();
    for item in &snapshot.items {
        let object = {
            let mut state = shared.borrow_mut();
            if let Some(object) = state.services.tray_items.get(&item.id) {
                *object
            } else {
                let object = engine.create_object("SystemTrayItem", None);
                state.services.tray_items.insert(item.id.clone(), object);
                object
            }
        };
        set_value(engine, object, "id", s(&item.id));
        set_value(engine, object, "title", s(&item.title));
        set_value(engine, object, "status", n(match item.status {
            kani_shell::services::TrayStatus::Passive => 0.0,
            kani_shell::services::TrayStatus::Active => 1.0,
            kani_shell::services::TrayStatus::NeedsAttention => 2.0,
        }));
        set_value(engine, object, "category", n(match item.category {
            kani_shell::services::TrayCategory::Hardware => 0.0,
            kani_shell::services::TrayCategory::SystemServices => 1.0,
            kani_shell::services::TrayCategory::ApplicationStatus => 2.0,
            kani_shell::services::TrayCategory::Communications => 3.0,
        }));
        set_value(engine, object, "icon", s(item.effective_icon()));
        set_value(engine, object, "attentionIcon", s(&item.attention_icon_name));
        set_value(
            engine,
            object,
            "menuPath",
            s(item.menu_path.as_deref().unwrap_or("")),
        );
        set_value(engine, object, "itemIsMenu", b(item.item_is_menu));
        set_value(engine, object, "onlyMenu", b(item.item_is_menu));
        set_value(engine, object, "tooltipTitle", s(&item.tooltip_title));
        set_value(
            engine,
            object,
            "tooltipDescription",
            s(&item.tooltip_description),
        );
        set_value(engine, object, "ready", b(true));
        let menu_path = item.menu_path.clone().unwrap_or_default();
        set_value(engine, object, "hasMenu", b(item.menu_path.is_some()));
        if let Some(menu) = snapshot.menus.get(&item.id) {
            let revision = snapshot.revisions.get(&item.id).copied().unwrap_or(1);
            let qs = kani_shell::services::QsMenuModel::from_menu_item(menu, revision);
            let root_object = qsmenu_entry_to_qml(
                engine,
                shared,
                &qs.root,
                &item.bus_name,
                &menu_path,
            );
            let handle = {
                let mut state = shared.borrow_mut();
                if let Some(handle) = state.services.tray_handles.get(&item.id) {
                    *handle
                } else {
                    let handle = engine.create_object("DBusMenuHandle", None);
                    state.services.tray_handles.insert(item.id.clone(), handle);
                    handle
                }
            };
            set_value(engine, handle, "_service", s(&item.bus_name));
            set_value(engine, handle, "_path", s(&menu_path));
            set_value(engine, handle, "menu", QmlValue::Object(root_object));
            set_value(engine, handle, "revision", n(revision as f64));
            set_value(engine, object, "menu", QmlValue::Object(handle));
            if let Some(singleton) = shared.borrow().services.dbusmenu {
                set_value(engine, singleton, "root", QmlValue::Object(root_object));
                set_value(engine, singleton, "revision", n(revision as f64));
                set_value(engine, singleton, "provided", QmlValue::Bool(true));
            }
        } else if let Some(handle) = shared.borrow().services.tray_handles.get(&item.id).copied()
        {
            set_value(engine, object, "menu", QmlValue::Object(handle));
            set_value(engine, handle, "menu", QmlValue::Null);
        }
        // Wire activation methods to the live worker.
        {
            let shared = shared.clone();
            let service = item.bus_name.clone();
            let path = item.object_path.clone();
            engine.register_native_method(object, "activate", move |_engine, _object, _args| {
                shared.borrow().services.send_command(LiveCommand::TrayActivate {
                    service: service.clone(),
                    path: path.clone(),
                    secondary: false,
                    x: 0,
                    y: 0,
                });
                Ok(QmlValue::Undefined)
            });
        }
        {
            let shared = shared.clone();
            let service = item.bus_name.clone();
            let path = item.object_path.clone();
            engine.register_native_method(
                object,
                "secondaryActivate",
                move |_engine, _object, _args| {
                    shared.borrow().services.send_command(LiveCommand::TrayActivate {
                        service: service.clone(),
                        path: path.clone(),
                        secondary: true,
                        x: 0,
                        y: 0,
                    });
                    Ok(QmlValue::Undefined)
                },
            );
        }
        {
            let shared = shared.clone();
            let service = item.bus_name.clone();
            let path = item.object_path.clone();
            engine.register_native_method(object, "scroll", move |_engine, _object, args| {
                let delta = args.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as i32;
                let horizontal = args.get(1).map(QmlValue::is_truthy).unwrap_or(false);
                shared.borrow().services.send_command(LiveCommand::TrayScroll {
                    service: service.clone(),
                    path: path.clone(),
                    delta,
                    horizontal,
                });
                Ok(QmlValue::Undefined)
            });
        }
        item_values.push(QmlValue::Object(object));
    }
    if let Some(singleton) = singleton {
        set_value(engine, singleton, "items", model_values(item_values));
    }
}

// ---------------------------------------------------------------------------
// NetworkManager
// ---------------------------------------------------------------------------

fn apply_network(engine: &mut Engine, shared: &SharedState, snapshot: NetworkSnapshot) {
    let (networking, network_manager) = {
        let state = shared.borrow();
        (state.services.networking, state.services.network_manager)
    };
    let current_devices: Vec<String> = snapshot
        .devices
        .iter()
        .map(|device| device.path.clone())
        .collect();
    let stale: Vec<(String, ObjectId)> = {
        let mut state = shared.borrow_mut();
        let stale: Vec<(String, ObjectId)> = state
            .services
            .network_devices
            .iter()
            .filter(|(path, _)| !current_devices.contains(path))
            .map(|(path, id)| (path.clone(), *id))
            .collect();
        for pair in &stale {
            state.services.network_devices.remove(&pair.0);
        }
        stale
    };
    for (_, object) in stale {
        engine.destroy_object(object);
    }
    let current_aps: Vec<String> = snapshot
        .devices
        .iter()
        .flat_map(|device| device.networks.iter().map(|ap| ap.path.clone()))
        .collect();
    let stale_aps: Vec<(String, ObjectId)> = {
        let mut state = shared.borrow_mut();
        let stale: Vec<(String, ObjectId)> = state
            .services
            .network_networks
            .iter()
            .filter(|(path, _)| !current_aps.contains(path))
            .map(|(path, id)| (path.clone(), *id))
            .collect();
        for pair in &stale {
            state.services.network_networks.remove(&pair.0);
        }
        stale
    };
    for (_, object) in stale_aps {
        engine.destroy_object(object);
    }
    let mut device_values = Vec::new();
    let mut all_networks = Vec::new();
    for device in &snapshot.devices {
        let object = {
            let mut state = shared.borrow_mut();
            if let Some(object) = state.services.network_devices.get(&device.path) {
                *object
            } else {
                let object = engine.create_object("NetworkDevice", None);
                state.services.network_devices.insert(device.path.clone(), object);
                object
            }
        };
        let quickshell_type = if device.wifi {
            1.0
        } else if device.device_type == 1 {
            2.0
        } else {
            0.0
        };
        let connected = device.state == 100 || !device.active_connection.is_empty();
        set_value(engine, object, "name", s(&device.interface));
        set_value(engine, object, "address", s(&device.ip4));
        set_value(engine, object, "type", n(quickshell_type));
        set_value(engine, object, "state", n(device.state as f64));
        set_value(engine, object, "connected", b(connected));
        set_value(engine, object, "wireless", b(device.wifi));
        set_value(engine, object, "nmManaged", b(true));
        set_value(engine, object, "autoconnect", b(true));
        set_value(engine, object, "dbusPath", s(&device.path));
        set_value(engine, object, "hasLink", b(connected));
        let mut device_ap_values = Vec::new();
        for ap in &device.networks {
            let ap_object = {
                let mut state = shared.borrow_mut();
                if let Some(object) = state.services.network_networks.get(&ap.path) {
                    *object
                } else {
                    let object = engine.create_object("WifiNetwork", None);
                    state.services.network_networks.insert(ap.path.clone(), object);
                    object
                }
            };
            set_value(engine, ap_object, "name", s(&ap.ssid));
            set_value(engine, ap_object, "ssid", s(&ap.ssid));
            set_value(engine, ap_object, "signalStrength", n(ap.strength as f64));
            set_value(engine, ap_object, "strength", n(ap.strength as f64));
            set_value(engine, ap_object, "security", n(ap.security as f64));
            set_value(engine, ap_object, "mode", n(ap.mode as f64));
            set_value(engine, ap_object, "active", b(ap.active));
            set_value(engine, ap_object, "connected", b(ap.active));
            set_value(engine, ap_object, "dbusPath", s(&ap.path));
            set_value(engine, ap_object, "type", s("wifi"));
            // Wire connect/connectWithPsk methods.
            let shared_connect = shared.clone();
            let device_path = device.path.clone();
            let ap_path = ap.path.clone();
            let ssid = ap.ssid.clone();
            engine.register_native_method(
                ap_object,
                "connect",
                move |_engine, _object, _args| {
                    shared_connect
                        .borrow()
                        .services
                        .send_command(LiveCommand::NetworkConnect {
                            device_path: device_path.clone(),
                            ap_path: ap_path.clone(),
                            ssid: ssid.clone(),
                            psk: None,
                        });
                    Ok(QmlValue::Undefined)
                },
            );
            let shared_psk = shared.clone();
            let device_path = device.path.clone();
            let ap_path = ap.path.clone();
            let ssid = ap.ssid.clone();
            engine.register_native_method(
                ap_object,
                "connectWithPsk",
                move |_engine, _object, args| {
                    let psk = args.first().map(QmlValue::to_js_string);
                    shared_psk
                        .borrow()
                        .services
                        .send_command(LiveCommand::NetworkConnect {
                            device_path: device_path.clone(),
                            ap_path: ap_path.clone(),
                            ssid: ssid.clone(),
                            psk,
                        });
                    Ok(QmlValue::Undefined)
                },
            );
            let shared_forget = shared.clone();
            let device_path = device.path.clone();
            let ssid_forget = ap.ssid.clone();
            engine.register_native_method(ap_object, "forget", move |_engine, _object, _args| {
                let sent = shared_forget
                    .borrow()
                    .services
                    .send_command(LiveCommand::NetworkForget {
                        ssid: ssid_forget.clone(),
                    });
                if !sent {
                    let _ = &device_path;
                }
                Ok(QmlValue::Undefined)
            });
            device_ap_values.push(QmlValue::Object(ap_object));
            all_networks.push(QmlValue::Object(ap_object));
        }
        let networks_model = model_values(device_ap_values);
        if device.wifi {
            set_value(engine, object, "networks", networks_model.clone());
            set_value(engine, object, "scannerEnabled", b(snapshot.wifi_enabled));
            set_value(engine, object, "mode", n(2.0));
        } else {
            set_value(engine, object, "networks", empty_model());
        }
        // Device methods.
        {
            let shared = shared.clone();
            let device_path = device.path.clone();
            engine.register_native_method(object, "scan", move |_engine, _object, _args| {
                shared
                    .borrow()
                    .services
                    .send_command(LiveCommand::NetworkScan {
                        device_path: device_path.clone(),
                    });
                Ok(QmlValue::Undefined)
            });
        }
        {
            let shared = shared.clone();
            let active_path = device.active_connection.clone();
            engine.register_native_method(
                object,
                "disconnect",
                move |_engine, _object, _args| {
                    shared
                        .borrow()
                        .services
                        .send_command(LiveCommand::NetworkDisconnect {
                            active_path: active_path.clone(),
                        });
                    Ok(QmlValue::Undefined)
                },
            );
        }
        device_values.push(QmlValue::Object(object));
    }
    // Also expose Network objects for connection profiles.
    let mut network_values = Vec::new();
    for setting in &snapshot.settings {
        let object = engine.create_object("NMSettings", None);
        set_value(engine, object, "id", s(&setting.id));
        set_value(engine, object, "uuid", s(&setting.uuid));
        set_value(engine, object, "dbusPath", s(&setting.path));
        network_values.push(QmlValue::Object(object));
    }
    for connection in &snapshot.connections {
        let object = engine.create_object("NetworkConnection", None);
        set_value(engine, object, "id", s(&connection.id));
        set_value(engine, object, "uuid", s(&connection.uuid));
        set_value(engine, object, "type", s(&connection.connection_type));
        set_value(engine, object, "state", n(connection.state as u32 as f64));
        set_value(engine, object, "active", b(connection.active));
        set_value(engine, object, "ipv4", s(connection.ipv4.as_deref().unwrap_or("")));
        network_values.push(QmlValue::Object(object));
    }
    for singleton in [networking, network_manager].into_iter().flatten() {
        set_value(engine, singleton, "wifiEnabled", b(snapshot.wifi_enabled));
        set_value(
            engine,
            singleton,
            "wifiHardwareEnabled",
            b(snapshot.wifi_hardware_enabled),
        );
        set_value(engine, singleton, "connectivity", n(snapshot.connectivity as f64));
        set_value(engine, singleton, "devices", model_values(device_values.clone()));
        set_value(engine, singleton, "networks", model_values(all_networks.clone()));
        set_value(engine, singleton, "backend", n(if snapshot.available { 1.0 } else { 0.0 }));
    }
    let _ = network_values;
}

// ---------------------------------------------------------------------------
// Bluetooth
// ---------------------------------------------------------------------------

fn apply_bluetooth(engine: &mut Engine, shared: &SharedState, snapshot: BluetoothSnapshot) {
    let singleton = shared.borrow().services.bluetooth;
    let current_adapters: Vec<String> = snapshot
        .adapters
        .iter()
        .map(|adapter| adapter.path.clone())
        .collect();
    let stale_adapters: Vec<(String, ObjectId)> = {
        let mut state = shared.borrow_mut();
        let stale: Vec<(String, ObjectId)> = state
            .services
            .bluetooth_adapters
            .iter()
            .filter(|(path, _)| !current_adapters.contains(path))
            .map(|(path, id)| (path.clone(), *id))
            .collect();
        for pair in &stale {
            state.services.bluetooth_adapters.remove(&pair.0);
        }
        stale
    };
    for (_, object) in stale_adapters {
        engine.destroy_object(object);
    }
    let current_devices: Vec<String> = snapshot
        .devices
        .iter()
        .map(|device| device.path.clone())
        .collect();
    let stale_devices: Vec<(String, ObjectId)> = {
        let mut state = shared.borrow_mut();
        let stale: Vec<(String, ObjectId)> = state
            .services
            .bluetooth_devices
            .iter()
            .filter(|(path, _)| !current_devices.contains(path))
            .map(|(path, id)| (path.clone(), *id))
            .collect();
        for pair in &stale {
            state.services.bluetooth_devices.remove(&pair.0);
        }
        stale
    };
    for (_, object) in stale_devices {
        engine.destroy_object(object);
    }
    let mut adapter_values = Vec::new();
    for adapter in &snapshot.adapters {
        let object = {
            let mut state = shared.borrow_mut();
            if let Some(object) = state.services.bluetooth_adapters.get(&adapter.path) {
                *object
            } else {
                let object = engine.create_object("BluetoothAdapter", None);
                state
                    .services
                    .bluetooth_adapters
                    .insert(adapter.path.clone(), object);
                object
            }
        };
        set_value(engine, object, "path", s(&adapter.path));
        set_value(engine, object, "dbusPath", s(&adapter.path));
        set_value(engine, object, "address", s(&adapter.address));
        set_value(engine, object, "name", s(&adapter.name));
        set_value(engine, object, "alias", s(&adapter.name));
        set_value(engine, object, "enabled", b(adapter.powered));
        set_value(engine, object, "state", n(if adapter.powered { 1.0 } else { 0.0 }));
        set_value(engine, object, "discovering", b(adapter.discovering));
        set_value(engine, object, "discoverable", b(adapter.discoverable));
        set_value(engine, object, "pairable", b(adapter.pairable));
        let adapter_devices: Vec<QmlValue> = snapshot
            .devices
            .iter()
            .filter(|device| device.adapter == adapter.path)
            .filter_map(|device| {
                shared
                    .borrow()
                    .services
                    .bluetooth_devices
                    .get(&device.path)
                    .copied()
                    .map(QmlValue::Object)
            })
            .collect();
        set_value(engine, object, "devices", model_values(adapter_devices));
        {
            let shared = shared.clone();
            let path = adapter.path.clone();
            engine.register_native_method(object, "setEnabled", move |_engine, _object, args| {
                let powered = args.first().map(QmlValue::is_truthy).unwrap_or(false);
                shared
                    .borrow()
                    .services
                    .send_command(LiveCommand::BluetoothSetPowered {
                        adapter: path.clone(),
                        powered,
                    });
                Ok(QmlValue::Undefined)
            });
        }
        {
            let shared = shared.clone();
            let path = adapter.path.clone();
            engine.register_native_method(
                object,
                "startDiscovery",
                move |_engine, _object, _args| {
                    shared
                        .borrow()
                        .services
                        .send_command(LiveCommand::BluetoothStartDiscovery {
                            adapter: path.clone(),
                        });
                    Ok(QmlValue::Undefined)
                },
            );
        }
        {
            let shared = shared.clone();
            let path = adapter.path.clone();
            engine.register_native_method(
                object,
                "stopDiscovery",
                move |_engine, _object, _args| {
                    shared
                        .borrow()
                        .services
                        .send_command(LiveCommand::BluetoothStopDiscovery {
                            adapter: path.clone(),
                        });
                    Ok(QmlValue::Undefined)
                },
            );
        }
        adapter_values.push(QmlValue::Object(object));
    }
    let mut device_values = Vec::new();
    for device in &snapshot.devices {
        let object = {
            let mut state = shared.borrow_mut();
            if let Some(object) = state.services.bluetooth_devices.get(&device.path) {
                *object
            } else {
                let object = engine.create_object("BluetoothDevice", None);
                state
                    .services
                    .bluetooth_devices
                    .insert(device.path.clone(), object);
                object
            }
        };
        let adapter_object = shared
            .borrow()
            .services
            .bluetooth_adapters
            .get(&device.adapter)
            .copied();
        set_value(engine, object, "path", s(&device.path));
        set_value(engine, object, "dbusPath", s(&device.path));
        set_value(engine, object, "address", s(&device.address));
        set_value(engine, object, "name", s(&device.name));
        set_value(engine, object, "alias", s(&device.alias));
        set_value(engine, object, "deviceName", s(&device.name));
        set_value(engine, object, "icon", s(&device.icon));
        set_value(engine, object, "paired", b(device.paired));
        set_value(engine, object, "bonded", b(device.paired));
        set_value(engine, object, "trusted", b(device.trusted));
        set_value(engine, object, "connected", b(device.connected));
        set_value(engine, object, "blocked", b(device.blocked));
        set_value(engine, object, "pairing", b(false));
        set_value(
            engine,
            object,
            "batteryAvailable",
            b(device.battery_percent.is_some()),
        );
        set_value(
            engine,
            object,
            "battery",
            n(device.battery_percent.map(|v| v as f64).unwrap_or(-1.0)),
        );
        set_value(engine, object, "state", n(if device.connected { 1.0 } else { 0.0 }));
        set_value(
            engine,
            object,
            "adapter",
            adapter_object
                .map(QmlValue::Object)
                .unwrap_or(QmlValue::Null),
        );
        for (method, command) in [
            ("connect", "connect"),
            ("disconnect", "disconnect"),
            ("pair", "pair"),
        ] {
            let shared = shared.clone();
            let path = device.path.clone();
            let command = command.to_string();
            engine.register_native_method(object, method, move |_engine, _object, _args| {
                let command = match command.as_str() {
                    "connect" => LiveCommand::BluetoothConnect { device: path.clone() },
                    "disconnect" => LiveCommand::BluetoothDisconnect { device: path.clone() },
                    _ => LiveCommand::BluetoothPair { device: path.clone() },
                };
                shared.borrow().services.send_command(command);
                Ok(QmlValue::Undefined)
            });
        }
        {
            let shared = shared.clone();
            let path = device.path.clone();
            engine.register_native_method(object, "forget", move |_engine, _object, _args| {
                shared
                    .borrow()
                    .services
                    .send_command(LiveCommand::BluetoothForget { device: path.clone() });
                Ok(QmlValue::Undefined)
            });
        }
        for method in ["cancelPairing", "cancelPair"] {
            let shared = shared.clone();
            let path = device.path.clone();
            engine.register_native_method(
                object,
                method,
                move |_engine, _object, _args| {
                    shared
                        .borrow()
                        .services
                        .send_command(LiveCommand::BluetoothDisconnect {
                            device: path.clone(),
                        });
                    Ok(QmlValue::Undefined)
                },
            );
        }
        device_values.push(QmlValue::Object(object));
    }
    if let Some(singleton) = singleton {
        set_value(engine, singleton, "adapters", model_values(adapter_values.clone()));
        set_value(engine, singleton, "devices", model_values(device_values));
        set_value(
            engine,
            singleton,
            "defaultAdapter",
            adapter_values
                .first()
                .cloned()
                .unwrap_or(QmlValue::Null),
        );
        emit(engine, singleton, "deviceChanged", Vec::new());
    }
}

// ---------------------------------------------------------------------------
// PipeWire
// ---------------------------------------------------------------------------

fn pw_node_type_bits(node: &kani_shell::services::PipeWireNode) -> f64 {
    let mut bits = 0u32;
    if node.is_audio() || node.media_class.starts_with("Audio/") || node.media_class.starts_with("Stream/") {
        bits |= 1;
    }
    if node.media_class.starts_with("Video/") {
        bits |= 2;
    }
    if node.is_stream {
        bits |= 4;
    }
    if node.is_source {
        bits |= 8;
    }
    if node.is_sink {
        bits |= 16;
    }
    bits as f64
}

fn property_map_to_qml(map: &BTreeMap<String, String>) -> QmlValue {
    let mut out = BTreeMap::new();
    for (key, value) in map {
        out.insert(key.clone(), QmlValue::String(value.clone()));
    }
    QmlValue::Map(out)
}

fn apply_pipewire(engine: &mut Engine, shared: &SharedState, snapshot: PipeWireSnapshot) {
    let singleton = shared.borrow().services.pipewire;
    {
        let mut state = shared.borrow_mut();
        state.services.last_pipewire = Some(snapshot.clone());
    }
    let node_ids: Vec<u32> = snapshot.nodes.iter().map(|node| node.id).collect();
    let stale_nodes: Vec<(u32, ObjectId)> = {
        let mut state = shared.borrow_mut();
        let stale: Vec<(u32, ObjectId)> = state
            .services
            .pw_nodes
            .iter()
            .filter(|(id, _)| !node_ids.contains(id))
            .map(|(id, obj)| (*id, *obj))
            .collect();
        for pair in &stale {
            state.services.pw_nodes.remove(&pair.0);
        }
        stale
    };
    for (_, object) in stale_nodes {
        engine.destroy_object(object);
    }
    let link_ids: Vec<u32> = snapshot.links.iter().map(|link| link.id).collect();
    let stale_links: Vec<(u32, ObjectId)> = {
        let mut state = shared.borrow_mut();
        let stale: Vec<(u32, ObjectId)> = state
            .services
            .pw_links
            .iter()
            .filter(|(id, _)| !link_ids.contains(id))
            .map(|(id, obj)| (*id, *obj))
            .collect();
        for pair in &stale {
            state.services.pw_links.remove(&pair.0);
        }
        stale
    };
    for (_, object) in stale_links {
        engine.destroy_object(object);
    }
    let mut node_values = Vec::new();
    for node in &snapshot.nodes {
        let object = {
            let mut state = shared.borrow_mut();
            if let Some(object) = state.services.pw_nodes.get(&node.id) {
                *object
            } else {
                let object = engine.create_object("PwNode", None);
                state.services.pw_nodes.insert(node.id, object);
                object
            }
        };
        let audio_object = {
            let existing = engine
                .get_property(object, "audio")
                .ok()
                .and_then(|value| match value {
                    QmlValue::Object(id) => Some(id),
                    _ => None,
                });
            let audio = existing.unwrap_or_else(|| engine.create_object("PwNodeAudio", None));
            set_value(engine, audio, "volume", n(node.volume as f64));
            set_value(engine, audio, "muted", b(node.muted));
            set_value(
                engine,
                audio,
                "volumes",
                QmlValue::Array(
                    node.volumes
                        .iter()
                        .map(|v| QmlValue::Number(*v as f64))
                        .collect(),
                ),
            );
            set_value(
                engine,
                audio,
                "channels",
                QmlValue::Array(
                    (0..node.channels.max(1))
                        .map(|_| QmlValue::Number(0.0))
                        .collect(),
                ),
            );
            // Property listeners dispatch changes to the live PipeWire worker.
            let shared_vol = shared.clone();
            let node_id = node.id;
            engine.register_native_property_listener(
                audio,
                "volume",
                move |_engine, _object, _name, value| {
                    if let Some(volume) = value.as_f64() {
                        let state = shared_vol.borrow();
                        let sent = state.services.send_pipewire(PipeWireRequest::SetVolume {
                            node_id,
                            volume: volume as f32,
                        });
                        if !sent {
                            if let Some(obj) = state.services.pw_nodes.get(&node_id).copied() {
                                let _ = obj;
                            }
                        }
                    }
                },
            );
            let shared_mute = shared.clone();
            let node_id = node.id;
            engine.register_native_property_listener(
                audio,
                "muted",
                move |_engine, _object, _name, value| {
                    shared_mute
                        .borrow()
                        .services
                        .send_pipewire(PipeWireRequest::SetMuted {
                            node_id,
                            muted: value.is_truthy(),
                        });
                },
            );
            audio
        };
        set_value(engine, object, "id", n(node.id as f64));
        set_value(engine, object, "name", s(&node.name));
        set_value(
            engine,
            object,
            "description",
            s(if node.description.is_empty() {
                &node.nick
            } else {
                &node.description
            }),
        );
        set_value(engine, object, "nickname", s(&node.nick));
        set_value(engine, object, "type", n(pw_node_type_bits(node)));
        set_value(engine, object, "audio", QmlValue::Object(audio_object));
        set_value(engine, object, "isStream", b(node.is_stream));
        set_value(engine, object, "isSink", b(node.is_sink));
        set_value(engine, object, "isSource", b(node.is_source));
        set_value(engine, object, "state", s(&node.state));
        set_value(engine, object, "ready", b(true));
        set_value(engine, object, "properties", property_map_to_qml(&node.properties));
        set_value(engine, object, "parent", QmlValue::Null);
        node_values.push((node.id, QmlValue::Object(object)));
    }
    let mut link_values = Vec::new();
    for link in &snapshot.links {
        let object = {
            let mut state = shared.borrow_mut();
            if let Some(object) = state.services.pw_links.get(&link.id) {
                *object
            } else {
                let object = engine.create_object("PwLink", None);
                state.services.pw_links.insert(link.id, object);
                object
            }
        };
        set_value(engine, object, "id", n(link.id as f64));
        set_value(engine, object, "state", n(link.state_enum() as f64));
        let source = link
            .source_node_id
            .and_then(|id| shared.borrow().services.pw_nodes.get(&id).copied());
        let target = link
            .target_node_id
            .and_then(|id| shared.borrow().services.pw_nodes.get(&id).copied());
        set_value(
            engine,
            object,
            "source",
            source.map(QmlValue::Object).unwrap_or(QmlValue::Null),
        );
        set_value(
            engine,
            object,
            "target",
            target.map(QmlValue::Object).unwrap_or(QmlValue::Null),
        );
        set_value(engine, object, "group", QmlValue::Null);
        set_value(engine, object, "properties", property_map_to_qml(&link.properties));
        link_values.push(QmlValue::Object(object));
    }
    if let Some(singleton) = singleton {
        let nodes_qml: Vec<QmlValue> = node_values.iter().map(|(_, v)| v.clone()).collect();
        let default_sink = snapshot
            .default_sink
            .and_then(|id| shared.borrow().services.pw_nodes.get(&id).copied())
            .or_else(|| {
                node_values
                    .iter()
                    .find(|(id, _)| {
                        snapshot
                            .node(*id)
                            .is_some_and(|n| n.class == kani_shell::services::NodeClass::Sink)
                    })
                    .map(|(_, v)| match v {
                        QmlValue::Object(id) => *id,
                        _ => unreachable!(),
                    })
            });
        let default_source = snapshot
            .default_source
            .and_then(|id| shared.borrow().services.pw_nodes.get(&id).copied())
            .or_else(|| {
                node_values
                    .iter()
                    .find(|(id, _)| {
                        snapshot
                            .node(*id)
                            .is_some_and(|n| n.class == kani_shell::services::NodeClass::Source)
                    })
                    .map(|(_, v)| match v {
                        QmlValue::Object(id) => *id,
                        _ => unreachable!(),
                    })
            });
        set_value(engine, singleton, "nodes", model_values(nodes_qml));
        set_value(engine, singleton, "links", model_values(link_values));
        set_value(engine, singleton, "linkGroups", empty_model());
        set_value(
            engine,
            singleton,
            "defaultAudioSink",
            default_sink.map(QmlValue::Object).unwrap_or(QmlValue::Null),
        );
        set_value(
            engine,
            singleton,
            "defaultAudioSource",
            default_source.map(QmlValue::Object).unwrap_or(QmlValue::Null),
        );
        let preferred_sink = snapshot
            .preferred_sink
            .or(snapshot.default_sink)
            .and_then(|id| shared.borrow().services.pw_nodes.get(&id).copied());
        let preferred_source = snapshot
            .preferred_source
            .or(snapshot.default_source)
            .and_then(|id| shared.borrow().services.pw_nodes.get(&id).copied());
        set_value(
            engine,
            singleton,
            "preferredDefaultAudioSink",
            preferred_sink.map(QmlValue::Object).unwrap_or(QmlValue::Null),
        );
        set_value(
            engine,
            singleton,
            "preferredDefaultAudioSource",
            preferred_source.map(QmlValue::Object).unwrap_or(QmlValue::Null),
        );
        set_value(engine, singleton, "ready", b(true));
    }
}

fn register_pipewire_singleton_methods(
    engine: &mut Engine,
    pipewire: ObjectId,
    shared: SharedState,
) {
    for (method, request) in [
        ("setVolume", "volume"),
        ("setMuted", "mute"),
        ("setDefaultSink", "default_volume"),
        ("setDefaultSource", "default_mute"),
    ] {
        let shared = shared.clone();
        engine.register_native_method(pipewire, method, move |_engine, _object, args| {
            let node_id = args.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as u32;
            let value = args.get(1);
            let request = match request {
                "volume" => PipeWireRequest::SetVolume {
                    node_id,
                    volume: value.and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                },
                "mute" => PipeWireRequest::SetMuted {
                    node_id,
                    muted: value.map(QmlValue::is_truthy).unwrap_or(true),
                },
                "default_volume" => PipeWireRequest::SetDefaultSink(node_id),
                _ => PipeWireRequest::SetDefaultSource(node_id),
            };
            let state = shared.borrow();
            if state.services.send_pipewire(request) {
                return Ok(QmlValue::Undefined);
            }
            // Offline injected snapshot: apply locally so QML reflects changes.
            let Some(node_object) = state.services.pw_nodes.get(&node_id).copied() else {
                return Ok(QmlValue::Undefined);
            };
            drop(state);
            match method {
                "setVolume" => {
                    if let Ok(QmlValue::Object(audio)) = _engine.get_property(node_object, "audio")
                    {
                        let _ = _engine.set_property(
                            audio,
                            "volume",
                            QmlValue::Number(
                                value.and_then(|v| v.as_f64()).unwrap_or(1.0),
                            ),
                        );
                    }
                }
                "setMuted" => {
                    if let Ok(QmlValue::Object(audio)) = _engine.get_property(node_object, "audio")
                    {
                        let _ = _engine.set_property(
                            audio,
                            "muted",
                            QmlValue::Bool(value.map(QmlValue::is_truthy).unwrap_or(true)),
                        );
                    }
                }
                "setDefaultSink" => {
                    let _ = _engine.set_property(
                        _object,
                        "defaultAudioSink",
                        QmlValue::Object(node_object),
                    );
                }
                _ => {
                    let _ = _engine.set_property(
                        _object,
                        "defaultAudioSource",
                        QmlValue::Object(node_object),
                    );
                }
            }
            Ok(QmlValue::Undefined)
        });
    }
}

// ---------------------------------------------------------------------------
// Greetd
// ---------------------------------------------------------------------------

fn register_greetd_methods(engine: &mut Engine, greetd: ObjectId, shared: SharedState) {
    // Methods send commands to the background Unix-socket worker when a
    // socket is configured; otherwise they drive an injectable in-memory
    // Greetd session so QML still renders prompts/state safely offline.
    for method in ["createSession", "cancelSession", "respond", "launch"] {
        let shared = shared.clone();
        engine.register_native_method(greetd, method, move |engine, object, args| {
            let live_command = {
                match method {
                    "createSession" => {
                        let user = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                        Some(GreetdCommand::CreateSession(user))
                    }
                    "cancelSession" => Some(GreetdCommand::CancelSession),
                    "respond" => {
                        let response = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                        Some(GreetdCommand::Respond(response))
                    }
                    _ => {
                        let command = args
                            .first()
                            .map(|value| match value {
                                QmlValue::Array(items) => items
                                    .iter()
                                    .map(QmlValue::to_js_string)
                                    .collect::<Vec<_>>(),
                                other => vec![other.to_js_string()],
                            })
                            .unwrap_or_default();
                        let environment = args
                            .get(1)
                            .map(|value| match value {
                                QmlValue::Array(items) => items
                                    .iter()
                                    .map(QmlValue::to_js_string)
                                    .collect::<Vec<_>>(),
                                _ => Vec::new(),
                            })
                            .unwrap_or_default();
                        let quit = args.get(2).map(QmlValue::is_truthy).unwrap_or(false);
                        Some(GreetdCommand::Launch(command, environment, quit))
                    }
                }
            };
            let live_sent = if let (Some(sender), Some(command)) =
                (holder_greetd_commands(&shared), live_command)
            {
                sender.send(command).is_ok()
            } else {
                false
            };
            if !live_sent {
                let mut holder = shared.borrow_mut();
                if holder.services.greetd_session.is_none() {
                    holder.services.greetd_session =
                        Some(GreetdSession::new(MemoryGreetdTransport::default()));
                }
                let session = holder.services.greetd_session.as_mut().unwrap();
                match method {
                    "createSession" => {
                        let user = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                        let _ = session.create_session(user);
                    }
                    "cancelSession" => {
                        let _ = session.cancel_session();
                    }
                    "respond" => {
                        let response = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                        let _ = session.respond(response);
                    }
                    _ => {
                        let command = args
                            .first()
                            .map(|value| match value {
                                QmlValue::Array(items) => items
                                    .iter()
                                    .map(QmlValue::to_js_string)
                                    .collect::<Vec<_>>(),
                                other => vec![other.to_js_string()],
                            })
                            .unwrap_or_default();
                        let environment = args
                            .get(1)
                            .map(|value| match value {
                                QmlValue::Array(items) => items
                                    .iter()
                                    .map(QmlValue::to_js_string)
                                    .collect::<Vec<_>>(),
                                _ => Vec::new(),
                            })
                            .unwrap_or_default();
                        let quit = args.get(2).map(QmlValue::is_truthy).unwrap_or(false);
                        let _ = session.launch(command, environment, quit);
                    }
                }
                let events = session.drain_events();
                let state = session.state();
                let user = session.user().to_string();
                let last_error = session.last_error().map(str::to_string);
                holder.services.greetd_state = state;
                holder.services.greetd_user = user;
                for event in events {
                    match &event {
                        GreetdEvent::StateChanged(new_state) => {
                            holder.services.greetd_state = *new_state;
                        }
                        GreetdEvent::UserChanged(new_user) => {
                            holder.services.greetd_user = new_user.clone();
                        }
                        _ => {}
                    }
                    holder.services.greetd_events.push(event);
                }
                holder.services.errors.retain(|e| !e.starts_with("greetd:"));
                if let Some(err) = last_error {
                    if state == GreetdState::Inactive {
                        holder.services.errors.push(format!("greetd: {err}"));
                    }
                }
            }
            apply_greetd_events(engine, object, &shared);
            Ok(QmlValue::Undefined)
        });
    }
}

fn holder_greetd_commands(shared: &SharedState) -> Option<Sender<GreetdCommand>> {
    shared
        .borrow()
        .services
        .greetd_commands
        .as_ref()
        .cloned()
}

fn apply_greetd_events(engine: &mut Engine, object: ObjectId, shared: &SharedState) {
    let (events, state, user, mut objects) = {
        let mut holder = shared.borrow_mut();
        let events = std::mem::take(&mut holder.services.greetd_events);
        let (state, user) = {
            let s = &holder.services;
            (s.greetd_state, s.greetd_user.clone())
        };
        let mut objects = holder.services.greetd_objects.clone();
        if let Some(singleton) = holder.services.greetd {
            if !objects.contains(&singleton) {
                objects.push(singleton);
            }
        }
        if !objects.contains(&object) {
            objects.push(object);
        }
        (events, state, user, objects)
    };
    let _ = &mut objects;
    for object in objects {
        let previous_state = engine
            .get_property(object, "state")
            .ok()
            .and_then(|v| v.as_f64());
        let previous_user = engine
            .get_property(object, "user")
            .ok()
            .and_then(|v| match v {
                QmlValue::String(s) => Some(s),
                _ => None,
            });
        let available = crate::services::greetd_available(shared);
        set_value(engine, object, "available", b(available));
        set_value(engine, object, "state", n(state.as_u8() as f64));
        set_value(engine, object, "user", s(&user));
        if previous_state != Some(state.as_u8() as f64) {
            emit(engine, object, "stateChanged", Vec::new());
        }
        if previous_user.as_deref() != Some(user.as_str()) {
            emit(engine, object, "userChanged", Vec::new());
        }
        for event in &events {
            match event {
                GreetdEvent::AuthMessage {
                    message,
                    error,
                    response_required,
                    echo_response,
                } => emit(
                    engine,
                    object,
                    "authMessage",
                    vec![
                        QmlValue::String(message.clone()),
                        QmlValue::Bool(*error),
                        QmlValue::Bool(*response_required),
                        QmlValue::Bool(*echo_response),
                    ],
                ),
                GreetdEvent::AuthFailure { message } => {
                    emit(
                        engine,
                        object,
                        "authFailure",
                        vec![QmlValue::String(message.clone())],
                    );
                    emit(
                        engine,
                        object,
                        "error",
                        vec![QmlValue::String(message.clone())],
                    );
                }
                GreetdEvent::ReadyToLaunch => emit(engine, object, "readyToLaunch", Vec::new()),
                GreetdEvent::Launched => emit(engine, object, "launched", Vec::new()),
                GreetdEvent::Error { error } => {
                    emit(engine, object, "error", vec![QmlValue::String(error.clone())]);
                }
                GreetdEvent::StateChanged(_) | GreetdEvent::UserChanged(_) => {}
            }
        }
    }
}

fn greetd_available(shared: &SharedState) -> bool {
    shared.borrow().services.greetd_commands.is_some()
}

// ---------------------------------------------------------------------------
// Notifications + QsMenu + dynamic factories
// ---------------------------------------------------------------------------

fn parse_notification_args(
    engine: &Engine,
    object: ObjectId,
    args: &[QmlValue],
) -> NotificationInput {
    if let Some(QmlValue::Map(map)) = args.first() {
        let get = |key: &str| map.get(key).map(QmlValue::to_js_string).unwrap_or_default();
        let actions = match map.get("actions") {
            Some(QmlValue::Array(items)) => items
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let text = item.to_js_string();
                    (format!("action-{i}"), text)
                })
                .collect(),
            _ => Vec::new(),
        };
        return NotificationInput {
            app_name: get("appName"),
            app_icon: get("appIcon"),
            summary: get("summary"),
            body: get("body"),
            image: get("image"),
            desktop_entry: get("desktopEntry"),
            urgency: map.get("urgency").and_then(QmlValue::as_f64).unwrap_or(1.0) as i32,
            actions,
            hints: BTreeMap::new(),
            expire_timeout: map
                .get("expireTimeout")
                .and_then(QmlValue::as_f64)
                .unwrap_or(5000.0) as i32,
            replaces_id: map
                .get("replacesId")
                .and_then(QmlValue::as_f64)
                .unwrap_or(0.0) as u32,
            inline_reply_placeholder: get("inlineReplyPlaceholder"),
            has_inline_reply: map
                .get("hasInlineReply")
                .map(QmlValue::is_truthy)
                .unwrap_or(false),
            transient: map.get("transient").map(QmlValue::is_truthy).unwrap_or(false),
            resident: map.get("resident").map(QmlValue::is_truthy).unwrap_or(false),
        };
    }
    let _ = (engine, object);
    NotificationInput {
        app_name: args.first().map(QmlValue::to_js_string).unwrap_or_default(),
        app_icon: String::new(),
        summary: args.first().map(QmlValue::to_js_string).unwrap_or_default(),
        body: args.get(1).map(QmlValue::to_js_string).unwrap_or_default(),
        image: String::new(),
        desktop_entry: String::new(),
        urgency: 1,
        actions: Vec::new(),
        hints: BTreeMap::new(),
        expire_timeout: 5000,
        replaces_id: 0,
        inline_reply_placeholder: String::new(),
        has_inline_reply: false,
        transient: false,
        resident: false,
    }
}

struct NotificationInput {
    app_name: String,
    app_icon: String,
    summary: String,
    body: String,
    image: String,
    desktop_entry: String,
    urgency: i32,
    actions: Vec<(String, String)>,
    hints: BTreeMap<String, QmlValue>,
    expire_timeout: i32,
    replaces_id: u32,
    inline_reply_placeholder: String,
    has_inline_reply: bool,
    transient: bool,
    resident: bool,
}

fn create_notification_object(
    engine: &mut Engine,
    shared: &SharedState,
    input: &NotificationInput,
    id: u32,
    owner: Option<ObjectId>,
) -> ObjectId {
    let object = engine.create_object("Notification", owner);
    {
        let shared_cleanup = shared.clone();
        engine.register_native_destroy_hook(object, move |_engine, object| {
            shared_cleanup
                .borrow_mut()
                .services
                .notifications
                .retain(|_, value| *value != object);
        });
    }
    set_value(engine, object, "id", n(id as f64));
    set_value(engine, object, "appName", s(&input.app_name));
    set_value(engine, object, "appIcon", s(&input.app_icon));
    set_value(engine, object, "summary", s(&input.summary));
    set_value(engine, object, "body", s(&input.body));
    set_value(engine, object, "image", s(&input.image));
    set_value(engine, object, "desktopEntry", s(&input.desktop_entry));
    set_value(engine, object, "urgency", n(input.urgency as f64));
    set_value(engine, object, "expireTimeout", n(input.expire_timeout as f64));
    set_value(engine, object, "tracked", b(true));
    set_value(engine, object, "lastGeneration", b(true));
    set_value(engine, object, "transient", b(input.transient));
    set_value(engine, object, "resident", b(input.resident));
    set_value(engine, object, "hasInlineReply", b(input.has_inline_reply));
    set_value(
        engine,
        object,
        "inlineReplyPlaceholder",
        s(&input.inline_reply_placeholder),
    );
    let mut hints = BTreeMap::new();
    for (key, value) in &input.hints {
        hints.insert(key.clone(), value.clone());
    }
    set_value(engine, object, "hints", QmlValue::Map(hints));
    let actions: Vec<QmlValue> = input
        .actions
        .iter()
        .map(|(key, label)| {
            let action = engine.create_object("NotificationAction", Some(object));
            set_value(engine, action, "identifier", s(key));
            set_value(engine, action, "id", s(key));
            set_value(engine, action, "text", s(label));
            set_value(engine, action, "label", s(label));
            {
                let shared = shared.clone();
                let action_key = key.clone();
                let notification_id = id;
                engine.register_native_method(
                    action,
                    "invoke",
                    move |engine, object, _args| {
                        let server = shared
                            .borrow()
                            .services
                            .notification_servers
                            .last()
                            .copied();
                        if let Some(server) = server {
                            emit(
                                engine,
                                server,
                                "actionInvoked",
                                vec![
                                    QmlValue::Number(notification_id as f64),
                                    QmlValue::String(action_key.clone()),
                                ],
                            );
                        }
                        if let Some(daemon) = shared.borrow().services.notifications_daemon.as_ref() {
                            daemon.emit_action_invoked(notification_id, &action_key);
                        }
                        let _ = object;
                        Ok(QmlValue::Undefined)
                    },
                );
            }
            {
                let shared = shared.clone();
                let action_key = key.clone();
                let notification_id = id;
                engine.register_native_method(action, "trigger", move |engine, _object, _args| {
                    let server = shared
                        .borrow()
                        .services
                        .notification_servers
                        .last()
                        .copied();
                    if let Some(server) = server {
                        emit(
                            engine,
                            server,
                            "actionInvoked",
                            vec![
                                QmlValue::Number(notification_id as f64),
                                QmlValue::String(action_key.clone()),
                            ],
                        );
                    }
                    if let Some(daemon) = shared.borrow().services.notifications_daemon.as_ref() {
                        daemon.emit_action_invoked(notification_id, &action_key);
                    }
                    Ok(QmlValue::Undefined)
                });
            }
            QmlValue::Object(action)
        })
        .collect();
    set_value(engine, object, "actions", QmlValue::Array(actions));
    {
        let shared = shared.clone();
        let notification_id = id;
        for method in ["dismiss", "expire", "close"] {
            let shared = shared.clone();
            engine.register_native_method(object, method, move |engine, object, _args| {
                let reason = if method == "expire" { 1.0 } else { 2.0 };
                emit(
                    engine,
                    object,
                    if method == "expire" { "expired" } else { "dismissed" },
                    Vec::new(),
                );
                emit(
                    engine,
                    object,
                    "closed",
                    vec![QmlValue::Number(notification_id as f64), QmlValue::Number(reason)],
                );
                let server = shared
                    .borrow()
                    .services
                    .notification_servers
                    .last()
                    .copied();
                if let Some(server) = server {
                    emit(
                        engine,
                        server,
                        "closed",
                        vec![QmlValue::Number(notification_id as f64), QmlValue::Number(reason)],
                    );
                }
                if let Some(daemon) = shared.borrow().services.notifications_daemon.as_ref() {
                    let close_reason = if method == "expire" { 1 } else { 2 };
                    let _ = kani_shell::services::LiveNotificationServer::emit_closed(
                        daemon,
                        notification_id,
                        kani_shell::services::CloseReason::from_u32(close_reason),
                    );
                }
                set_value(engine, object, "tracked", b(false));
                Ok(QmlValue::Undefined)
            });
        }
        let _ = shared;
    }
    {
        let shared = shared.clone();
        let notification_id = id;
        engine.register_native_method(object, "invokeAction", move |engine, object, args| {
            let action = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let server = shared
                .borrow()
                .services
                .notification_servers
                .last()
                .copied();
            if let Some(server) = server {
                emit(
                    engine,
                    server,
                    "actionInvoked",
                    vec![
                        QmlValue::Number(notification_id as f64),
                        QmlValue::String(action.clone()),
                    ],
                );
            }
            emit(
                engine,
                object,
                "triggered",
                vec![QmlValue::String(action.clone())],
            );
            if let Some(daemon) = shared.borrow().services.notifications_daemon.as_ref() {
                daemon.emit_action_invoked(notification_id, &action);
            }
            Ok(QmlValue::Undefined)
        });
    }
    {
        let shared = shared.clone();
        let notification_id = id;
        for method in ["sendReply", "reply", "invokeReply"] {
            let shared = shared.clone();
            engine.register_native_method(object, method, move |engine, object, args| {
                let reply = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                let mut delivered = false;
                if let Some(daemon) = shared.borrow().services.notifications_daemon.as_ref() {
                    delivered = daemon.emit_reply(notification_id, &reply);
                }
                if delivered {
                    let server = shared
                        .borrow()
                        .services
                        .notification_servers
                        .last()
                        .copied();
                    if let Some(server) = server {
                        emit(
                            engine,
                            server,
                            "actionInvoked",
                            vec![
                                QmlValue::Number(notification_id as f64),
                                QmlValue::String("inline-reply".into()),
                            ],
                        );
                    }
                }
                emit(
                    engine,
                    object,
                    "replied",
                    vec![QmlValue::String(reply.clone())],
                );
                Ok(QmlValue::Undefined)
            });
        }
        let _ = shared;
    }
    object
}

fn register_service_backend_factories(engine: &mut Engine, shared: SharedState) {
    engine.register_native_factory("Greetd", {
        let shared = shared.clone();
        move |engine, object| {
            let mut state = shared.borrow_mut();
            if !state.services.greetd_objects.contains(&object) {
                state.services.greetd_objects.push(object);
            }
            drop(state);
            register_greetd_methods(engine, object, shared.clone());
            let shared_cleanup = shared.clone();
            engine.register_native_destroy_hook(object, move |_engine, object| {
                shared_cleanup
                    .borrow_mut()
                    .services
                    .greetd_objects
                    .retain(|id| *id != object);
            });
        }
    });
    // PowerProfiles singleton type registration/instance is created lazily
    // here because it is only needed by the backend.
    engine.register_native_factory("NotificationServer", {
        let shared = shared.clone();
        move |engine, object| {
            {
                let shared_cleanup = shared.clone();
                engine.register_native_destroy_hook(object, move |_engine, object| {
                    shared_cleanup
                        .borrow_mut()
                        .services
                        .notification_servers
                        .retain(|id| *id != object);
                });
            }
            {
                let mut state = shared.borrow_mut();
                if !state.services.notification_servers.contains(&object) {
                    state.services.notification_servers.push(object);
                }
                if state.services.notifications_daemon.is_none() {
                    if let Some(address) = session_bus_address(&state.config) {
                        let tx = state.services.ensure_event_channel();
                        match kani_shell::services::spawn_live_notification_server(address, tx) {
                            Ok(handle) => state.services.notifications_daemon = Some(handle),
                            Err(err) => state.services.errors.push(format!("notifications: {err}")),
                        }
                    }
                }
            }
            for prop in [
                "persistenceSupported",
                "bodySupported",
                "bodyMarkupSupported",
                "bodyHyperlinksSupported",
                "bodyImagesSupported",
                "actionsSupported",
                "actionIconsSupported",
                "imageSupported",
                "inlineReplySupported",
            ] {
                set_value(engine, object, prop, b(true));
            }
            set_value(
                engine,
                object,
                "capabilities",
                QmlValue::Array(vec![
                    QmlValue::String("body".into()),
                    QmlValue::String("body-markup".into()),
                    QmlValue::String("body-hyperlinks".into()),
                    QmlValue::String("actions".into()),
                    QmlValue::String("inline-reply".into()),
                    QmlValue::String("persistence".into()),
                ]),
            );
            {
                let shared = shared.clone();
                engine.register_native_method(object, "start", move |engine, object, args| {
                    let keep = args.get(1).map(QmlValue::is_truthy).unwrap_or(true);
                    if !keep {
                        let existing = engine
                            .get_property(object, "notifications")
                            .ok()
                            .and_then(|v| v.as_array().map(|a| a.to_vec()))
                            .unwrap_or_default();
                        for notif in existing {
                            if let QmlValue::Object(id) = notif {
                                if let Ok(QmlValue::Number(nid)) =
                                    engine.get_property(id, "id")
                                {
                                    emit(
                                        engine,
                                        object,
                                        "closed",
                                        vec![
                                            QmlValue::Number(nid),
                                            QmlValue::Number(2.0),
                                        ],
                                    );
                                }
                            }
                        }
                        set_value(engine, object, "notifications", QmlValue::Array(Vec::new()));
                        set_value(engine, object, "trackedNotifications", empty_model());
                    }
                    let _ = shared;
                    Ok(QmlValue::Undefined)
                });
            }
            {
                let shared = shared.clone();
                engine.register_native_method(object, "notify", move |engine, object, args| {
                    let input = parse_notification_args(engine, object, args);
                    let id = {
                        let state = shared.borrow();
                        let id = if input.replaces_id != 0
                            && state.services.notifications.contains_key(&input.replaces_id)
                        {
                            input.replaces_id
                        } else {
                            state
                                .services
                                .notifications
                                .keys()
                                .max()
                                .copied()
                                .unwrap_or(0)
                                .saturating_add(1)
                        };
                        id
                    };
                    let notification =
                        create_notification_object(engine, &shared, &input, id, Some(object));
                    shared
                        .borrow_mut()
                        .services
                        .notifications
                        .insert(id, notification);
                    let existing: Vec<QmlValue> = engine
                        .get_property(object, "notifications")
                        .ok()
                        .and_then(|v| v.as_array().map(|a| a.to_vec()))
                        .unwrap_or_default();
                    let mut values = existing;
                    values.push(QmlValue::Object(notification));
                    set_value(
                        engine,
                        object,
                        "notifications",
                        QmlValue::Array(values.clone()),
                    );
                    set_value(engine, object, "trackedNotifications", model_values(values));
                    emit(
                        engine,
                        object,
                        "notification",
                        vec![QmlValue::Object(notification)],
                    );
                    Ok(QmlValue::Number(id as f64))
                });
            }
            for method in ["closeNotification", "dismiss"] {
                let shared = shared.clone();
                engine.register_native_method(object, method, move |engine, object, args| {
                    let id = args.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as u32;
                    let existing: Vec<QmlValue> = engine
                        .get_property(object, "notifications")
                        .ok()
                        .and_then(|v| v.as_array().map(|a| a.to_vec()))
                        .unwrap_or_default();
                    let kept: Vec<QmlValue> = existing
                        .into_iter()
                        .filter(|value| match value {
                            QmlValue::Object(obj) => engine
                                .get_property(*obj, "id")
                                .ok()
                                .and_then(|v| v.as_f64())
                                .map(|n| n as u32 != id)
                                .unwrap_or(true),
                            _ => true,
                        })
                        .collect();
                    set_value(
                        engine,
                        object,
                        "notifications",
                        QmlValue::Array(kept.clone()),
                    );
                    set_value(engine, object, "trackedNotifications", model_values(kept));
                    shared.borrow_mut().services.notifications.remove(&id);
                    if let Some(daemon) = shared.borrow().services.notifications_daemon.as_ref() {
                        let _ = daemon.emit_closed(id, kani_shell::services::CloseReason::Dismissed);
                    }
                    emit(
                        engine,
                        object,
                        "closed",
                        vec![QmlValue::Number(id as f64), QmlValue::Number(2.0)],
                    );
                    Ok(QmlValue::Undefined)
                });
            }
            engine.register_native_method(object, "closeAll", move |engine, object, _args| {
                let existing: Vec<QmlValue> = engine
                    .get_property(object, "notifications")
                    .ok()
                    .and_then(|v| v.as_array().map(|a| a.to_vec()))
                    .unwrap_or_default();
                for value in existing {
                    if let QmlValue::Object(id) = value {
                        if let Ok(QmlValue::Number(nid)) = engine.get_property(id, "id") {
                            emit(
                                engine,
                                object,
                                "closed",
                                vec![QmlValue::Number(nid), QmlValue::Number(2.0)],
                            );
                        }
                    }
                }
                set_value(engine, object, "notifications", QmlValue::Array(Vec::new()));
                set_value(engine, object, "trackedNotifications", empty_model());
                Ok(QmlValue::Undefined)
            });
            {
                let shared = shared.clone();
                engine.register_native_method(object, "invokeAction", move |engine, object, args| {
                    let id = args.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as u32;
                    let action = args.get(1).map(QmlValue::to_js_string).unwrap_or_default();
                    if let Some(daemon) = shared.borrow().services.notifications_daemon.as_ref() {
                        daemon.emit_action_invoked(id, &action);
                    }
                    emit(
                        engine,
                        object,
                        "actionInvoked",
                        vec![
                            QmlValue::Number(id as f64),
                            QmlValue::String(action),
                        ],
                    );
                    Ok(QmlValue::Undefined)
                });
            }
            {
                let shared = shared.clone();
                engine.register_native_method(object, "sendReply", move |engine, object, args| {
                    let id = args.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as u32;
                    let reply = args.get(1).map(QmlValue::to_js_string).unwrap_or_default();
                    if let Some(daemon) = shared.borrow().services.notifications_daemon.as_ref() {
                        let _ = daemon.emit_reply(id, &reply);
                    }
                    emit(
                        engine,
                        object,
                        "actionInvoked",
                        vec![
                            QmlValue::Number(id as f64),
                            QmlValue::String("inline-reply".into()),
                        ],
                    );
                    Ok(QmlValue::Undefined)
                });
            }
        }
    });

    // QsMenuOpener models driven by DBusMenuHandle/QsMenuEntry data.
    engine.register_native_factory("QsMenuOpener", |engine, object| {
        for method in ["open", "close", "openChild", "closeChild", "updateLayout"] {
            engine.register_native_method(object, method, move |engine, object, args| {
                let menu_handle = engine
                    .get_property(object, "menuHandle")
                    .ok()
                    .or_else(|| engine.get_property(object, "menu").ok())
                    .and_then(|value| match value {
                        QmlValue::Object(id) => Some(id),
                        _ => None,
                    });
                let root = menu_handle.and_then(|handle| {
                    engine
                        .get_property(handle, "menu")
                        .ok()
                        .and_then(|value| match value {
                            QmlValue::Object(id) => Some(id),
                            _ => None,
                        })
                });
                match method {
                    "open" => {
                        set_value(engine, object, "opened", b(true));
                    }
                    "close" => {
                        set_value(engine, object, "opened", b(false));
                        set_value(engine, object, "currentMenu", QmlValue::Null);
                        set_value(engine, object, "children", QmlValue::Array(Vec::new()));
                    }
                    "openChild" => {
                        let wanted = args.first().and_then(|v| v.as_f64()).unwrap_or(-1.0);
                        if let Some(root) = root {
                            let children = engine
                                .get_property(root, "children")
                                .ok()
                                .and_then(|v| match v {
                                    QmlValue::Map(map) => map.get("values").and_then(|v| v.as_array().map(|a| a.to_vec())),
                                    QmlValue::Array(a) => Some(a),
                                    _ => None,
                                })
                                .unwrap_or_default();
                            let child = children.iter().find_map(|value| match value {
                                QmlValue::Object(id) => {
                                    let label = engine
                                        .get_property(*id, "text")
                                        .ok()
                                        .map(|v| v.to_js_string())
                                        .unwrap_or_default();
                                    let _ = label;
                                    let index = engine
                                        .get_property(*id, "id")
                                        .ok()
                                        .and_then(|v| v.as_f64())
                                        .unwrap_or(-1.0);
                                    (wanted < 0.0 || index == wanted).then_some(*id)
                                }
                                _ => None,
                            });
                            if let Some(child) = child {
                                set_value(engine, object, "currentMenu", QmlValue::Object(child));
                                let child_children = engine
                                    .get_property(child, "children")
                                    .ok()
                                    .unwrap_or_else(empty_model);
                                set_value(engine, object, "children", child_children);
                                set_value(engine, object, "opened", b(true));
                            }
                        }
                    }
                    "closeChild" => {
                        set_value(engine, object, "currentMenu", QmlValue::Null);
                        let root_children = root
                            .and_then(|root| engine.get_property(root, "children").ok())
                            .unwrap_or_else(empty_model);
                        set_value(engine, object, "children", root_children);
                    }
                    _ => {}
                }
                Ok(QmlValue::Undefined)
            });
        }
    });

    engine.register_native_factory("DBusMenu", |engine, object| {
        for method in ["click", "trigger"] {
            engine.register_native_method(object, method, move |engine, object, _args| {
                emit(engine, object, "provided", Vec::new());
                Ok(QmlValue::Undefined)
            });
        }
    });
}

fn apply_notifications(engine: &mut Engine, shared: &SharedState, snapshot: kani_shell::services::NotificationsSnapshot) {
    let servers: Vec<ObjectId> = shared.borrow().services.notification_servers.clone();
    let Some(server) = servers.last().copied() else {
        return;
    };
    for event in snapshot.events {
        match event {
            NotificationEventInfo::Notify {
                id,
                app_name,
                app_icon,
                summary,
                body,
                actions,
                hints,
                expire_timeout,
            } => {
                let input = NotificationInput {
                    app_name,
                    app_icon,
                    summary,
                    body,
                    image: hints
                        .get("image-path")
                        .or_else(|| hints.get("image_path"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    desktop_entry: hints
                        .get("desktop-entry")
                        .or_else(|| hints.get("desktop_entry"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    urgency: hints
                        .get("urgency")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(1) as i32,
                    actions,
                    hints: BTreeMap::new(),
                    expire_timeout,
                    replaces_id: id,
                    inline_reply_placeholder: hints
                        .get("inline-reply-placeholder")
                        .or_else(|| hints.get("x-kde-reply-placeholder-text"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    has_inline_reply: hints
                        .get("inline-reply")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                        || false,
                    transient: hints
                        .get("transient")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    resident: hints
                        .get("resident")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                };
                let mut input = input;
                input.has_inline_reply = input.has_inline_reply
                    || input
                        .actions
                        .iter()
                        .any(|(key, _)| key == "inline-reply" || key == "reply");
                let notification =
                    create_notification_object(engine, shared, &input, id, servers.last().copied());
                shared
                    .borrow_mut()
                    .services
                    .notifications
                    .insert(id, notification);
                for server in &servers {
                    let existing: Vec<QmlValue> = engine
                        .get_property(*server, "notifications")
                        .ok()
                        .and_then(|v| v.as_array().map(|a| a.to_vec()))
                        .unwrap_or_default();
                    let mut values: Vec<QmlValue> = existing
                        .into_iter()
                        .filter(|value| match value {
                            QmlValue::Object(obj) => engine
                                .get_property(*obj, "id")
                                .ok()
                                .and_then(|v| v.as_f64())
                                .map(|n| n as u32 != id)
                                .unwrap_or(true),
                            _ => true,
                        })
                        .collect();
                    values.push(QmlValue::Object(notification));
                    set_value(engine, *server, "notifications", QmlValue::Array(values.clone()));
                    set_value(engine, *server, "trackedNotifications", model_values(values));
                    emit(
                        engine,
                        *server,
                        "notification",
                        vec![QmlValue::Object(notification)],
                    );
                }
                let _ = server;
            }
            NotificationEventInfo::Closed { id, reason } => {
                let object = shared.borrow_mut().services.notifications.remove(&id);
                if let Some(object) = object {
                    set_value(engine, object, "tracked", b(false));
                    emit(
                        engine,
                        object,
                        "closed",
                        vec![QmlValue::Number(id as f64), QmlValue::Number(reason as f64)],
                    );
                }
                for server in &servers {
                    let existing: Vec<QmlValue> = engine
                        .get_property(*server, "notifications")
                        .ok()
                        .and_then(|v| v.as_array().map(|a| a.to_vec()))
                        .unwrap_or_default();
                    let kept: Vec<QmlValue> = existing
                        .into_iter()
                        .filter(|value| match value {
                            QmlValue::Object(obj) => engine
                                .get_property(*obj, "id")
                                .ok()
                                .and_then(|v| v.as_f64())
                                .map(|n| n as u32 != id)
                                .unwrap_or(true),
                            _ => true,
                        })
                        .collect();
                    set_value(engine, *server, "notifications", QmlValue::Array(kept.clone()));
                    set_value(engine, *server, "trackedNotifications", model_values(kept));
                    emit(
                        engine,
                        *server,
                        "closed",
                        vec![QmlValue::Number(id as f64), QmlValue::Number(reason as f64)],
                    );
                }
            }
            NotificationEventInfo::ActionInvoked { id, action } => {
                for server in &servers {
                    emit(
                        engine,
                        *server,
                        "actionInvoked",
                        vec![
                            QmlValue::Number(id as f64),
                            QmlValue::String(action.clone()),
                        ],
                    );
                }
            }
        }
    }
}
