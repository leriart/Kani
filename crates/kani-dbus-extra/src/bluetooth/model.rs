// SPDX-License-Identifier: AGPL-3.0-only
//! Pure BlueZ model and ObjectManager/property/signal mapping.

use std::collections::{BTreeMap, HashMap};

use kani_shell::services::{BluetoothAdapter, BluetoothDevice};
use zbus::zvariant::OwnedObjectPath;

use crate::bluetooth::proxy::{
    ADAPTER_INTERFACE, BATTERY_INTERFACE, DEVICE_INTERFACE, OBJECT_MANAGER_INTERFACE,
    PROPERTIES_INTERFACE,
};
use crate::error::{DbusExtraError, Result};
use crate::value::{PropMap, PropValue, get_bool, get_map, get_str, prop_map_from_hash_map};

/// BlueZ fields not represented in kani-shell's [`BluetoothDevice`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceMeta {
    pub bonded: bool,
    pub wake_allowed: bool,
    pub services_resolved: bool,
    pub pairing: bool,
    pub pairing_failed: bool,
}

impl DeviceMeta {
    pub fn parse(props: &PropMap) -> Self {
        Self {
            bonded: get_bool(props, "Bonded").unwrap_or(false),
            wake_allowed: get_bool(props, "WakeAllowed").unwrap_or(false),
            services_resolved: get_bool(props, "ServicesResolved").unwrap_or(false),
            pairing: false,
            pairing_failed: false,
        }
    }

    pub fn apply_properties(&mut self, changed: &PropMap) -> bool {
        let before = self.clone();
        for (key, value) in changed {
            match key.as_str() {
                "Bonded" => {
                    if let Some(v) = value.as_bool() {
                        self.bonded = v;
                    }
                }
                "WakeAllowed" => {
                    if let Some(v) = value.as_bool() {
                        self.wake_allowed = v;
                    }
                }
                "ServicesResolved" => {
                    if let Some(v) = value.as_bool() {
                        self.services_resolved = v;
                    }
                }
                _ => {}
            }
        }
        before != *self
    }
}

/// Derived BlueZ device state (BlueZ has no State property; it is inferred
/// from Connected/Pairing/paired flags).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BluetoothDeviceState {
    #[default]
    Unknown,
    Disconnected,
    Connected,
    Pairing,
    PairingFailed,
}

impl BluetoothDeviceState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Disconnected => "disconnected",
            Self::Connected => "connected",
            Self::Pairing => "pairing",
            Self::PairingFailed => "pairing-failed",
        }
    }
}

pub fn device_state(device: &BluetoothDevice, meta: &DeviceMeta) -> BluetoothDeviceState {
    if device.path.is_empty() {
        return BluetoothDeviceState::Unknown;
    }
    if meta.pairing {
        BluetoothDeviceState::Pairing
    } else if meta.pairing_failed {
        BluetoothDeviceState::PairingFailed
    } else if device.connected {
        BluetoothDeviceState::Connected
    } else {
        BluetoothDeviceState::Disconnected
    }
}

/// Parses Adapter1 properties.
pub fn parse_adapter(path: impl Into<String>, props: &PropMap) -> BluetoothAdapter {
    let path = path.into();
    let name = get_str(props, "Name")
        .filter(|name| !name.is_empty())
        .or_else(|| get_str(props, "Alias"))
        .unwrap_or_default()
        .to_string();
    BluetoothAdapter {
        path,
        address: get_str(props, "Address").unwrap_or_default().to_string(),
        name,
        powered: get_bool(props, "Powered").unwrap_or(false),
        discoverable: get_bool(props, "Discoverable").unwrap_or(false),
        discovering: get_bool(props, "Discovering").unwrap_or(false),
        pairable: get_bool(props, "Pairable").unwrap_or(false),
    }
}

