// SPDX-License-Identifier: AGPL-3.0-only
//! Bus-free public API integration tests.

use std::collections::BTreeMap;

use kani_dbus_extra::bluetooth::model::{
    DeviceMeta, adapter_path_for_device, decode_signal as decode_bluez_signal,
    parse_managed_objects,
};
use kani_dbus_extra::clipboard::{
    ClipboardCommand, ClipboardService, ClipboardTransportKind, CompositorClipboard,
    UnsupportedCompositorClipboard,
};
use kani_dbus_extra::network::model::{
    WifiSecurityType, build_wifi_settings, classify_wifi_security, decode_signal,
};
use kani_dbus_extra::tray::menu::{MenuDiff, diff_menu, parse_layout};
use kani_dbus_extra::tray::{parse_item_properties, parse_registered_item};
use kani_dbus_extra::{DbusExtraError, PropMap, PropValue, connect_address};
use kani_shell::services::clipboard::ClipboardSelection;

fn s(value: &str) -> PropValue {
    PropValue::String(value.into())
}

fn menu_node(id: i32, label: &str, children: Vec<PropValue>) -> PropValue {
    let mut props = BTreeMap::new();
    props.insert("label".into(), s(label));
    PropValue::Structure(vec![
        PropValue::Int(i64::from(id)),
        PropValue::Map(props),
        PropValue::List(children),
    ])
}

#[test]
fn tray_and_menu_mapping_public_flow() {
    let address = parse_registered_item(":1.99/StatusNotifierItem").unwrap();
    assert_eq!(address.bus_name, ":1.99");
    assert_eq!(address.object_path, "/StatusNotifierItem");

    let mut props = PropMap::new();
    props.insert("Id".into(), s("app"));
    props.insert("Title".into(), s("My App"));
    props.insert("Status".into(), s("Passive"));
    props.insert("Category".into(), s("Hardware"));
    props.insert("IconName".into(), s("app-icon"));
    props.insert("Menu".into(), s("/MenuBar"));
    let item = parse_item_properties(":1.99", "/StatusNotifierItem", &props);
    assert_eq!(item.id, "app");
    assert_eq!(item.title, "My App");
    assert_eq!(item.menu_path.as_deref(), Some("/MenuBar"));

    let old_root = parse_layout(1, &menu_node(0, "", vec![menu_node(1, "_Open", vec![])]))
        .unwrap()
        .1;
    let new_root = parse_layout(
        2,
        &menu_node(
            0,
            "",
            vec![menu_node(1, "_Open", vec![]), menu_node(2, "_Quit", vec![])],
        ),
    )
    .unwrap()
    .1;
    let diffs = diff_menu(&old_root, &new_root);
    assert!(matches!(diffs.as_slice(), [MenuDiff::Added { .. }]));
    assert_eq!(new_root.find(1).unwrap().label, "Open");
}

#[test]
fn network_mapping_public_flow() {
    assert_eq!(classify_wifi_security(0, 0, 0), WifiSecurityType::Open);
    assert_eq!(
        classify_wifi_security(1, 0, 0x8 | 0x80 | 0x100),
        WifiSecurityType::Wpa2Psk
    );
    let settings = build_wifi_settings("Home", Some("secret"), "uuid", Some("wlan0"));
    assert_eq!(
        settings["802-11-wireless"]["ssid"],
        PropValue::Bytes(b"Home".to_vec())
    );
    assert_eq!(settings["802-11-wireless-security"]["key-mgmt"], s("wpa-psk"));
    assert_eq!(
        decode_signal(
            "org.freedesktop.NetworkManager",
            "DeviceRemoved",
            "/org/freedesktop/NetworkManager",
            &[s("/org/freedesktop/NetworkManager/Devices/9")],
        ),
        Some(kani_dbus_extra::network::model::NetworkSignal::DeviceRemoved(
            "/org/freedesktop/NetworkManager/Devices/9".into()
        ))
    );
}

#[test]
fn bluetooth_mapping_public_flow() {
    let mut adapter = PropMap::new();
    adapter.insert("Address".into(), s("00:11:22:33:44:55"));
    adapter.insert("Powered".into(), PropValue::Bool(true));
    let mut interfaces = PropMap::new();
    interfaces.insert(
        "org.bluez.Adapter1".into(),
        PropValue::Map(adapter),
    );
    let mut managed = PropMap::new();
    managed.insert("/org/bluez/hci0".into(), PropValue::Map(interfaces));
    let parsed = parse_managed_objects(&managed).unwrap();
    assert_eq!(parsed.adapters.len(), 1);
    assert!(parsed.adapters[0].powered);
    assert_eq!(
        adapter_path_for_device("/org/bluez/hci0/dev_AA").as_deref(),
        Some("/org/bluez/hci0")
    );
    assert!(decode_bluez_signal(
        "org.freedesktop.DBus.Properties",
        "PropertiesChanged",
        "/org/bluez/hci0",
        &[
            s("org.bluez.Adapter1"),
            PropValue::Map(PropMap::new()),
            PropValue::StrList(vec![]),
        ],
    )
    .is_some());
    assert_eq!(DeviceMeta::default().pairing, false);
}

#[test]
fn clipboard_channel_and_stub_public_flow() {
    let (mut service, rx) = ClipboardService::channel();
    service.copy_text("hello", 5).unwrap();
    assert_eq!(service.paste_text().as_deref(), Some("hello"));
    let commands: Vec<ClipboardCommand> = rx.try_iter().collect();
    assert!(matches!(commands[0], ClipboardCommand::Offer { .. }));
    assert_eq!(service.remove_history(0).unwrap().text().as_deref(), Some("hello"));
    assert!(service.history().is_empty());
    assert_eq!(
        ClipboardTransportKind::WaylandDataDevice.implemented_in_this_crate(),
        false
    );
    let mut stub = UnsupportedCompositorClipboard::default();
    assert!(stub.read_selection(ClipboardSelection::Clipboard).is_err());
}

#[test]
fn error_display_and_missing_socket_connection() {
    let err = connect_address("unix:path=/tmp/kani-dbus-extra-missing.sock").unwrap_err();
    let text = err.to_string();
    assert!(!text.is_empty());
    let err = DbusExtraError::NotFound("thing".into());
    assert!(err.to_string().contains("thing"));
    assert!(std::error::Error::source(&err).is_none());
}
