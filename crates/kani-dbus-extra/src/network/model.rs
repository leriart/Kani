// SPDX-License-Identifier: AGPL-3.0-only
//! Pure NetworkManager model and property/signal mapping.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use kani_shell::services::{ConnectionState, NetworkConnection};

use crate::error::{DbusExtraError, Result};
use crate::network::proxy::{
    NM_ACCESS_POINT_INTERFACE, NM_INTERFACE, NM_SETTINGS_INTERFACE, NM_WIRELESS_INTERFACE,
};
use crate::value::{
    PropMap, PropValue, get_bool, get_bytes, get_i32, get_str, get_str_list, get_u32, get_u64,
    get_map,
};

/// NetworkManager connectivity state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetworkConnectivity {
    #[default]
    Unknown,
    None,
    Portal,
    Limited,
    Full,
}

impl NetworkConnectivity {
    pub fn from_u32(value: u32) -> Self {
        match value {
            1 => Self::None,
            2 => Self::Portal,
            3 => Self::Limited,
            4 => Self::Full,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::None => "none",
            Self::Portal => "portal",
            Self::Limited => "limited",
            Self::Full => "full",
        }
    }
}

/// Coarse NMDeviceType classification (raw type is kept on the device too).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeviceType {
    #[default]
    Unknown,
    Ethernet,
    Wifi,
    Bluetooth,
    Modem,
    Bond,
    Vlan,
    Bridge,
    Tun,
    WireGuard,
    Loopback,
    Other,
}

impl DeviceType {
    pub fn from_u32(value: u32) -> Self {
        match value {
            1 => Self::Ethernet,
            2 => Self::Wifi,
            5 => Self::Bluetooth,
            8 => Self::Modem,
            10 => Self::Bond,
            11 => Self::Vlan,
            13 => Self::Bridge,
            16 => Self::Tun,
            29 => Self::WireGuard,
            32 => Self::Loopback,
            0 => Self::Unknown,
            _ => Self::Other,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Ethernet => "ethernet",
            Self::Wifi => "wifi",
            Self::Bluetooth => "bluetooth",
            Self::Modem => "modem",
            Self::Bond => "bond",
            Self::Vlan => "vlan",
            Self::Bridge => "bridge",
            Self::Tun => "tun",
            Self::WireGuard => "wireguard",
            Self::Loopback => "loopback",
            Self::Other => "other",
        }
    }
}

/// Wi-Fi security classification derived from NM AP flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WifiSecurityType {
    #[default]
    Unknown,
    Open,
    Wep,
    WpaPsk,
    Wpa2Psk,
    Wpa3Sae,
    Enterprise,
}

impl WifiSecurityType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Open => "open",
            Self::Wep => "wep",
            Self::WpaPsk => "wpa-psk",
            Self::Wpa2Psk => "wpa2-psk",
            Self::Wpa3Sae => "wpa3-sae",
            Self::Enterprise => "enterprise",
        }
    }
}

const AP_FLAG_PRIVACY: u32 = 0x1;
const SEC_PAIR_WEP40: u32 = 0x1;
const SEC_PAIR_WEP104: u32 = 0x2;
const SEC_GROUP_WEP40: u32 = 0x10;
const SEC_GROUP_WEP104: u32 = 0x20;
const SEC_KEY_MGMT_802_1X: u32 = 0x200;
const SEC_KEY_MGMT_SAE: u32 = 0x400;
const SEC_KEY_MGMT_OWE: u32 = 0x800;
const SEC_KEY_MGMT_EAP_SUITE_B_192: u32 = 0x2000;
const WEP_BITS: u32 =
    SEC_PAIR_WEP40 | SEC_PAIR_WEP104 | SEC_GROUP_WEP40 | SEC_GROUP_WEP104;

/// Maps NetworkManager `(Flags, WpaFlags, RsnFlags)` to a security type.
pub fn classify_wifi_security(ap_flags: u32, wpa_flags: u32, rsn_flags: u32) -> WifiSecurityType {
    let privacy = ap_flags & AP_FLAG_PRIVACY != 0;
    let enterprise = (rsn_flags & (SEC_KEY_MGMT_802_1X | SEC_KEY_MGMT_EAP_SUITE_B_192) != 0)
        || (wpa_flags & SEC_KEY_MGMT_802_1X != 0);
    if enterprise {
        return WifiSecurityType::Enterprise;
    }
    if rsn_flags & (SEC_KEY_MGMT_SAE | SEC_KEY_MGMT_OWE) != 0 {
        return WifiSecurityType::Wpa3Sae;
    }
    if rsn_flags != 0 {
        return WifiSecurityType::Wpa2Psk;
    }
    if wpa_flags != 0 {
        let wpa_transient = wpa_flags & !WEP_BITS;
        if wpa_transient == 0 {
            return WifiSecurityType::Wep;
        }
        return WifiSecurityType::WpaPsk;
    }
    if privacy {
        return WifiSecurityType::Wep;
    }
    WifiSecurityType::Open
}

/// One Wi-Fi access point mapped into a shell-friendly model.
#[derive(Debug, Clone, PartialEq)]
pub struct WifiNetwork {
    pub path: String,
    pub ssid: String,
    pub ssid_bytes: Vec<u8>,
    pub bssid: String,
    pub strength: u8,
    pub frequency: u32,
    pub max_bitrate: u32,
    pub mode: u32,
    pub security: WifiSecurityType,
    pub ap_flags: u32,
    pub wpa_flags: u32,
    pub rsn_flags: u32,
    pub last_seen: i32,
    pub active: bool,
}

