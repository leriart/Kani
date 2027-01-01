//! Phase 4 runtime service behavior tests using injectable backend events
//! (no live session bus or audio server required).

use std::collections::BTreeMap;

use kani_runtime::{Runtime, RuntimeConfig};
use kani_shell::services::{
    BluetoothAdapter, BluetoothDevice, BluetoothSnapshot, LoopStatus, MenuItem, MprisMetadata,
    MprisPlayerModel, NetworkDeviceInfo, NetworkSettingInfo, NetworkSnapshot,
    PowerProfilesInfo, ServiceEvent, StatusNotifierItem, TrayCategory, TraySnapshot,
    TrayStatus, UPowerSnapshot, WifiNetworkInfo,
};
use kani_shell::services::mpris::PlaybackStatus;
use kani_shell::services::upower::{BatteryDevice, BatteryState, UPowerModel};
use qml_runtime::{ObjectId, QmlValue};

fn model_values(engine: &qml_runtime::Engine, object: ObjectId, property: &str) -> Vec<ObjectId> {
    match engine.get_property(object, property).unwrap() {
        QmlValue::Map(map) => map
            .get("values")
            .and_then(|v| v.as_array().map(|a| a.to_vec()))
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| match v {
                QmlValue::Object(id) => Some(id),
                _ => None,
            })
            .collect(),
        QmlValue::Array(values) => values
            .into_iter()
            .filter_map(|v| match v {
                QmlValue::Object(id) => Some(id),
                _ => None,
            })
            .collect(),
        QmlValue::Null | QmlValue::Undefined => Vec::new(),
        other => panic!("unexpected model value for {property}: {other:?}"),
    }
}

fn get_string(engine: &qml_runtime::Engine, object: ObjectId, property: &str) -> String {
    match engine.get_property(object, property).unwrap() {
        QmlValue::String(s) => s,
        other => panic!("expected string for {property}, got {other:?}"),
    }
}

fn get_bool(engine: &qml_runtime::Engine, object: ObjectId, property: &str) -> bool {
    engine
        .get_property(object, property)
        .unwrap()
        .is_truthy()
}

fn get_number(engine: &qml_runtime::Engine, object: ObjectId, property: &str) -> f64 {
    engine
        .get_property(object, property)
        .unwrap()
        .as_f64()
        .unwrap_or(f64::NAN)
}

#[test]
fn mpris_injected_players_expose_metadata_controls_and_removal() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let mut player = MprisPlayerModel::new("org.mpris.MediaPlayer2.mock");
    player.identity = "Mock Player".into();
    player.desktop_entry = Some("mock".into());
    player.ready = true;
    player.can_play = true;
    player.can_pause = true;
    player.can_seek = true;
    player.can_control = true;
    player.playback_status = PlaybackStatus::Playing;
    player.loop_status = LoopStatus::Playlist;
    player.volume = 0.5;
    player.metadata = MprisMetadata {
        track_id: Some("/track/1".into()),
        title: Some("Song".into()),
        artists: vec!["A".into(), "B".into()],
        album: Some("Album".into()),
        length_us: Some(180_000_000),
        art_url: Some("file:///art.png".into()),
        track_number: Some(1),
    };
    runtime.inject_service_event(ServiceEvent::Mpris(vec![player]));

    let mpris = runtime.service_object("Mpris").unwrap();
    let players = model_values(runtime.engine(), mpris, "players");
    assert_eq!(players.len(), 1);
    let object = players[0];
    assert_eq!(get_string(runtime.engine(), object, "identity"), "Mock Player");
    assert_eq!(get_string(runtime.engine(), object, "trackTitle"), "Song");
    assert_eq!(get_string(runtime.engine(), object, "trackArtist"), "A, B");
    assert_eq!(get_string(runtime.engine(), object, "trackAlbum"), "Album");
    assert_eq!(
        get_string(runtime.engine(), object, "trackArtUrl"),
        "file:///art.png"
    );
    assert!(get_bool(runtime.engine(), object, "isPlaying"));
    assert_eq!(get_number(runtime.engine(), object, "playbackState"), 1.0);
    assert_eq!(get_number(runtime.engine(), object, "length"), 180_000.0);
    assert_eq!(get_number(runtime.engine(), object, "loopState"), 2.0);
    assert_eq!(get_number(runtime.engine(), object, "volume"), 0.5);
    let active = match runtime.engine().get_property(mpris, "activePlayer").unwrap() {
        QmlValue::Object(id) => id,
        other => panic!("expected active player object, got {other:?}"),
    };
    assert_eq!(active, object);

    // Dispatching controls through the player object should not panic even
    // with no bus configured.
    runtime
        .engine_mut()
        .invoke(object, "play", vec![])
        .unwrap();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());

    runtime.inject_service_event(ServiceEvent::Mpris(Vec::new()));
    let players = model_values(runtime.engine(), mpris, "players");
    assert!(players.is_empty());
}