/// Parses Device1 properties (battery percentage is merged separately).
pub fn parse_device(path: impl Into<String>, props: &PropMap) -> BluetoothDevice {
    let path = path.into();
    let address = get_str(props, "Address").unwrap_or_default().to_string();
    let mut device = BluetoothDevice::new(path, address);
    device.adapter = get_str(props, "Adapter").unwrap_or_default().to_string();
    device.name = get_str(props, "Name").unwrap_or_default().to_string();
    device.alias = get_str(props, "Alias").unwrap_or_default().to_string();
    device.icon = get_str(props, "Icon").unwrap_or_default().to_string();
    device.paired = get_bool(props, "Paired").unwrap_or(false);
    device.trusted = get_bool(props, "Trusted").unwrap_or(false);
    device.connected = get_bool(props, "Connected").unwrap_or(false);
    device.blocked = get_bool(props, "Blocked").unwrap_or(false);
    device.rssi = props.get("RSSI").and_then(|v| v.as_i16());
    device
}

pub fn parse_battery_percentage(props: &PropMap) -> Option<u8> {
    props
        .get("Percentage")
        .and_then(|value| value.as_u8().or_else(|| value.as_u32().map(|v| v.min(100) as u8)))
}

/// Applies `PropertiesChanged` to an adapter; returns whether it changed.
pub fn apply_adapter_properties(adapter: &mut BluetoothAdapter, changed: &PropMap) -> bool {
    let before = adapter.clone();
    for (key, value) in changed {
        match key.as_str() {
            "Address" => {
                if let Some(v) = value.as_str() {
                    adapter.address = v.to_string();
                }
            }
            "Name" | "Alias" => {
                if let Some(v) = value.as_str() {
                    if !v.is_empty() || key == "Name" {
                        adapter.name = v.to_string();
                    }
                }
            }
            "Powered" => {
                if let Some(v) = value.as_bool() {
                    adapter.powered = v;
                }
            }
            "Discoverable" => {
                if let Some(v) = value.as_bool() {
                    adapter.discoverable = v;
                }
            }
            "Discovering" => {
                if let Some(v) = value.as_bool() {
                    adapter.discovering = v;
                }
            }
            "Pairable" => {
                if let Some(v) = value.as_bool() {
                    adapter.pairable = v;
                }
            }
            _ => {}
        }
    }
    before != *adapter
}

/// Applies `PropertiesChanged` to a device; returns whether it changed.
pub fn apply_device_properties(device: &mut BluetoothDevice, changed: &PropMap) -> bool {
    let before = device.clone();
    for (key, value) in changed {
        match key.as_str() {
            "Address" => {
                if let Some(v) = value.as_str() {
                    device.address = v.to_string();
                }
            }
            "Name" => {
                if let Some(v) = value.as_str() {
                    device.name = v.to_string();
                }
            }
            "Alias" => {
                if let Some(v) = value.as_str() {
                    device.alias = v.to_string();
                }
            }
            "Icon" => {
                if let Some(v) = value.as_str() {
                    device.icon = v.to_string();
                }
            }
            "Paired" => {
                if let Some(v) = value.as_bool() {
                    device.paired = v;
                }
            }
            "Trusted" => {
                if let Some(v) = value.as_bool() {
                    device.trusted = v;
                }
            }
            "Connected" => {
                if let Some(v) = value.as_bool() {
                    device.connected = v;
                }
            }
            "Blocked" => {
                if let Some(v) = value.as_bool() {
                    device.blocked = v;
                }
            }
            "Adapter" => {
                if let Some(v) = value.as_str() {
                    device.adapter = v.to_string();
                }
            }
            "RSSI" => {
                device.rssi = value.as_i16();
            }
            _ => {}
        }
    }
    before != *device
}

/// Parsed result of `GetManagedObjects`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ManagedObjects {
    pub adapters: Vec<BluetoothAdapter>,
    pub devices: Vec<BluetoothDevice>,
    pub metas: BTreeMap<String, DeviceMeta>,
}

/// Parses one object's interface map (`a{sa{sv}}`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParsedInterfaces {
    pub adapter: Option<BluetoothAdapter>,
    pub device: Option<BluetoothDevice>,
    pub meta: Option<DeviceMeta>,
    pub battery_percent: Option<u8>,
    pub has_battery: bool,
}