impl WifiNetwork {
    pub fn parse(path: impl Into<String>, props: &PropMap) -> Self {
        let path = path.into();
        let ssid_bytes = get_bytes(props, "Ssid")
            .map(|bytes| bytes.to_vec())
            .or_else(|| get_str(props, "Ssid").map(|s| s.as_bytes().to_vec()))
            .unwrap_or_default();
        let ssid = String::from_utf8_lossy(&ssid_bytes).into_owned();
        let ap_flags = get_u32(props, "Flags").unwrap_or(0);
        let wpa_flags = get_u32(props, "WpaFlags").unwrap_or(0);
        let rsn_flags = get_u32(props, "RsnFlags").unwrap_or(0);
        Self {
            path,
            ssid,
            ssid_bytes,
            bssid: get_str(props, "HwAddress").unwrap_or_default().to_string(),
            strength: props
                .get("Strength")
                .and_then(PropValue::as_u8)
                .or_else(|| get_u32(props, "Strength").map(|v| v.min(100) as u8))
                .unwrap_or(0),
            frequency: get_u32(props, "Frequency").unwrap_or(0),
            max_bitrate: get_u32(props, "MaxBitrate").unwrap_or(0),
            mode: get_u32(props, "Mode").unwrap_or(0),
            security: classify_wifi_security(ap_flags, wpa_flags, rsn_flags),
            ap_flags,
            wpa_flags,
            rsn_flags,
            last_seen: get_i32(props, "LastSeen").unwrap_or(0),
            active: false,
        }
    }

    /// Applies a `PropertiesChanged` map; returns whether anything changed.
    pub fn apply_properties(&mut self, changed: &PropMap) -> bool {
        let before = self.clone();
        let mut flags_changed = false;
        for (key, value) in changed {
            match key.as_str() {
                "Ssid" => {
                    self.ssid_bytes = value
                        .as_bytes()
                        .map(|bytes| bytes.to_vec())
                        .or_else(|| value.as_str().map(|s| s.as_bytes().to_vec()))
                        .unwrap_or_default();
                    self.ssid = String::from_utf8_lossy(&self.ssid_bytes).into_owned();
                }
                "HwAddress" => {
                    if let Some(v) = value.as_str() {
                        self.bssid = v.to_string();
                    }
                }
                "Strength" => {
                    if let Some(v) = value.as_u8() {
                        self.strength = v;
                    }
                }
                "Frequency" => {
                    if let Some(v) = value.as_u32() {
                        self.frequency = v;
                    }
                }
                "MaxBitrate" => {
                    if let Some(v) = value.as_u32() {
                        self.max_bitrate = v;
                    }
                }
                "Mode" => {
                    if let Some(v) = value.as_u32() {
                        self.mode = v;
                    }
                }
                "Flags" => {
                    if let Some(v) = value.as_u32() {
                        self.ap_flags = v;
                        flags_changed = true;
                    }
                }
                "WpaFlags" => {
                    if let Some(v) = value.as_u32() {
                        self.wpa_flags = v;
                        flags_changed = true;
                    }
                }
                "RsnFlags" => {
                    if let Some(v) = value.as_u32() {
                        self.rsn_flags = v;
                        flags_changed = true;
                    }
                }
                "LastSeen" => {
                    if let Some(v) = value.as_i32() {
                        self.last_seen = v;
                    }
                }
                _ => {}
            }
        }
        if flags_changed {
            self.security = classify_wifi_security(self.ap_flags, self.wpa_flags, self.rsn_flags);
        }
        before != *self
    }
}

/// Wireless-specific device state plus its known access points.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WifiDevice {
    pub path: String,
    pub hw_address: String,
    pub perm_hw_address: String,
    pub mode: u32,
    pub bitrate: u32,
    pub active_access_point: Option<String>,
    pub last_scan: i64,
    pub scanning: bool,
    pub networks: BTreeMap<String, WifiNetwork>,
}

impl WifiDevice {
    pub fn parse(path: impl Into<String>, props: &PropMap) -> Self {
        Self {
            path: path.into(),
            hw_address: get_str(props, "HwAddress").unwrap_or_default().to_string(),
            perm_hw_address: get_str(props, "PermHwAddress").unwrap_or_default().to_string(),
            mode: get_u32(props, "Mode").unwrap_or(0),
            bitrate: get_u32(props, "Bitrate").unwrap_or(0),
            active_access_point: get_str(props, "ActiveAccessPoint")
                .filter(|path| !path.is_empty() && *path != "/")
                .map(str::to_string),
            last_scan: get_u64(props, "LastScan")
                .and_then(|v| i64::try_from(v).ok())
                .unwrap_or(0),
            scanning: false,
            networks: BTreeMap::new(),
        }
    }

    pub fn apply_properties(&mut self, changed: &PropMap) -> bool {
        let before = self.clone();
        for (key, value) in changed {
            match key.as_str() {
                "HwAddress" => {
                    if let Some(v) = value.as_str() {
                        self.hw_address = v.to_string();
                    }
                }
                "PermHwAddress" => {
                    if let Some(v) = value.as_str() {
                        self.perm_hw_address = v.to_string();
                    }
                }
                "Mode" => {
                    if let Some(v) = value.as_u32() {
                        self.mode = v;
                    }
                }
                "Bitrate" => {
                    if let Some(v) = value.as_u32() {
                        self.bitrate = v;
                    }
                }
                "ActiveAccessPoint" => {
                    self.active_access_point = value
                        .as_str()
                        .filter(|path| !path.is_empty() && *path != "/")
                        .map(str::to_string);
                }
                "LastScan" => {
                    if let Some(v) = value.as_i64() {
                        self.last_scan = v;
                    }
                }
                _ => {}
            }
        }
        before != *self
    }

    /// Marks the access point matching `active_access_point` (if any).
    pub fn sync_active_access_point(&mut self) {
        let active = self.active_access_point.clone();
        for (path, network) in &mut self.networks {
            network.active = active.as_deref() == Some(path.as_str());
        }
    }
}

/// Wired-specific device properties.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WiredDevice {
    pub hw_address: String,
    pub perm_hw_address: String,
    pub speed: u32,
    pub carrier: bool,
}