#[test]
fn upower_and_power_profiles_injected_snapshot_updates_objects() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let mut model = UPowerModel::new();
    model.service_available = true;
    model.on_battery = true;
    model.lid_is_closed = false;
    let mut device = BatteryDevice::new("/org/freedesktop/UPower/devices/battery_BAT0");
    device.model = "Mock Cell".into();
    device.native_path = "BAT0".into();
    device.percentage = 64.5;
    device.state = BatteryState::Discharging;
    device.is_present = true;
    device.capacity = 87.5;
    device.time_to_empty_s = 5400;
    device.icon_name = "battery-good-symbolic".into();
    model.update_device(device);
    model.set_display_device("/org/freedesktop/UPower/devices/battery_BAT0");
    runtime.inject_service_event(ServiceEvent::UPower(UPowerSnapshot {
        model,
        power_profiles: PowerProfilesInfo {
            available: true,
            active_profile: "power-saver".into(),
            profiles: vec![
                "power-saver".into(),
                "balanced".into(),
                "performance".into(),
            ],
            degradation_reason: "high-operating-temperature".into(),
            holds: vec![(
                "org.example.Game".into(),
                "performance".into(),
                "gaming".into(),
            )],
        },
    }));

    let upower = runtime.service_object("UPower").unwrap();
    assert!(get_bool(runtime.engine(), upower, "onBattery"));
    assert_eq!(get_number(runtime.engine(), upower, "percentage"), 64.5);
    let devices = model_values(runtime.engine(), upower, "devices");
    assert_eq!(devices.len(), 1);
    let device = devices[0];
    assert_eq!(get_string(runtime.engine(), device, "model"), "Mock Cell");
    assert_eq!(get_number(runtime.engine(), device, "percentage"), 64.5);
    assert_eq!(get_number(runtime.engine(), device, "state"), 2.0);
    assert_eq!(get_number(runtime.engine(), device, "healthPercentage"), 87.5);
    assert!(get_bool(runtime.engine(), device, "healthSupported"));
    let display = match runtime.engine().get_property(upower, "displayDevice").unwrap() {
        QmlValue::Object(id) => id,
        other => panic!("expected display device object, got {other:?}"),
    };
    assert_eq!(display, device);

    let profiles = runtime.service_object("PowerProfiles").unwrap();
    assert_eq!(get_number(runtime.engine(), profiles, "profile"), 0.0);
    assert!(get_bool(runtime.engine(), profiles, "hasPerformanceProfile"));
    assert_eq!(
        get_string(runtime.engine(), profiles, "degradationReason"),
        "high-operating-temperature"
    );
    let holds = match runtime.engine().get_property(profiles, "holds").unwrap() {
        QmlValue::Array(items) => items,
        other => panic!("expected holds array, got {other:?}"),
    };
    assert_eq!(holds.len(), 1);
}

