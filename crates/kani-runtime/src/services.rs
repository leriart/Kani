//! Quickshell.Services.*, Networking, Bluetooth, Wayland, DBusMenu and
//! Quickshell.Widgets type stubs plus injectable headless singletons.
//!
//! Defaults are empty models (`{ values: [] }`) and null devices; no real
//! D-Bus, BlueZ, NetworkManager, PipeWire, Polkit, PAM or audio access is
//! performed. Methods are safe no-ops or update the in-memory properties.

use std::collections::BTreeMap;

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
    register_wayland_and_widgets(engine);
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
    add_methods(engine, "Notification", &["dismiss", "expire", "close", "invokeAction"]);
    mutate_type(engine, "Notification", |meta| {
        for signal in ["closed", "expired", "dismissed"] {
            if !meta.signals.iter().any(|s| s.name == signal) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.into(),
                    params: if signal == "closed" { vec!["reason".into()] } else { vec![] },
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
        &["connect", "disconnect", "pair", "forget", "cancelPairing"],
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
    engine.install_singleton("Mpris", mpris);
    ids.insert("Mpris", mpris);

    let upower = engine.create_object("UPower", None);
    let display_device = engine.create_object("UPowerDevice", None);
    let _ = engine.set_property(display_device, "ready", b(false));
    let _ = engine.set_property(display_device, "isPresent", b(false));
    let _ = engine.set_property(upower, "displayDevice", QmlValue::Object(display_device));
    let _ = engine.set_property(upower, "devices", empty_model());
    engine.install_singleton("UPower", upower);
    ids.insert("UPower", upower);

    let pipewire = engine.create_object("Pipewire", None);
    let _ = engine.set_property(pipewire, "nodes", empty_model());
    let _ = engine.set_property(pipewire, "linkGroups", empty_model());
    let _ = engine.set_property(pipewire, "links", empty_model());
    engine.install_singleton("Pipewire", pipewire);
    ids.insert("Pipewire", pipewire);
    for method in ["setVolume", "setMuted", "setDefaultSink", "setDefaultSource"] {
        engine.register_native_method(pipewire, method, |_engine, _object, _args| {
            Ok(QmlValue::Undefined)
        });
    }

    let systemtray = engine.create_object("SystemTray", None);
    let _ = engine.set_property(systemtray, "items", empty_model());
    engine.install_singleton("SystemTray", systemtray);
    ids.insert("SystemTray", systemtray);

    let bluetooth = engine.create_object("Bluetooth", None);
    let _ = engine.set_property(bluetooth, "adapters", empty_model());
    let _ = engine.set_property(bluetooth, "devices", empty_model());
    engine.install_singleton("Bluetooth", bluetooth);
    ids.insert("Bluetooth", bluetooth);

    for name in ["Networking", "NetworkManager"] {
        let network = engine.create_object(name, None);
        let _ = engine.set_property(network, "devices", empty_model());
        let _ = engine.set_property(network, "networks", empty_model());
        engine.install_singleton(name, network);
        ids.insert(if name == "Networking" { "Networking" } else { "NetworkManager" }, network);
    }

    let clipboard = engine.create_object("Clipboard", None);
    let initial = shared.borrow().clipboard.clone();
    let _ = engine.set_property(clipboard, "text", s(&initial));
    let _ = engine.set_property(clipboard, "currentText", s(&initial));
    engine.install_singleton("Clipboard", clipboard);
    ids.insert("Clipboard", clipboard);
    {
        let shared = shared.clone();
        engine.register_native_method(clipboard, "copy", move |engine, object, args| {
            let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            shared.borrow_mut().clipboard = text.clone();
            let _ = engine.set_property(object, "text", s(&text));
            let _ = engine.set_property(object, "currentText", s(&text));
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
    engine.register_native_property_listener(
        clipboard,
        "text",
        move |_engine, _object, _name, value| {
            shared.borrow_mut().clipboard = value.to_js_string();
        },
    );

    let history = engine.create_object("ClipboardHistory", None);
    engine.install_singleton("ClipboardHistory", history);
    ids.insert("ClipboardHistory", history);

    let polkit = engine.create_object("Polkit", None);
    engine.install_singleton("Polkit", polkit);
    ids.insert("Polkit", polkit);
    let pam = engine.create_object("Pam", None);
    engine.install_singleton("Pam", pam);
    ids.insert("Pam", pam);
    let dbusmenu = engine.create_object("DBusMenu", None);
    engine.install_singleton("DBusMenu", dbusmenu);
    ids.insert("DBusMenu", dbusmenu);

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