impl WiredDevice {
    pub fn parse(props: &PropMap) -> Self {
        Self {
            hw_address: get_str(props, "HwAddress").unwrap_or_default().to_string(),
            perm_hw_address: get_str(props, "PermHwAddress").unwrap_or_default().to_string(),
            speed: get_u32(props, "Speed").unwrap_or(0),
            carrier: get_bool(props, "Carrier").unwrap_or(false),
        }
    }

    pub fn apply_properties(&mut self, changed: &PropMap) -> bool {
        let before = self.clone();
        for (key, value) in changed {
            match key.as_str() {
                "HwAddress" => {
                    if let Some(v) = value.as_str() {
                        self.hw_address = v.to_string();
                    }
                }
                "PermHwAddress" => {
                    if let Some(v) = value.as_str() {
                        self.perm_hw_address = v.to_string();
                    }
                }
                "Speed" => {
                    if let Some(v) = value.as_u32() {
                        self.speed = v;
                    }
                }
                "Carrier" => {
                    if let Some(v) = value.as_bool() {
                        self.carrier = v;
                    }
                }
                _ => {}
            }
        }
        before != *self
    }
}

/// One NetworkManager device (wifi/wired details attached when present).
#[derive(Debug, Clone, PartialEq)]
pub struct NetworkDevice {
    pub path: String,
    pub interface: String,
    pub device_type: DeviceType,
    pub raw_device_type: u32,
    pub state: u32,
    pub state_reason: u32,
    pub active_connection: Option<String>,
    pub managed: bool,
    pub autoconnect: bool,
    pub ip4_config: Option<String>,
    pub ip4_address: Option<String>,
    pub wifi: Option<WifiDevice>,
    pub wired: Option<WiredDevice>,
}

impl Default for NetworkDevice {
    fn default() -> Self {
        Self {
            path: String::new(),
            interface: String::new(),
            device_type: DeviceType::Unknown,
            raw_device_type: 0,
            state: 0,
            state_reason: 0,
            active_connection: None,
            managed: true,
            autoconnect: true,
            ip4_config: None,
            ip4_address: None,
            wifi: None,
            wired: None,
        }
    }
}

impl NetworkDevice {
    pub fn parse(path: impl Into<String>, props: &PropMap) -> Self {
        let path = path.into();
        let raw_device_type = get_u32(props, "DeviceType").unwrap_or(0);
        Self {
            path,
            interface: get_str(props, "Interface").unwrap_or_default().to_string(),
            device_type: DeviceType::from_u32(raw_device_type),
            raw_device_type,
            state: get_u32(props, "State").unwrap_or(0),
            state_reason: get_u32(props, "StateReason").unwrap_or(0),
            active_connection: normalize_object_path(props.get("ActiveConnection")),
            managed: get_bool(props, "Managed").unwrap_or(true),
            autoconnect: get_bool(props, "Autoconnect").unwrap_or(true),
            ip4_config: normalize_object_path(props.get("Ip4Config")),
            ip4_address: None,
            wifi: None,
            wired: None,
        }
    }

    pub fn apply_properties(&mut self, changed: &PropMap) -> bool {
        let before = self.clone();
        for (key, value) in changed {
            match key.as_str() {
                "DeviceType" => {
                    if let Some(v) = value.as_u32() {
                        self.raw_device_type = v;
                        self.device_type = DeviceType::from_u32(v);
                    }
                }
                "Interface" => {
                    if let Some(v) = value.as_str() {
                        self.interface = v.to_string();
                    }
                }
                "State" => {
                    if let Some(v) = value.as_u32() {
                        self.state = v;
                    }
                }
                "StateReason" => {
                    if let Some(v) = value.as_u32() {
                        self.state_reason = v;
                    }
                }
                "ActiveConnection" => {
                    self.active_connection = normalize_object_path(Some(value));
                }
                "Managed" => {
                    if let Some(v) = value.as_bool() {
                        self.managed = v;
                    }
                }
                "Autoconnect" => {
                    if let Some(v) = value.as_bool() {
                        self.autoconnect = v;
                    }
                }
                "Ip4Config" => {
                    self.ip4_config = normalize_object_path(Some(value));
                }
                _ => {}
            }
        }
        before != *self
    }

    pub fn is_wifi(&self) -> bool {
        self.device_type == DeviceType::Wifi
    }

    pub fn is_wired(&self) -> bool {
        self.device_type == DeviceType::Ethernet
    }

    pub fn connected(&self) -> bool {
        self.state == NM_DEVICE_STATE_ACTIVATED
    }

    pub fn state_name(&self) -> &'static str {
        nm_device_state_name(self.state)
    }
}

pub const NM_DEVICE_STATE_ACTIVATED: u32 = 100;

/// Human-readable NMDeviceState name.
pub fn nm_device_state_name(state: u32) -> &'static str {
    match state {
        0 => "unknown",
        10 => "unmanaged",
        20 => "unavailable",
        30 => "disconnected",
        40 => "prepare",
        50 => "config",
        60 => "need-auth",
        70 => "ip-config",
        80 => "ip-check",
        90 => "secondaries",
        100 => "activated",
        110 => "deactivating",
        120 => "failed",
        _ => "other",
    }
}

fn normalize_object_path(value: Option<&PropValue>) -> Option<String> {
    value
        .and_then(PropValue::as_str)
        .filter(|path| !path.is_empty() && *path != "/")
        .map(str::to_string)
}

/// Parsed root `org.freedesktop.NetworkManager` properties.
#[derive(Debug, Clone, PartialEq)]
pub struct NetworkManagerRoot {
    pub version: String,
    pub state: u32,
    pub connectivity: NetworkConnectivity,
    pub networking_enabled: bool,
    pub wifi_enabled: bool,
    pub wifi_hardware_enabled: bool,
    pub active_connections: Vec<String>,
    pub devices: Vec<String>,
}