#[test]
fn tray_and_dbusmenu_bridge_exposes_qsmenu_tree_and_actions() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let mut item = StatusNotifierItem::new("app", ":1.42");
    item.title = "App".into();
    item.icon_name = "app-icon".into();
    item.status = TrayStatus::NeedsAttention;
    item.category = TrayCategory::Communications;
    item.menu_path = Some("/MenuBar".into());
    item.tooltip_title = "Tooltip".into();
    item.tooltip_description = "Details".into();

    let mut root = MenuItem::new(0, "root");
    let mut file = MenuItem::new(1, "File");
    file.children.push(MenuItem::new(2, "Open"));
    root.children.push(file);
    root.children.push(MenuItem::checkable(3, "Shuffle", true));
    root.children.push(MenuItem::separator(4));
    let mut menus = BTreeMap::new();
    menus.insert("app".into(), root);
    let mut revisions = BTreeMap::new();
    revisions.insert("app".into(), 9);
    runtime.inject_service_event(ServiceEvent::Tray(TraySnapshot {
        items: vec![item],
        menus,
        revisions,
    }));

    let tray = runtime.service_object("SystemTray").unwrap();
    let items = model_values(runtime.engine(), tray, "items");
    assert_eq!(items.len(), 1);
    let tray_item = items[0];
    assert_eq!(get_string(runtime.engine(), tray_item, "title"), "App");
    assert_eq!(get_string(runtime.engine(), tray_item, "icon"), "app-icon");
    assert!(get_bool(runtime.engine(), tray_item, "hasMenu"));
    let handle = match runtime.engine().get_property(tray_item, "menu").unwrap() {
        QmlValue::Object(id) => id,
        other => panic!("expected menu handle object, got {other:?}"),
    };
    assert_eq!(get_string(runtime.engine(), handle, "_service"), ":1.42");
    assert_eq!(get_string(runtime.engine(), handle, "_path"), "/MenuBar");
    let root_object = match runtime.engine().get_property(handle, "menu").unwrap() {
        QmlValue::Object(id) => id,
        other => panic!("expected root QsMenuEntry object, got {other:?}"),
    };
    let children = model_values(runtime.engine(), root_object, "children");
    assert_eq!(children.len(), 3);
    assert_eq!(get_string(runtime.engine(), children[0], "text"), "File");
    assert!(get_bool(runtime.engine(), children[0], "hasChildren"));
    assert_eq!(get_string(runtime.engine(), children[1], "text"), "Shuffle");
    assert_eq!(get_number(runtime.engine(), children[1], "buttonType"), 1.0);
    assert_eq!(get_number(runtime.engine(), children[1], "checkState"), 1.0);
    assert!(get_bool(runtime.engine(), children[2], "isSeparator"));
    let nested = model_values(runtime.engine(), children[0], "children");
    assert_eq!(nested.len(), 1);
    assert_eq!(get_string(runtime.engine(), nested[0], "text"), "Open");

    let dbusmenu = runtime.service_object("DBusMenu").unwrap();
    assert_eq!(get_number(runtime.engine(), dbusmenu, "revision"), 9.0);
    assert!(matches!(
        runtime.engine().get_property(dbusmenu, "root").unwrap(),
        QmlValue::Object(_)
    ));

    // QsMenuOpener is a QML-created object whose methods operate on the handle.
    let root_id = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.DBusMenu
            QtObject {
                property var opener: QsMenuOpener {}
                property var menuHandle
            }
            "#,
        )
        .unwrap();
    let opener = match runtime.engine().get_property(root_id, "opener").unwrap() {
        QmlValue::Object(id) => id,
        other => panic!("expected opener object, got {other:?}"),
    };
    runtime
        .engine_mut()
        .set_property(opener, "menuHandle", QmlValue::Object(handle))
        .unwrap();
    runtime
        .engine_mut()
        .invoke(opener, "open", vec![])
        .unwrap();
    assert!(get_bool(runtime.engine(), opener, "opened"));
    runtime
        .engine_mut()
        .invoke(opener, "close", vec![])
        .unwrap();
    assert!(!get_bool(runtime.engine(), opener, "opened"));
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
}