pub fn parse_interfaces(path: &str, interfaces: &PropMap) -> ParsedInterfaces {
    let adapter = get_map(interfaces, ADAPTER_INTERFACE).map(|props| parse_adapter(path, props));
    let device_props = get_map(interfaces, DEVICE_INTERFACE);
    let battery_props = get_map(interfaces, BATTERY_INTERFACE);
    let battery_percent = battery_props.and_then(parse_battery_percentage);
    let device = device_props.map(|props| {
        let mut device = parse_device(path, props);
        device.battery_percent = battery_percent;
        device
    });
    let meta = device_props.map(DeviceMeta::parse);
    ParsedInterfaces {
        adapter,
        device,
        meta,
        battery_percent,
        has_battery: battery_props.is_some(),
    }
}

/// Parses the full ObjectManager map (`o -> interface -> properties`).
pub fn parse_managed_objects(managed: &PropMap) -> Result<ManagedObjects> {
    let mut out = ManagedObjects::default();
    for (path, interfaces_value) in managed {
        let interfaces = interfaces_value.as_map().ok_or_else(|| {
            DbusExtraError::InvalidProperty(format!("object {path} interfaces are not a map"))
        })?;
        let parsed = parse_interfaces(path, interfaces);
        if let Some(adapter) = parsed.adapter {
            out.adapters.push(adapter);
        }
        if let Some(device) = parsed.device {
            out.devices.push(device);
            if let Some(meta) = parsed.meta {
                out.metas.insert(path.clone(), meta);
            }
        }
    }
    out.adapters.sort_by(|a, b| a.path.cmp(&b.path));
    out.devices.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// Converts an ObjectManager `GetManagedObjects` reply into a [`PropMap`].
pub fn managed_objects_to_props(
    objects: HashMap<OwnedObjectPath, HashMap<String, HashMap<String, zvariant::OwnedValue>>>,
) -> PropMap {
    objects
        .into_iter()
        .map(|(path, interfaces)| {
            let iface_map = interfaces
                .into_iter()
                .map(|(iface, props)| (iface, PropValue::Map(prop_map_from_hash_map(props))))
                .collect::<PropMap>();
            (path.to_string(), PropValue::Map(iface_map))
        })
        .collect()
}

/// Decoded BlueZ signal payloads.
#[derive(Debug, Clone, PartialEq)]
pub enum BlueZSignal {
    InterfacesAdded { path: String, interfaces: PropMap },
    InterfacesRemoved { path: String, interfaces: Vec<String> },
    PropertiesChanged {
        path: String,
        interface: String,
        changed: PropMap,
        invalidated: Vec<String>,
    },
}

/// Pure decoder for BlueZ ObjectManager/Properties signals.
pub fn decode_signal(
    interface: &str,
    member: &str,
    object_path: &str,
    args: &[PropValue],
) -> Option<BlueZSignal> {
    match (interface, member) {
        (OBJECT_MANAGER_INTERFACE, "InterfacesAdded") => {
            let path = args.first()?.as_str()?.to_string();
            let interfaces = args.get(1)?.as_map()?.clone();
            Some(BlueZSignal::InterfacesAdded { path, interfaces })
        }
        (OBJECT_MANAGER_INTERFACE, "InterfacesRemoved") => {
            let path = args.first()?.as_str()?.to_string();
            let interfaces = args.get(1)?.as_str_list()?;
            Some(BlueZSignal::InterfacesRemoved { path, interfaces })
        }
        (PROPERTIES_INTERFACE, "PropertiesChanged") => {
            let interface = args.first()?.as_str()?.to_string();
            let changed = args.get(1)?.as_map()?.clone();
            let invalidated = args.get(2).and_then(PropValue::as_str_list).unwrap_or_default();
            Some(BlueZSignal::PropertiesChanged {
                path: object_path.to_string(),
                interface,
                changed,
                invalidated,
            })
        }
        _ => None,
    }
}

/// Derives the adapter path (`/org/bluez/hci0`) from a device path
/// (`/org/bluez/hci0/dev_AA_BB_...`).
pub fn adapter_path_for_device(device_path: &str) -> Option<String> {
    let index = device_path.rfind("/dev_")?;
    if index == 0 {
        return None;
    }
    Some(device_path[..index].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kani_shell::services::{BluetoothEvent, BluetoothModel};

    fn s(v: &str) -> PropValue {
        PropValue::String(v.into())
    }

    fn iface_map(entries: &[(&str, &PropMap)]) -> PropMap {
        entries
            .iter()
            .map(|(name, props)| ((*name).to_string(), PropValue::Map((*props).clone())))
            .collect()
    }

    fn device_props(connected: bool, paired: bool) -> PropMap {
        let mut map = PropMap::new();
        map.insert("Address".into(), s("AA:BB:CC:DD:EE:01"));
        map.insert("Name".into(), s("Headphones"));
        map.insert("Alias".into(), s("My Headphones"));
        map.insert("Icon".into(), s("audio-headphones"));
        map.insert("Adapter".into(), s("/org/bluez/hci0"));
        map.insert("Connected".into(), PropValue::Bool(connected));
        map.insert("Paired".into(), PropValue::Bool(paired));
        map.insert("Bonded".into(), PropValue::Bool(paired));
        map.insert("Trusted".into(), PropValue::Bool(false));
        map.insert("Blocked".into(), PropValue::Bool(false));
        map.insert("WakeAllowed".into(), PropValue::Bool(true));
        map.insert("ServicesResolved".into(), PropValue::Bool(connected));
        map.insert("RSSI".into(), PropValue::Int(-55));
        map
    }

    #[test]
    fn parses_managed_objects_adapters_devices_and_battery() {
        let mut adapter_props = PropMap::new();
        adapter_props.insert("Address".into(), s("00:11:22:33:44:55"));
        adapter_props.insert("Name".into(), s("hci0"));
        adapter_props.insert("Powered".into(), PropValue::Bool(true));
        adapter_props.insert("Discovering".into(), PropValue::Bool(true));
        adapter_props.insert("Pairable".into(), PropValue::Bool(true));

        let mut battery = PropMap::new();
        battery.insert("Percentage".into(), PropValue::UInt(80));

        let mut managed = PropMap::new();
        managed.insert(
            "/org/bluez/hci0".into(),
            PropValue::Map(iface_map(&[(ADAPTER_INTERFACE, &adapter_props)])),
        );
        managed.insert(
            "/org/bluez/hci0/dev_AA".into(),
            PropValue::Map(iface_map(&[
                (DEVICE_INTERFACE, &device_props(true, true)),
                (BATTERY_INTERFACE, &battery),
            ])),
        );
        let parsed = parse_managed_objects(&managed).unwrap();
        assert_eq!(parsed.adapters.len(), 1);
        assert!(parsed.adapters[0].powered);
        assert!(parsed.adapters[0].discovering);
        assert_eq!(parsed.devices.len(), 1);
        let device = &parsed.devices[0];
        assert_eq!(device.alias, "My Headphones");
        assert_eq!(device.display_name(), "My Headphones");
        assert!(device.connected && device.paired);
        assert_eq!(device.battery_percent, Some(80));
        assert_eq!(device.rssi, Some(-55));
        let meta = &parsed.metas["/org/bluez/hci0/dev_AA"];
        assert!(meta.bonded && meta.wake_allowed && meta.services_resolved);
        assert!(!meta.pairing && !meta.pairing_failed);
        assert_eq!(
            device_state(device, meta),
            BluetoothDeviceState::Connected
        );
        assert!(parse_managed_objects(&PropMap::from([("bad".into(), PropValue::Int(1))])).is_err());
    }

    #[test]
    fn updates_properties_and_derived_state() {
        let mut adapter = parse_adapter("/org/bluez/hci0", &PropMap::new());
        assert!(!adapter.powered);
        let mut changed = PropMap::new();
        changed.insert("Powered".into(), PropValue::Bool(true));
        changed.insert("Discoverable".into(), PropValue::Bool(true));
        changed.insert("Name".into(), s("adapter"));
        assert!(apply_adapter_properties(&mut adapter, &changed));
        assert!(adapter.powered && adapter.discoverable);
        assert_eq!(adapter.name, "adapter");
        assert!(!apply_adapter_properties(&mut adapter, &changed));

        let props = device_props(false, false);
        let mut device = parse_device("/org/bluez/hci0/dev_AA", &props);
        let mut meta = DeviceMeta::parse(&props);
        assert_eq!(device_state(&device, &meta), BluetoothDeviceState::Disconnected);
        meta.pairing = true;
        assert_eq!(device_state(&device, &meta), BluetoothDeviceState::Pairing);
        meta.pairing = false;
        meta.pairing_failed = true;
        assert_eq!(device_state(&device, &meta), BluetoothDeviceState::PairingFailed);
        meta.pairing_failed = false;

        let mut changed = PropMap::new();
        changed.insert("Connected".into(), PropValue::Bool(true));
        changed.insert("Paired".into(), PropValue::Bool(true));
        changed.insert("Trusted".into(), PropValue::Bool(true));
        changed.insert("Bonded".into(), PropValue::Bool(true));
        changed.insert("Alias".into(), s("Renamed"));
        changed.insert("RSSI".into(), PropValue::Int(-40));
        assert!(apply_device_properties(&mut device, &changed));
        assert!(meta.apply_properties(&changed));
        assert_eq!(device.alias, "Renamed");
        assert!(device.connected && device.trusted && device.paired);
        assert_eq!(device.rssi, Some(-40));
        assert!(meta.bonded);
        assert_eq!(device_state(&device, &meta), BluetoothDeviceState::Connected);
        assert!(!apply_device_properties(&mut device, &changed));

        // Map into the kani-shell model and check events.
        let mut model = BluetoothModel::offline();
        model.update_adapter(adapter.clone());
        model.update_device(device.clone());
        assert!(model.drain_events().iter().any(|e| matches!(e, BluetoothEvent::DeviceAdded(p) if p == &device.path)));
        let mut battery = PropMap::new();
        battery.insert("Percentage".into(), PropValue::UInt(42));
        let parsed = parse_interfaces(
            &device.path,
            &iface_map(&[(DEVICE_INTERFACE, &props), (BATTERY_INTERFACE, &battery)]),
        );
        assert_eq!(parsed.device.unwrap().battery_percent, Some(42));
        assert!(parsed.meta.is_some());
        let battery_only = parse_interfaces(
            &device.path,
            &iface_map(&[(BATTERY_INTERFACE, &battery)]),
        );
        assert!(battery_only.device.is_none());
        assert!(battery_only.has_battery);
        assert_eq!(battery_only.battery_percent, Some(42));
        assert_eq!(BluetoothDeviceState::Unknown.as_str(), "unknown");
    }

    #[test]
    fn decodes_object_manager_and_property_signals() {
        let interfaces = iface_map(&[(DEVICE_INTERFACE, &device_props(false, false))]);
        let args = vec![s("/org/bluez/hci0/dev_AA"), PropValue::Map(interfaces.clone())];
        assert_eq!(
            decode_signal(OBJECT_MANAGER_INTERFACE, "InterfacesAdded", "/", &args),
            Some(BlueZSignal::InterfacesAdded {
                path: "/org/bluez/hci0/dev_AA".into(),
                interfaces
            })
        );
        let args = vec![
            s("/org/bluez/hci0/dev_AA"),
            PropValue::StrList(vec![DEVICE_INTERFACE.into()]),
        ];
        assert_eq!(
            decode_signal(OBJECT_MANAGER_INTERFACE, "InterfacesRemoved", "/", &args),
            Some(BlueZSignal::InterfacesRemoved {
                path: "/org/bluez/hci0/dev_AA".into(),
                interfaces: vec![DEVICE_INTERFACE.into()]
            })
        );
        let mut changed = PropMap::new();
        changed.insert("Connected".into(), PropValue::Bool(true));
        let args = vec![
            s(DEVICE_INTERFACE),
            PropValue::Map(changed.clone()),
            PropValue::StrList(vec!["ServicesResolved".into()]),
        ];
        assert_eq!(
            decode_signal(PROPERTIES_INTERFACE, "PropertiesChanged", "/org/bluez/hci0/dev_AA", &args),
            Some(BlueZSignal::PropertiesChanged {
                path: "/org/bluez/hci0/dev_AA".into(),
                interface: DEVICE_INTERFACE.into(),
                changed,
                invalidated: vec!["ServicesResolved".into()]
            })
        );
        assert_eq!(
            decode_signal(PROPERTIES_INTERFACE, "PropertiesChanged", "/", &[]),
            None
        );
        assert_eq!(
            adapter_path_for_device("/org/bluez/hci0/dev_AA_BB").as_deref(),
            Some("/org/bluez/hci0")
        );
        assert_eq!(adapter_path_for_device("/dev_AA"), None);
        assert_eq!(adapter_path_for_device("/x"), None);
    }
}