impl Default for NetworkManagerRoot {
    fn default() -> Self {
        Self {
            version: String::new(),
            state: 0,
            connectivity: NetworkConnectivity::Unknown,
            networking_enabled: true,
            wifi_enabled: false,
            wifi_hardware_enabled: false,
            active_connections: Vec::new(),
            devices: Vec::new(),
        }
    }
}

impl NetworkManagerRoot {
    pub fn parse(props: &PropMap) -> Self {
        let mut root = Self::default();
        root.apply_properties(props);
        root
    }

    pub fn apply_properties(&mut self, props: &PropMap) -> bool {
        let before = self.clone();
        for (key, value) in props {
            match key.as_str() {
                "Version" => {
                    if let Some(v) = value.as_str() {
                        self.version = v.to_string();
                    }
                }
                "State" => {
                    if let Some(v) = value.as_u32() {
                        self.state = v;
                    }
                }
                "Connectivity" => {
                    if let Some(v) = value.as_u32() {
                        self.connectivity = NetworkConnectivity::from_u32(v);
                    }
                }
                "NetworkingEnabled" => {
                    if let Some(v) = value.as_bool() {
                        self.networking_enabled = v;
                    }
                }
                "WirelessEnabled" => {
                    if let Some(v) = value.as_bool() {
                        self.wifi_enabled = v;
                    }
                }
                "WirelessHardwareEnabled" => {
                    if let Some(v) = value.as_bool() {
                        self.wifi_hardware_enabled = v;
                    }
                }
                "ActiveConnections" => {
                    self.active_connections = value.as_str_list().unwrap_or_default();
                }
                "Devices" => {
                    self.devices = value.as_str_list().unwrap_or_default();
                }
                _ => {}
            }
        }
        before != *self
    }
}

/// Parsed `org.freedesktop.NetworkManager.Connection.Active` object.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveConnectionInfo {
    pub connection: NetworkConnection,
    pub settings_path: Option<String>,
    pub is_default: bool,
    pub vpn: bool,
    pub devices: Vec<String>,
}

impl ActiveConnectionInfo {
    pub fn parse(path: impl Into<String>, props: &PropMap) -> Self {
        let path = path.into();
        let id = get_str(props, "Id").unwrap_or_default().to_string();
        let connection_type = get_str(props, "Type").unwrap_or_default().to_string();
        let mut connection = NetworkConnection::new(path, id, connection_type);
        connection.uuid = get_str(props, "Uuid").unwrap_or_default().to_string();
        let state = get_u32(props, "State").unwrap_or(0);
        connection.state = ConnectionState::from_u32(state);
        connection.active = connection.state == ConnectionState::Activated;
        Self {
            connection,
            settings_path: normalize_object_path(props.get("Connection")),
            is_default: get_bool(props, "Default").unwrap_or(false),
            vpn: get_bool(props, "Vpn").unwrap_or(false),
            devices: get_str_list(props, "Devices").unwrap_or_default(),
        }
    }

    pub fn apply_properties(&mut self, changed: &PropMap) -> bool {
        let before = self.clone();
        for (key, value) in changed {
            match key.as_str() {
                "Id" => {
                    if let Some(v) = value.as_str() {
                        self.connection.id = v.to_string();
                    }
                }
                "Uuid" => {
                    if let Some(v) = value.as_str() {
                        self.connection.uuid = v.to_string();
                    }
                }
                "Type" => {
                    if let Some(v) = value.as_str() {
                        self.connection.connection_type = v.to_string();
                    }
                }
                "State" => {
                    if let Some(v) = value.as_u32() {
                        self.connection.state = ConnectionState::from_u32(v);
                        self.connection.active =
                            self.connection.state == ConnectionState::Activated;
                    }
                }
                "Connection" => {
                    self.settings_path = normalize_object_path(Some(value));
                }
                "Default" => {
                    if let Some(v) = value.as_bool() {
                        self.is_default = v;
                    }
                }
                "Vpn" => {
                    if let Some(v) = value.as_bool() {
                        self.vpn = v;
                    }
                }
                "Devices" => {
                    self.devices = value.as_str_list().unwrap_or_default();
                }
                _ => {}
            }
        }
        before != *self
    }
}

/// A configured connection from `Settings.Connection.GetSettings`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NMSettings {
    pub path: String,
    pub id: String,
    pub uuid: String,
    pub connection_type: String,
    pub interface_name: Option<String>,
    pub ssid: Option<String>,
    pub autoconnect: bool,
    pub read_only: bool,
}

impl NMSettings {
    pub fn parse(path: impl Into<String>, props: &PropMap) -> Self {
        let path = path.into();
        let connection = get_map(props, "connection");
        let wireless = get_map(props, "802-11-wireless");
        let id = connection
            .and_then(|map| get_str(map, "id"))
            .unwrap_or(&path)
            .to_string();
        let ssid_bytes = wireless.and_then(|map| get_bytes(map, "ssid")).unwrap_or_default();
        let ssid = if ssid_bytes.is_empty() {
            wireless
                .and_then(|map| get_str(map, "ssid"))
                .map(str::to_string)
        } else {
            Some(String::from_utf8_lossy(ssid_bytes).into_owned())
        };
        Self {
            path,
            id,
            uuid: connection
                .and_then(|map| get_str(map, "uuid"))
                .unwrap_or_default()
                .to_string(),
            connection_type: connection
                .and_then(|map| get_str(map, "type"))
                .unwrap_or_default()
                .to_string(),
            interface_name: connection
                .and_then(|map| get_str(map, "interface-name"))
                .filter(|name| !name.is_empty())
                .map(str::to_string),
            ssid,
            autoconnect: connection.and_then(|map| get_bool(map, "autoconnect")).unwrap_or(true),
            read_only: connection.and_then(|map| get_bool(map, "read-only")).unwrap_or(false),
        }
    }
}

/// Nested connection settings (`a{sa{sv}}`) in owned, testable form.
pub type SettingsDict = BTreeMap<String, BTreeMap<String, PropValue>>;