#[test]
fn network_and_bluetooth_injected_snapshots_map_devices() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let snapshot = NetworkSnapshot {
        available: true,
        wifi_enabled: true,
        wifi_hardware_enabled: true,
        connectivity: 4,
        devices: vec![NetworkDeviceInfo {
            path: "/org/freedesktop/NetworkManager/Devices/1".into(),
            interface: "wlan0".into(),
            device_type: 2,
            state: 100,
            ip4: "192.168.1.10".into(),
            active_connection: "/org/freedesktop/NetworkManager/ActiveConnection/1".into(),
            wifi: true,
            wifi_enabled: true,
            networks: vec![WifiNetworkInfo {
                path: "/org/freedesktop/NetworkManager/AccessPoint/1".into(),
                ssid: "Home".into(),
                strength: 80,
                security: 3,
                active: true,
                mode: 2,
            }],
        }],
        connections: Vec::new(),
        settings: vec![NetworkSettingInfo {
            path: "/org/freedesktop/NetworkManager/Settings/1".into(),
            id: "Home".into(),
            uuid: "uuid-home".into(),
            connection_type: "802-11-wireless".into(),
            interface_name: "wlan0".into(),
        }],
    };
    runtime.inject_service_event(ServiceEvent::Network(snapshot));
    let networking = runtime.service_object("Networking").unwrap();
    assert!(get_bool(runtime.engine(), networking, "wifiEnabled"));
    assert_eq!(get_number(runtime.engine(), networking, "connectivity"), 4.0);
    let devices = model_values(runtime.engine(), networking, "devices");
    assert_eq!(devices.len(), 1);
    assert_eq!(get_string(runtime.engine(), devices[0], "name"), "wlan0");
    assert!(get_bool(runtime.engine(), devices[0], "connected"));
    let networks = model_values(runtime.engine(), devices[0], "networks");
    assert_eq!(networks.len(), 1);
    assert_eq!(get_string(runtime.engine(), networks[0], "name"), "Home");
    assert_eq!(get_number(runtime.engine(), networks[0], "signalStrength"), 80.0);

    let mut adapter = BluetoothAdapter::new("/org/bluez/hci0");
    adapter.address = "00:11:22:33:44:55".into();
    adapter.powered = true;
    adapter.name = "Adapter".into();
    let mut device = BluetoothDevice::new("/org/bluez/hci0/dev_AA", "AA:BB:CC:DD:EE:FF");
    device.adapter = "/org/bluez/hci0".into();
    device.alias = "Headphones".into();
    device.connected = true;
    device.battery_percent = Some(75);
    runtime.inject_service_event(ServiceEvent::Bluetooth(BluetoothSnapshot {
        adapters: vec![adapter],
        devices: vec![device],
    }));
    let bluetooth = runtime.service_object("Bluetooth").unwrap();
    let adapters = model_values(runtime.engine(), bluetooth, "adapters");
    assert_eq!(adapters.len(), 1);
    assert!(get_bool(runtime.engine(), adapters[0], "enabled"));
    let devices = model_values(runtime.engine(), bluetooth, "devices");
    assert_eq!(devices.len(), 1);
    assert_eq!(get_string(runtime.engine(), devices[0], "address"), "AA:BB:CC:DD:EE:FF");
    assert_eq!(get_string(runtime.engine(), devices[0], "alias"), "Headphones");
    assert!(get_bool(runtime.engine(), devices[0], "connected"));
    assert_eq!(get_number(runtime.engine(), devices[0], "battery"), 75.0);
    assert!(matches!(
        runtime.engine().get_property(bluetooth, "defaultAdapter").unwrap(),
        QmlValue::Object(_)
    ));
}