/// Nested connection settings ready to pass to zbus/NetworkManager.
pub type SettingsDbus = BTreeMap<String, BTreeMap<String, zvariant::Value<'static>>>;

const DEFAULT_WIFI_KEY_MGMT: &str = "wpa-psk";

/// Builds explicit NetworkManager Wi-Fi connection settings.
///
/// `psk = None` or `Some("")` creates an open network without a security
/// section. `key_mgmt` selects `wpa-psk` or `sae` (WPA3) for secured ones.
pub fn build_wifi_settings_with_key_mgmt(
    ssid: &str,
    psk: Option<&str>,
    uuid: &str,
    interface_name: Option<&str>,
    key_mgmt: &str,
) -> SettingsDict {
    let mut settings = SettingsDict::new();

    let mut connection = BTreeMap::new();
    connection.insert("id".into(), PropValue::String(ssid.to_string()));
    connection.insert("type".into(), PropValue::String("802-11-wireless".into()));
    connection.insert("uuid".into(), PropValue::String(uuid.to_string()));
    connection.insert("autoconnect".into(), PropValue::Bool(true));
    if let Some(interface) = interface_name.filter(|name| !name.is_empty()) {
        connection.insert("interface-name".into(), PropValue::String(interface.to_string()));
    }
    settings.insert("connection".into(), connection);

    let mut wireless = BTreeMap::new();
    wireless.insert("ssid".into(), PropValue::Bytes(ssid.as_bytes().to_vec()));
    wireless.insert("mode".into(), PropValue::String("infrastructure".into()));
    let psk = psk.filter(|psk| !psk.is_empty());
    if psk.is_some() {
        wireless.insert(
            "security".into(),
            PropValue::String("802-11-wireless-security".into()),
        );
    }
    settings.insert("802-11-wireless".into(), wireless);

    if let Some(psk) = psk {
        let mut security = BTreeMap::new();
        security.insert("key-mgmt".into(), PropValue::String(key_mgmt.to_string()));
        security.insert("psk".into(), PropValue::String(psk.to_string()));
        settings.insert("802-11-wireless-security".into(), security);
    }

    let mut ipv4 = BTreeMap::new();
    ipv4.insert("method".into(), PropValue::String("auto".into()));
    settings.insert("ipv4".into(), ipv4);

    let mut ipv6 = BTreeMap::new();
    ipv6.insert("method".into(), PropValue::String("auto".into()));
    settings.insert("ipv6".into(), ipv6);

    settings
}

/// Builds settings using `wpa-psk` for any non-empty PSK.
pub fn build_wifi_settings(
    ssid: &str,
    psk: Option<&str>,
    uuid: &str,
    interface_name: Option<&str>,
) -> SettingsDict {
    build_wifi_settings_with_key_mgmt(ssid, psk, uuid, interface_name, DEFAULT_WIFI_KEY_MGMT)
}

/// Converts [`SettingsDict`] into values usable as `a{sa{sv}}` method args.
pub fn settings_to_dbus(settings: &SettingsDict) -> Result<SettingsDbus> {
    let mut out = SettingsDbus::new();
    for (section, values) in settings {
        let mut section_map = BTreeMap::new();
        for (key, value) in values {
            let converted = crate::value::to_value(value).ok_or_else(|| {
                DbusExtraError::InvalidProperty(format!(
                    "cannot convert settings value {section}.{key}"
                ))
            })?;
            section_map.insert(key.clone(), converted);
        }
        out.insert(section.clone(), section_map);
    }
    Ok(out)
}

/// Parses the first IPv4 address from `IP4Config` properties.
pub fn parse_ip4_address(props: &PropMap) -> Option<String> {
    if let Some(PropValue::List(entries)) = props.get("AddressData") {
        for entry in entries {
            if let Some(map) = entry.as_map()
                && let Some(address) = get_str(map, "address")
                && !address.is_empty()
            {
                return Some(address.to_string());
            }
        }
    }
    if let Some(address) = get_str(props, "Address") {
        if !address.is_empty() {
            return Some(address.to_string());
        }
    } else if let Some(PropValue::List(values)) = props.get("Address") {
        // Some versions expose (address, prefix) as a structure/string.
        if let Some(first) = values.first().and_then(PropValue::as_str) {
            return Some(first.to_string());
        }
    }
    None
}

/// Decoded NetworkManager signals used by the event pump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkSignal {
    StateChanged(u32),
    DeviceAdded(String),
    DeviceRemoved(String),
    AccessPointAdded { device: String, access_point: String },
    AccessPointRemoved { device: String, access_point: String },
    SettingsConnectionAdded(String),
    SettingsConnectionRemoved(String),
}

/// Pure signal decoder: maps interface/member/path/argument values.
pub fn decode_signal(
    interface: &str,
    member: &str,
    object_path: &str,
    args: &[PropValue],
) -> Option<NetworkSignal> {
    match (interface, member) {
        (NM_INTERFACE, "StateChanged") => {
            Some(NetworkSignal::StateChanged(args.first()?.as_u32()?))
        }
        (NM_INTERFACE, "DeviceAdded") => {
            Some(NetworkSignal::DeviceAdded(args.first()?.as_str()?.to_string()))
        }
        (NM_INTERFACE, "DeviceRemoved") => {
            Some(NetworkSignal::DeviceRemoved(args.first()?.as_str()?.to_string()))
        }
        (NM_WIRELESS_INTERFACE, "AccessPointAdded") => Some(NetworkSignal::AccessPointAdded {
            device: object_path.to_string(),
            access_point: args.first()?.as_str()?.to_string(),
        }),
        (NM_WIRELESS_INTERFACE, "AccessPointRemoved") => Some(NetworkSignal::AccessPointRemoved {
            device: object_path.to_string(),
            access_point: args.first()?.as_str()?.to_string(),
        }),
        (NM_SETTINGS_INTERFACE, "NewConnection") => Some(
            NetworkSignal::SettingsConnectionAdded(args.first()?.as_str()?.to_string()),
        ),
        (NM_SETTINGS_INTERFACE, "ConnectionRemoved") => Some(
            NetworkSignal::SettingsConnectionRemoved(args.first()?.as_str()?.to_string()),
        ),
        _ => None,
    }
}

/// Generates a UUID-shaped string for new NM connections (no uuid crate).
pub fn generate_uuid() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut a = nanos ^ count.rotate_left(17);
    let mut b = nanos.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ count.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    // SplitMix64 finalizers so the hex digits look uniformly random.
    a = (a ^ (a >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    a = (a ^ (a >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    a ^= a >> 31;
    b = (b ^ (b >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    b = (b ^ (b >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    b ^= b >> 31;
    let variant = (((b >> 48) as u16) & 0x0fff) | 0x8000;
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        (a >> 32) as u32,
        (a >> 16) as u16,
        (a & 0xfff) as u16,
        variant,
        b & 0xffff_ffff_ffff
    )
}

// Keep `NM_ACCESS_POINT_INTERFACE` reachable for pure tests even if only the
// pump uses it indirectly.
pub fn access_point_interface() -> &'static str {
    NM_ACCESS_POINT_INTERFACE
}

#[cfg(test)]
mod tests {
    use super::*;
    use kani_shell::services::NetworkManagerModel;

    fn s(v: &str) -> PropValue {
        PropValue::String(v.into())
    }

    fn ap_props(ssid: &[u8], flags: u32, wpa: u32, rsn: u32) -> PropMap {
        let mut map = PropMap::new();
        map.insert("Ssid".into(), PropValue::Bytes(ssid.to_vec()));
        map.insert("Flags".into(), PropValue::UInt(flags as u64));
        map.insert("WpaFlags".into(), PropValue::UInt(wpa as u64));
        map.insert("RsnFlags".into(), PropValue::UInt(rsn as u64));
        map.insert("HwAddress".into(), s("AA:BB:CC:DD:EE:FF"));
        map.insert("Strength".into(), PropValue::UInt(77));
        map.insert("Frequency".into(), PropValue::UInt(5180));
        map.insert("MaxBitrate".into(), PropValue::UInt(866700));
        map.insert("Mode".into(), PropValue::UInt(2));
        map.insert("LastSeen".into(), PropValue::Int(1234));
        map
    }

    #[test]
    fn security_classification_matrix() {
        assert_eq!(classify_wifi_security(0, 0, 0), WifiSecurityType::Open);
        assert_eq!(classify_wifi_security(0x1, 0, 0), WifiSecurityType::Wep);
        assert_eq!(classify_wifi_security(0x1, 0x1 | 0x10, 0), WifiSecurityType::Wep);
        assert_eq!(classify_wifi_security(0x1, 0x100, 0), WifiSecurityType::WpaPsk);
        assert_eq!(classify_wifi_security(0x1, 0x4 | 0x8 | 0x40 | 0x80 | 0x100, 0), WifiSecurityType::WpaPsk);
        assert_eq!(classify_wifi_security(0x1, 0, 0x8 | 0x80 | 0x100), WifiSecurityType::Wpa2Psk);
        assert_eq!(classify_wifi_security(0x1, 0, 0x400 | 0x100), WifiSecurityType::Wpa3Sae);
        assert_eq!(classify_wifi_security(0x1, 0x200, 0), WifiSecurityType::Enterprise);
        assert_eq!(classify_wifi_security(0x1, 0, 0x200), WifiSecurityType::Enterprise);
        assert_eq!(WifiSecurityType::Wpa2Psk.as_str(), "wpa2-psk");
    }

    #[test]
    fn parses_access_point_and_applies_updates() {
        let props = ap_props(b"HomeNet", 0x1, 0, 0x8 | 0x80 | 0x100);
        let mut ap = WifiNetwork::parse("/AP/1", &props);
        assert_eq!(ap.ssid, "HomeNet");
        assert_eq!(ap.ssid_bytes, b"HomeNet");
        assert_eq!(ap.bssid, "AA:BB:CC:DD:EE:FF");
        assert_eq!(ap.strength, 77);
        assert_eq!(ap.frequency, 5180);
        assert_eq!(ap.security, WifiSecurityType::Wpa2Psk);
        assert_eq!(ap.last_seen, 1234);
        assert!(!ap.active);

        let mut changed = PropMap::new();
        changed.insert("Strength".into(), PropValue::UInt(42));
        changed.insert("RsnFlags".into(), PropValue::UInt(0));
        changed.insert("WpaFlags".into(), PropValue::UInt(0));
        changed.insert("Flags".into(), PropValue::UInt(0));
        changed.insert("Ssid".into(), PropValue::Bytes(b"Renamed".to_vec()));
        assert!(ap.apply_properties(&changed));
        assert_eq!(ap.strength, 42);
        assert_eq!(ap.ssid, "Renamed");
        assert_eq!(ap.security, WifiSecurityType::Open);
        assert!(!ap.apply_properties(&changed));
    }

    #[test]
    fn parses_devices_wifi_wired_and_ip4() {
        let mut props = PropMap::new();
        props.insert("DeviceType".into(), PropValue::UInt(2));
        props.insert("Interface".into(), s("wlan0"));
        props.insert("State".into(), PropValue::UInt(100));
        props.insert("StateReason".into(), PropValue::UInt(0));
        props.insert("ActiveConnection".into(), s("/Active/1"));
        props.insert("Managed".into(), PropValue::Bool(true));
        props.insert("Autoconnect".into(), PropValue::Bool(false));
        props.insert("Ip4Config".into(), s("/IP4/1"));
        let mut device = NetworkDevice::parse("/Devices/1", &props);
        assert_eq!(device.device_type, DeviceType::Wifi);
        assert_eq!(device.interface, "wlan0");
        assert!(device.is_wifi());
        assert!(device.connected());
        assert_eq!(device.state_name(), "activated");
        assert_eq!(device.active_connection.as_deref(), Some("/Active/1"));
        assert!(!device.autoconnect);
        assert_eq!(device.ip4_config.as_deref(), Some("/IP4/1"));

        let mut wifi_props = PropMap::new();
        wifi_props.insert("HwAddress".into(), s("00:11:22:33:44:55"));
        wifi_props.insert("PermHwAddress".into(), s("00:11:22:33:44:55"));
        wifi_props.insert("Mode".into(), PropValue::UInt(2));
        wifi_props.insert("Bitrate".into(), PropValue::UInt(5400));
        wifi_props.insert("ActiveAccessPoint".into(), s("/AP/1"));
        wifi_props.insert("LastScan".into(), PropValue::Int(99));
        let mut wifi = WifiDevice::parse("/Devices/1", &wifi_props);
        assert_eq!(wifi.hw_address, "00:11:22:33:44:55");
        assert_eq!(wifi.active_access_point.as_deref(), Some("/AP/1"));
        assert_eq!(wifi.last_scan, 99);
        wifi.networks.insert(
            "/AP/1".into(),
            WifiNetwork::parse("/AP/1", &ap_props(b"Net", 0, 0, 0)),
        );
        wifi.networks.insert(
            "/AP/2".into(),
            WifiNetwork::parse("/AP/2", &ap_props(b"Other", 0, 0, 0)),
        );
        wifi.sync_active_access_point();
        assert!(wifi.networks["/AP/1"].active);
        assert!(!wifi.networks["/AP/2"].active);
        let mut changed = PropMap::new();
        changed.insert("ActiveAccessPoint".into(), s("/AP/2"));
        changed.insert("Bitrate".into(), PropValue::UInt(8667));
        assert!(wifi.apply_properties(&changed));
        wifi.sync_active_access_point();
        assert!(wifi.networks["/AP/2"].active);
        assert!(!wifi.networks["/AP/1"].active);
        device.wifi = Some(wifi);

        let mut wired_props = PropMap::new();
        wired_props.insert("HwAddress".into(), s("00:aa"));
        wired_props.insert("Speed".into(), PropValue::UInt(1000));
        wired_props.insert("Carrier".into(), PropValue::Bool(true));
        let mut wired = WiredDevice::parse(&wired_props);
        assert_eq!(wired.speed, 1000);
        assert!(wired.carrier);
        let mut wired_changed = PropMap::new();
        wired_changed.insert("Carrier".into(), PropValue::Bool(false));
        assert!(wired.apply_properties(&wired_changed));
        assert!(!wired.carrier);

        let mut ip4_props = PropMap::new();
        let mut addr = PropMap::new();
        addr.insert("address".into(), s("192.168.1.23"));
        ip4_props.insert("AddressData".into(), PropValue::List(vec![PropValue::Map(addr)]));
        assert_eq!(parse_ip4_address(&ip4_props).as_deref(), Some("192.168.1.23"));
        assert_eq!(parse_ip4_address(&PropMap::new()), None);

        device.apply_properties(&changed);
        assert_eq!(device.raw_device_type, 2);
        assert_eq!(DeviceType::from_u32(1), DeviceType::Ethernet);
        assert_eq!(DeviceType::from_u32(999), DeviceType::Other);
        assert_eq!(DeviceType::WireGuard.as_str(), "wireguard");
    }

    #[test]
    fn parses_root_active_connection_and_settings() {
        let mut root_props = PropMap::new();
        root_props.insert("Version".into(), s("1.48.0"));
        root_props.insert("State".into(), PropValue::UInt(70));
        root_props.insert("Connectivity".into(), PropValue::UInt(4));
        root_props.insert("NetworkingEnabled".into(), PropValue::Bool(true));
        root_props.insert("WirelessEnabled".into(), PropValue::Bool(true));
        root_props.insert("WirelessHardwareEnabled".into(), PropValue::Bool(true));
        root_props.insert(
            "ActiveConnections".into(),
            PropValue::StrList(vec!["/Active/1".into()]),
        );
        root_props.insert("Devices".into(), PropValue::StrList(vec!["/Devices/1".into()]));
        let mut root = NetworkManagerRoot::parse(&root_props);
        assert_eq!(root.version, "1.48.0");
        assert_eq!(root.connectivity, NetworkConnectivity::Full);
        assert!(root.wifi_enabled && root.wifi_hardware_enabled);
        assert_eq!(root.active_connections, vec!["/Active/1"]);
        let mut change = PropMap::new();
        change.insert("Connectivity".into(), PropValue::UInt(2));
        change.insert("WirelessEnabled".into(), PropValue::Bool(false));
        assert!(root.apply_properties(&change));
        assert_eq!(root.connectivity, NetworkConnectivity::Portal);
        assert!(!root.wifi_enabled);
        assert!(!root.apply_properties(&change));
        assert_eq!(NetworkConnectivity::from_u32(1).as_str(), "none");

        let mut active_props = PropMap::new();
        active_props.insert("Connection".into(), s("/Settings/1"));
        active_props.insert("Id".into(), s("HomeNet"));
        active_props.insert("Uuid".into(), s("uuid-home"));
        active_props.insert("Type".into(), s("802-11-wireless"));
        active_props.insert("State".into(), PropValue::UInt(2));
        active_props.insert("Default".into(), PropValue::Bool(true));
        active_props.insert("Vpn".into(), PropValue::Bool(false));
        active_props.insert("Devices".into(), PropValue::StrList(vec!["/Devices/1".into()]));
        let mut active = ActiveConnectionInfo::parse("/Active/1", &active_props);
        assert_eq!(active.connection.id, "HomeNet");
        assert_eq!(active.connection.uuid, "uuid-home");
        assert!(active.connection.active);
        assert_eq!(active.settings_path.as_deref(), Some("/Settings/1"));
        assert!(active.is_default);
        assert_eq!(active.devices, vec!["/Devices/1"]);
        let mut model = NetworkManagerModel::new();
        model.update_connection(active.connection.clone());
        assert_eq!(model.active_connection().unwrap().id, "HomeNet");
        let mut active_change = PropMap::new();
        active_change.insert("State".into(), PropValue::UInt(4));
        assert!(active.apply_properties(&active_change));
        assert!(!active.connection.active);
        model.update_connection(active.connection.clone());
        assert!(model.active_connection().is_none());
        assert!(model.drain_events().iter().any(|e| matches!(
            e,
            kani_shell::services::NetworkEvent::Deactivated(path) if path == "/Active/1"
        )));

        let mut settings = PropMap::new();
        let mut conn = PropMap::new();
        conn.insert("id".into(), s("HomeNet"));
        conn.insert("uuid".into(), s("uuid-home"));
        conn.insert("type".into(), s("802-11-wireless"));
        conn.insert("interface-name".into(), s("wlan0"));
        conn.insert("autoconnect".into(), PropValue::Bool(true));
        let mut wireless = PropMap::new();
        wireless.insert("ssid".into(), PropValue::Bytes(b"HomeNet".to_vec()));
        settings.insert("connection".into(), PropValue::Map(conn));
        settings.insert("802-11-wireless".into(), PropValue::Map(wireless));
        let parsed = NMSettings::parse("/Settings/1", &settings);
        assert_eq!(parsed.id, "HomeNet");
        assert_eq!(parsed.uuid, "uuid-home");
        assert_eq!(parsed.connection_type, "802-11-wireless");
        assert_eq!(parsed.interface_name.as_deref(), Some("wlan0"));
        assert_eq!(parsed.ssid.as_deref(), Some("HomeNet"));
        assert!(parsed.autoconnect);
        assert!(!parsed.read_only);
    }

    #[test]
    fn builds_explicit_wifi_settings() {
        let open = build_wifi_settings("Cafe", None, "uuid-1", None);
        assert_eq!(
            open["802-11-wireless"]["ssid"],
            PropValue::Bytes(b"Cafe".to_vec())
        );
        assert!(open["802-11-wireless"].get("security").is_none());
        assert!(!open.contains_key("802-11-wireless-security"));
        assert_eq!(open["ipv4"]["method"], s("auto"));
        assert_eq!(open["ipv6"]["method"], s("auto"));
        assert_eq!(open["connection"]["type"], s("802-11-wireless"));
        assert!(open["connection"].get("interface-name").is_none());
        let dbus_open = settings_to_dbus(&open).unwrap();
        assert!(!dbus_open.is_empty());

        let psk = build_wifi_settings("Home", Some("secret"), "uuid-2", Some("wlan0"));
        assert_eq!(psk["802-11-wireless"]["security"], s("802-11-wireless-security"));
        assert_eq!(psk["802-11-wireless-security"]["key-mgmt"], s("wpa-psk"));
        assert_eq!(psk["802-11-wireless-security"]["psk"], s("secret"));
        assert_eq!(psk["connection"]["interface-name"], s("wlan0"));
        assert_eq!(psk["connection"]["uuid"], s("uuid-2"));

        let sae = build_wifi_settings_with_key_mgmt("Wpa3", Some("secret"), "uuid-3", None, "sae");
        assert_eq!(sae["802-11-wireless-security"]["key-mgmt"], s("sae"));
        let empty = build_wifi_settings("Open", Some(""), "uuid-4", None);
        assert!(!empty.contains_key("802-11-wireless-security"));

        let uuid = generate_uuid();
        assert_eq!(uuid.len(), 36);
        assert_eq!(uuid.chars().nth(14), Some('4'));
        assert!(uuid.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
        assert_ne!(uuid, generate_uuid());
    }

    #[test]
    fn decodes_signals() {
        assert_eq!(
            decode_signal(NM_INTERFACE, "StateChanged", "/org/freedesktop/NetworkManager", &[PropValue::UInt(70)]),
            Some(NetworkSignal::StateChanged(70))
        );
        assert_eq!(
            decode_signal(NM_INTERFACE, "DeviceAdded", "/org/freedesktop/NetworkManager", &[s("/Devices/2")]),
            Some(NetworkSignal::DeviceAdded("/Devices/2".into()))
        );
        assert_eq!(
            decode_signal(NM_INTERFACE, "DeviceRemoved", "/org/freedesktop/NetworkManager", &[s("/Devices/2")]),
            Some(NetworkSignal::DeviceRemoved("/Devices/2".into()))
        );
        assert_eq!(
            decode_signal(
                NM_WIRELESS_INTERFACE,
                "AccessPointAdded",
                "/Devices/1",
                &[s("/AP/2")]
            ),
            Some(NetworkSignal::AccessPointAdded {
                device: "/Devices/1".into(),
                access_point: "/AP/2".into()
            })
        );
        assert_eq!(
            decode_signal(
                NM_WIRELESS_INTERFACE,
                "AccessPointRemoved",
                "/Devices/1",
                &[s("/AP/2")]
            ),
            Some(NetworkSignal::AccessPointRemoved {
                device: "/Devices/1".into(),
                access_point: "/AP/2".into()
            })
        );
        assert_eq!(
            decode_signal(NM_SETTINGS_INTERFACE, "NewConnection", "/Settings", &[s("/Settings/2")]),
            Some(NetworkSignal::SettingsConnectionAdded("/Settings/2".into()))
        );
        assert_eq!(
            decode_signal(NM_SETTINGS_INTERFACE, "ConnectionRemoved", "/Settings", &[s("/Settings/2")]),
            Some(NetworkSignal::SettingsConnectionRemoved("/Settings/2".into()))
        );
        assert_eq!(decode_signal(NM_INTERFACE, "Unknown", "/", &[]), None);
        assert_eq!(decode_signal(NM_INTERFACE, "StateChanged", "/", &[]), None);
        assert_eq!(access_point_interface(), NM_ACCESS_POINT_INTERFACE);
    }
}