const PW_DUMP: &str = r#"[
  {"id": 30, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"node.name": "alsa_output.pci", "node.description": "Speakers", "media.class": "Audio/Sink", "audio.channels": 2}, "params": {"Props": [{"channelVolumes": [0.5, 0.5], "mute": false}]}}},
  {"id": 31, "type": "PipeWire:Interface:Node", "info": {"state": "suspended", "props": {"node.name": "alsa_input.pci", "node.description": "Mic", "media.class": "Audio/Source", "audio.channels": 1}, "params": {"Props": [{"channelVolumes": [0.8], "mute": true}]}}},
  {"id": 60, "type": "PipeWire:Interface:Link", "info": {"output-node-id": 31, "input-node-id": 30, "state": "active"}},
  {"id": 70, "type": "PipeWire:Interface:Metadata", "props": {"metadata.name": "default"}, "metadata": [{"key": "default.audio.sink", "value": "{\"name\":\"alsa_output.pci\"}"}, {"key": "default.audio.source", "value": "{\"name\":\"alsa_input.pci\"}"}]}
]"#;

#[test]
fn pipewire_injected_dump_populates_nodes_links_defaults_and_setters() {
    let config = RuntimeConfig::isolated().with_pipewire_dump(PW_DUMP);
    let mut runtime = Runtime::with_config(config);
    runtime.poll_services();
    let pipewire = runtime.service_object("Pipewire").unwrap();
    assert!(get_bool(runtime.engine(), pipewire, "ready"));
    let nodes = model_values(runtime.engine(), pipewire, "nodes");
    assert_eq!(nodes.len(), 2);
    let sink = nodes[0];
    assert_eq!(get_string(runtime.engine(), sink, "name"), "alsa_output.pci");
    assert!(get_bool(runtime.engine(), sink, "isSink"));
    let audio = match runtime.engine().get_property(sink, "audio").unwrap() {
        QmlValue::Object(id) => id,
        other => panic!("expected audio object, got {other:?}"),
    };
    assert_eq!(get_number(runtime.engine(), audio, "volume"), 0.5);
    assert!(!get_bool(runtime.engine(), audio, "muted"));
    let source = nodes[1];
    assert!(get_bool(runtime.engine(), source, "isSource"));
    let links = model_values(runtime.engine(), pipewire, "links");
    assert_eq!(links.len(), 1);
    assert_eq!(get_number(runtime.engine(), links[0], "state"), 4.0);
    let default_sink = runtime
        .engine()
        .get_property(pipewire, "defaultAudioSink")
        .unwrap();
    assert_eq!(default_sink, QmlValue::Object(sink));
    let default_source = runtime
        .engine()
        .get_property(pipewire, "defaultAudioSource")
        .unwrap();
    assert_eq!(default_source, QmlValue::Object(source));

    runtime
        .engine_mut()
        .invoke(
            pipewire,
            "setVolume",
            vec![QmlValue::Number(30.0), QmlValue::Number(0.25)],
        )
        .unwrap();
    assert_eq!(get_number(runtime.engine(), audio, "volume"), 0.25);
    runtime
        .engine_mut()
        .invoke(
            pipewire,
            "setMuted",
            vec![QmlValue::Number(30.0), QmlValue::Bool(true)],
        )
        .unwrap();
    assert!(get_bool(runtime.engine(), audio, "muted"));
}

#[test]
fn raw_level_source_uses_pure_fallback_and_stops_cleanly() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {
                property var raw: RawLevelSource {}
            }
            "#,
        )
        .unwrap();
    let raw = match runtime.engine().get_property(root, "raw").unwrap() {
        QmlValue::Object(id) => id,
        other => panic!("expected RawLevelSource, got {other:?}"),
    };
    runtime
        .engine_mut()
        .set_property(raw, "bands", QmlValue::Number(4.0))
        .unwrap();
    runtime
        .engine_mut()
        .set_property(raw, "running", QmlValue::Bool(true))
        .unwrap();
    assert!(get_bool(runtime.engine(), raw, "running"));
    runtime.engine_mut().flush();
    runtime.poll_services();
    runtime.engine_mut().flush();
    let levels = match runtime.engine().get_property(raw, "levels").unwrap() {
        QmlValue::Array(items) => items,
        other => panic!("expected levels array, got {other:?}"),
    };
    assert_eq!(levels.len(), 4);
    assert!(get_number(runtime.engine(), raw, "peak") > 0.0);
    runtime
        .engine_mut()
        .set_property(raw, "running", QmlValue::Bool(false))
        .unwrap();
    assert!(!get_bool(runtime.engine(), raw, "running"));
}

#[test]
fn notification_server_supports_actions_hints_inline_reply_and_close_reasons() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Services.Notifications
            QtObject {
                id: root
                property int notificationsSeen: 0
                property int closedReason: -1
                property string lastAction: ""
                property var server: NotificationServer {
                    id: server
                    onNotification: function(n) { root.notificationsSeen += 1; }
                    onClosed: function(id, reason) { root.closedReason = reason; }
                    onActionInvoked: function(id, action) { root.lastAction = action; }
                }
            }
            "#,
        )
        .unwrap();
    let server = match runtime.engine().get_property(root, "server").unwrap() {
        QmlValue::Object(id) => id,
        other => panic!("expected server, got {other:?}"),
    };
    let mut request = BTreeMap::new();
    request.insert("appName".into(), QmlValue::String("mail".into()));
    request.insert("summary".into(), QmlValue::String("New mail".into()));
    request.insert("body".into(), QmlValue::String("Hello".into()));
    request.insert("hasInlineReply".into(), QmlValue::Bool(true));
    request.insert(
        "inlineReplyPlaceholder".into(),
        QmlValue::String("Reply…".into()),
    );
    request.insert(
        "actions".into(),
        QmlValue::Array(vec![
            QmlValue::String("Reply".into()),
            QmlValue::String("Open".into()),
        ]),
    );
    request.insert("urgency".into(), QmlValue::Number(2.0));
    let id = runtime
        .engine_mut()
        .invoke(server, "notify", vec![QmlValue::Map(request)])
        .unwrap();
    assert_eq!(id, QmlValue::Number(1.0));
    runtime.engine_mut().flush();
    assert_eq!(
        get_number(runtime.engine(), root, "notificationsSeen"),
        1.0
    );
    let notifications = model_values(runtime.engine(), server, "notifications");
    assert_eq!(notifications.len(), 1);
    let notification = notifications[0];
    assert_eq!(get_string(runtime.engine(), notification, "summary"), "New mail");
    assert_eq!(get_string(runtime.engine(), notification, "appName"), "mail");
    assert_eq!(get_number(runtime.engine(), notification, "urgency"), 2.0);
    assert!(get_bool(runtime.engine(), notification, "hasInlineReply"));
    assert_eq!(
        get_string(runtime.engine(), notification, "inlineReplyPlaceholder"),
        "Reply…"
    );
    let actions = match runtime.engine().get_property(notification, "actions").unwrap() {
        QmlValue::Array(items) => items,
        other => panic!("expected actions, got {other:?}"),
    };
    assert_eq!(actions.len(), 2);
    let action = match actions[0] {
        QmlValue::Object(id) => id,
        _ => panic!("expected action object"),
    };
    assert_eq!(get_string(runtime.engine(), action, "text"), "Reply");
    runtime
        .engine_mut()
        .invoke(action, "invoke", vec![])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(
        get_string(runtime.engine(), root, "lastAction"),
        "action-0"
    );
    runtime
        .engine_mut()
        .invoke(server, "dismiss", vec![QmlValue::Number(1.0)])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(get_number(runtime.engine(), root, "closedReason"), 2.0);
    let notifications = model_values(runtime.engine(), server, "notifications");
    assert!(notifications.is_empty());
}

#[test]
fn greetd_type_and_service_metadata_are_registered() {
    let runtime = Runtime::new();
    let types = runtime.engine().types();
    for name in [
        "Greetd",
        "GreetdState",
        "PowerProfiles",
        "powerProfileHold",
        "QsMenuAnchor",
        "QsMenuHandle",
        "PwNodePeakMonitor",
    ] {
        assert!(types.get(name).is_some(), "missing type {name}");
    }
    let greetd = runtime.service_object("Greetd").unwrap();
    assert!(!get_bool(runtime.engine(), greetd, "available"));
    assert_eq!(get_number(runtime.engine(), greetd, "state"), 0.0);
    let mpris = types.get("MprisPlayer").unwrap();
    for prop in [
        "trackArtUrl",
        "metadata",
        "position",
        "loopState",
        "supportedMimeTypes",
    ] {
        assert!(mpris.property(prop).is_some(), "missing MprisPlayer.{prop}");
    }
    let notification = types.get("NotificationServer").unwrap();
    for prop in ["inlineReplySupported", "trackedNotifications", "capabilities"] {
        assert!(
            notification.property(prop).is_some(),
            "missing NotificationServer.{prop}"
        );
    }
}

#[test]
fn greetd_socket_backend_drives_qml_state_and_signals() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    let dir = std::env::temp_dir().join(format!(
        "kani-greetd-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("socket");
    let listener = UnixListener::bind(&socket).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.contains("create_session"));
        writeln!(
            stream,
            "{{\"type\":\"auth_message\",\"auth_message_type\":\"secret\",\"auth_message\":\"Password:\"}}"
        )
        .unwrap();
        stream.flush().unwrap();
        line.clear();
        reader.read_line(&mut line).unwrap();
        assert!(line.contains("post_auth_message_response"));
        writeln!(stream, "{{\"type\":\"success\"}}").unwrap();
        stream.flush().unwrap();
        line.clear();
        reader.read_line(&mut line).unwrap();
        assert!(line.contains("start_session"));
        assert!(line.contains("sway"));
        writeln!(stream, "{{\"type\":\"success\"}}").unwrap();
        stream.flush().unwrap();
    });

    let config = RuntimeConfig::isolated().with_greetd_socket(&socket);
    let mut runtime = Runtime::with_config(config);
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Services.Greetd
            QtObject {
                id: root
                property bool gotAuth: false
                property bool authWasSecret: false
                property bool gotFailure: false
                property bool ready: false
                property bool launched: false
                property bool gotError: false
                property var greetd: Greetd {
                    id: greetd
                    onAuthMessage: function(message, error, responseRequired, echoResponse) {
                        root.gotAuth = true;
                        root.authWasSecret = responseRequired && !echoResponse;
                    }
                    onAuthFailure: function(message) { root.gotFailure = true; }
                    onReadyToLaunch: { root.ready = true; }
                    onLaunched: { root.launched = true; }
                    onError: function(error) { root.gotError = true; }
                }
            }
            "#,
        )
        .unwrap();
    let greetd = match runtime.engine().get_property(root, "greetd").unwrap() {
        QmlValue::Object(id) => id,
        other => panic!("expected Greetd object, got {other:?}"),
    };
    runtime
        .engine_mut()
        .invoke(
            greetd,
            "createSession",
            vec![QmlValue::String("alice".into())],
        )
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        runtime.poll_services();
        runtime.engine_mut().flush();
        if get_bool(runtime.engine(), root, "gotAuth") {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "timed out awaiting auth prompt");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(get_bool(runtime.engine(), root, "authWasSecret"));
    assert_eq!(get_number(runtime.engine(), greetd, "state"), 1.0);
    assert_eq!(get_string(runtime.engine(), greetd, "user"), "alice");

    runtime
        .engine_mut()
        .invoke(
            greetd,
            "respond",
            vec![QmlValue::String("secret".into())],
        )
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        runtime.poll_services();
        runtime.engine_mut().flush();
        if get_bool(runtime.engine(), root, "ready") {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "timed out awaiting ready");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(get_number(runtime.engine(), greetd, "state"), 2.0);

    runtime
        .engine_mut()
        .invoke(
            greetd,
            "launch",
            vec![
                QmlValue::Array(vec![QmlValue::String("sway".into())]),
                QmlValue::Array(vec![QmlValue::String("HOME=/home/alice".into())]),
                QmlValue::Bool(false),
            ],
        )
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        runtime.poll_services();
        runtime.engine_mut().flush();
        if get_bool(runtime.engine(), root, "launched") {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "timed out awaiting launch");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(get_number(runtime.engine(), greetd, "state"), 4.0);
    assert!(!get_bool(runtime.engine(), root, "gotError"));
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
