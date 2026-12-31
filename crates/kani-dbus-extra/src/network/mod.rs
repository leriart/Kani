// SPDX-License-Identifier: AGPL-3.0-only
//! NetworkManager D-Bus adapter.
//!
//! Keeps kani-shell's [`NetworkManagerModel`] plus richer device/Wi-Fi models
//! synchronized from `org.freedesktop.NetworkManager` signals and exposes
//! explicit methods for connecting, disconnecting, Wi-Fi power and
//! connectivity checks. Connection setup is always explicit and side-effect
//! free until the caller invokes a mutating method.

pub mod model;
pub mod proxy;

use std::collections::{BTreeMap, HashMap};

use kani_shell::services::{NetworkAction, NetworkEvent, NetworkManagerModel};
use zbus::message::Message;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use crate::bus::{
    BusConnection, call_method, connect_address as bus_connect_address,
    connect_session as bus_connect_session, get_all_properties, set_property,
};
use crate::error::{DbusExtraError, Result};
use crate::network::model::{
    ActiveConnectionInfo, NMSettings, NetworkConnectivity, NetworkDevice, NetworkManagerRoot,
    NetworkSignal, SettingsDict, build_wifi_settings, build_wifi_settings_with_key_mgmt,
    decode_signal, generate_uuid, parse_ip4_address, settings_to_dbus,
};
use crate::network::proxy::{
    NM_ACCESS_POINT_INTERFACE, NM_ACTIVE_CONNECTION_INTERFACE, NM_DEVICE_INTERFACE,
    NM_INTERFACE, NM_IP4_CONFIG_INTERFACE, NM_PATH, NM_PROPERTIES_INTERFACE, NM_SERVICE,
    NM_SETTINGS_CONNECTION_INTERFACE, NM_SETTINGS_INTERFACE, NM_SETTINGS_PATH,
    NM_WIRELESS_INTERFACE, NM_WIRED_INTERFACE, NetworkManagerProxyBlocking, SettingsProxyBlocking,
};
use crate::pump::{EventPump, run_signal_pump};
use crate::value::{PropMap, PropValue, get_map, prop_map_from_hash_map};

pub use model::{
    DeviceType, WifiDevice, WifiNetwork, WifiSecurityType, WiredDevice,
};

/// Events surfaced by [`NetworkService::tick`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkServiceEvent {
    Model(NetworkEvent),
    RootChanged,
    DeviceAdded(String),
    DeviceUpdated(String),
    DeviceRemoved(String),
    AccessPointAdded { device: String, access_point: String },
    AccessPointUpdated { device: String, access_point: String },
    AccessPointRemoved { device: String, access_point: String },
    ConnectivityChanged(NetworkConnectivity),
    SettingsUpdated(String),
    SettingsRemoved(String),
}

#[derive(Debug, Clone, PartialEq)]
enum NetworkRawEvent {
    Signal(NetworkSignal),
    PropertiesChanged {
        path: String,
        interface: String,
        changed: PropMap,
        invalidated: Vec<String>,
    },
    SettingsConnectionUpdated(String),
    SettingsConnectionRemoved(String),
}

fn decode_network_message(message: &Message) -> Option<NetworkRawEvent> {
    let interface = message.header().interface()?.to_string();
    let member = message.header().member()?.to_string();
    let path = message.header().path()?.to_string();
    if interface == NM_PROPERTIES_INTERFACE {
        if member != "PropertiesChanged" {
            return None;
        }
        if !path.starts_with("/org/freedesktop/NetworkManager") {
            return None;
        }
        let (changed_interface, changed, invalidated): (
            String,
            HashMap<String, OwnedValue>,
            Vec<String>,
        ) = message.body().deserialize().ok()?;
        return Some(NetworkRawEvent::PropertiesChanged {
            path,
            interface: changed_interface,
            changed: prop_map_from_hash_map(changed),
            invalidated,
        });
    }
    if interface == NM_SETTINGS_CONNECTION_INTERFACE {
        return match member.as_str() {
            "Updated" => Some(NetworkRawEvent::SettingsConnectionUpdated(path)),
            "Removed" => Some(NetworkRawEvent::SettingsConnectionRemoved(path)),
            _ => None,
        };
    }
    let args: Vec<PropValue> = match member.as_str() {
        "StateChanged" => vec![PropValue::UInt(u64::from(
            message.body().deserialize::<u32>().ok()?,
        ))],
        "DeviceAdded" | "DeviceRemoved" | "AccessPointAdded" | "AccessPointRemoved"
        | "NewConnection" | "ConnectionRemoved" => {
            let path: OwnedObjectPath = message.body().deserialize().ok()?;
            vec![PropValue::String(path.to_string())]
        }
        _ => return None,
    };
    decode_signal(&interface, &member, &path, &args).map(NetworkRawEvent::Signal)
}

/// Session-bus NetworkManager service bound to kani-shell models.
pub struct NetworkService {
    conn: BusConnection,
    model: NetworkManagerModel,
    root: NetworkManagerRoot,
    devices: BTreeMap<String, NetworkDevice>,
    active: BTreeMap<String, ActiveConnectionInfo>,
    active_to_settings: BTreeMap<String, String>,
    settings: BTreeMap<String, NMSettings>,
    pump: Option<EventPump<NetworkRawEvent>>,
    last_error: Option<String>,
}

impl NetworkService {
    /// Creates a service over an existing connection (no synchronous bus
    /// calls; the pump subscribes in the background). Call
    /// [`NetworkService::refresh`] to load the current state.
    pub fn new(conn: BusConnection) -> Self {
        let async_conn = conn.inner().clone();
        let pump = EventPump::spawn(
            "kani-network-pump",
            async_conn,
            move |conn, tx, stop| async move {
                run_signal_pump(
                    &conn,
                    &[
                        NM_INTERFACE,
                        NM_WIRELESS_INTERFACE,
                        NM_SETTINGS_INTERFACE,
                        NM_SETTINGS_CONNECTION_INTERFACE,
                        NM_PROPERTIES_INTERFACE,
                    ],
                    stop,
                    tx,
                    |message: &Message| decode_network_message(message),
                )
                .await
            },
        );
        Self {
            conn,
            model: NetworkManagerModel::new(),
            root: NetworkManagerRoot::default(),
            devices: BTreeMap::new(),
            active: BTreeMap::new(),
            active_to_settings: BTreeMap::new(),
            settings: BTreeMap::new(),
            pump: Some(pump),
            last_error: None,
        }
    }

    pub fn connect_session() -> Result<Self> {
        Ok(Self::new(bus_connect_session()?))
    }

    pub fn connect_address(address: &str) -> Result<Self> {
        Ok(Self::new(bus_connect_address(address)?))
    }

    fn nm_proxy(&self) -> Result<NetworkManagerProxyBlocking<'static>> {
        Ok(NetworkManagerProxyBlocking::builder(&self.conn)
            .destination(NM_SERVICE)?
            .path(NM_PATH)?
            .build()?)
    }

    fn settings_proxy(&self) -> Result<SettingsProxyBlocking<'static>> {
        Ok(SettingsProxyBlocking::builder(&self.conn)
            .destination(NM_SERVICE)?
            .path(NM_SETTINGS_PATH)?
            .build()?)
    }

    /// Loads root state, devices, access points, active connections and
    /// settings from NetworkManager.
    pub fn refresh(&mut self) -> Result<()> {
        let root_props = get_all_properties(&self.conn, NM_SERVICE, NM_PATH, NM_INTERFACE)?;
        self.root = NetworkManagerRoot::parse(&root_props);
        let device_paths = self.root.devices.clone();
        for path in device_paths {
            if let Err(err) = self.load_device(&path) {
                self.last_error = Some(err.to_string());
            }
        }
        let active_paths = self.root.active_connections.clone();
        for path in active_paths {
            if let Err(err) = self.load_active_connection(&path) {
                self.last_error = Some(err.to_string());
            }
        }
        if let Ok(settings) = self.settings_proxy() {
            if let Ok(paths) = settings.list_connections() {
                for path in paths {
                    let path = path.to_string();
                    if let Err(err) = self.load_settings_connection(&path) {
                        self.last_error = Some(err.to_string());
                    }
                }
            }
        }
        Ok(())
    }

    fn load_device(&mut self, path: &str) -> Result<()> {
        let props = get_all_properties(&self.conn, NM_SERVICE, path, NM_DEVICE_INTERFACE)?;
        let mut device = NetworkDevice::parse(path, &props);
        if device.is_wifi() {
            if let Ok(wifi_props) =
                get_all_properties(&self.conn, NM_SERVICE, path, NM_WIRELESS_INTERFACE)
            {
                let mut wifi = WifiDevice::parse(path, &wifi_props);
                let aps = {
                    let proxy = zbus::blocking::Proxy::new(
                        &self.conn,
                        NM_SERVICE,
                        path,
                        NM_WIRELESS_INTERFACE,
                    )?;
                    match proxy.call::<_, _, Vec<OwnedObjectPath>>("GetAccessPoints", &()) {
                        Ok(paths) => paths,
                        Err(_) => proxy.call("GetAllAccessPoints", &()).unwrap_or_default(),
                    }
                };
                for ap_path in aps {
                    let ap_path = ap_path.to_string();
                    if let Ok(ap_props) = get_all_properties(
                        &self.conn,
                        NM_SERVICE,
                        &ap_path,
                        NM_ACCESS_POINT_INTERFACE,
                    ) {
                        let mut ap = WifiNetwork::parse(&ap_path, &ap_props);
                        ap.active = wifi.active_access_point.as_deref() == Some(ap_path.as_str());
                        wifi.networks.insert(ap_path, ap);
                    }
                }
                wifi.sync_active_access_point();
                device.wifi = Some(wifi);
            }
        } else if device.is_wired() {
            if let Ok(wired_props) =
                get_all_properties(&self.conn, NM_SERVICE, path, NM_WIRED_INTERFACE)
            {
                device.wired = Some(WiredDevice::parse(&wired_props));
            }
        }
        if let Some(ip4_path) = device.ip4_config.clone() {
            if let Ok(ip4_props) =
                get_all_properties(&self.conn, NM_SERVICE, &ip4_path, NM_IP4_CONFIG_INTERFACE)
            {
                device.ip4_address = parse_ip4_address(&ip4_props);
            }
        }
        if let Some(active_path) = device.active_connection.clone()
            && !self.active.contains_key(&active_path)
        {
            let _ = self.load_active_connection(&active_path);
        }
        self.devices.insert(path.to_string(), device);
        Ok(())
    }

    fn load_access_point(&mut self, device_path: &str, ap_path: &str) -> Result<()> {
        let ap_props =
            get_all_properties(&self.conn, NM_SERVICE, ap_path, NM_ACCESS_POINT_INTERFACE)?;
        let mut ap = WifiNetwork::parse(ap_path, &ap_props);
        if !self.devices.contains_key(device_path) {
            self.load_device(device_path)?;
        }
        if let Some(device) = self.devices.get_mut(device_path) {
            let wifi = device.wifi.get_or_insert_with(|| WifiDevice {
                path: device_path.to_string(),
                ..WifiDevice::default()
            });
            ap.active = wifi.active_access_point.as_deref() == Some(ap_path);
            wifi.networks.insert(ap_path.to_string(), ap);
            wifi.sync_active_access_point();
        }
        Ok(())
    }

    fn load_active_connection(&mut self, path: &str) -> Result<()> {
        let props = get_all_properties(
            &self.conn,
            NM_SERVICE,
            path,
            NM_ACTIVE_CONNECTION_INTERFACE,
        )?;
        let info = ActiveConnectionInfo::parse(path, &props);
        if let Some(settings_path) = info.settings_path.clone() {
            self.active_to_settings.insert(path.to_string(), settings_path);
        }
        self.model.update_connection(info.connection.clone());
        self.active.insert(path.to_string(), info);
        Ok(())
    }

    fn load_settings_connection(&mut self, path: &str) -> Result<()> {
        let proxy = zbus::blocking::Proxy::new(
            &self.conn,
            NM_SERVICE,
            path,
            NM_SETTINGS_CONNECTION_INTERFACE,
        )?;
        let raw: HashMap<String, HashMap<String, OwnedValue>> = proxy.call("GetSettings", &())?;
        let props: PropMap = raw
            .into_iter()
            .map(|(section, values)| (section, PropValue::Map(prop_map_from_hash_map(values))))
            .collect();
        let settings = NMSettings::parse(path, &props);
        self.settings.insert(path.to_string(), settings);
        Ok(())
    }

    fn remove_active_connection(&mut self, path: &str) {
        self.active.remove(path);
        self.active_to_settings.remove(path);
        self.model.remove_connection(path);
    }

    /// Drains pump events and updates all local models.
    pub fn tick(&mut self) -> Vec<NetworkServiceEvent> {
        let mut out = Vec::new();
        let raw_events: Vec<_> = self
            .pump
            .as_ref()
            .map(|pump| pump.drain())
            .unwrap_or_default();
        for item in raw_events {
            match item {
                Ok(raw) => self.handle_raw(raw, &mut out),
                Err(err) => self.last_error = Some(err),
            }
        }
        for event in self.model.drain_events() {
            out.push(NetworkServiceEvent::Model(event));
        }
        out
    }

    fn handle_raw(&mut self, raw: NetworkRawEvent, out: &mut Vec<NetworkServiceEvent>) {
        match raw {
            NetworkRawEvent::Signal(signal) => self.handle_signal(signal, out),
            NetworkRawEvent::SettingsConnectionUpdated(path) => {
                match self.load_settings_connection(&path) {
                    Ok(()) => out.push(NetworkServiceEvent::SettingsUpdated(path)),
                    Err(err) => self.last_error = Some(err.to_string()),
                }
            }
            NetworkRawEvent::SettingsConnectionRemoved(path) => {
                self.settings.remove(&path);
                out.push(NetworkServiceEvent::SettingsRemoved(path));
            }
            NetworkRawEvent::PropertiesChanged { path, interface, changed, invalidated: _ } => {
                self.handle_properties_changed(path, interface, changed, out);
            }
        }
    }

    fn handle_signal(&mut self, signal: NetworkSignal, out: &mut Vec<NetworkServiceEvent>) {
        match signal {
            NetworkSignal::StateChanged(state) => {
                self.root.state = state;
                out.push(NetworkServiceEvent::RootChanged);
            }
            NetworkSignal::DeviceAdded(path) => match self.load_device(&path) {
                Ok(()) => out.push(NetworkServiceEvent::DeviceAdded(path)),
                Err(err) => self.last_error = Some(err.to_string()),
            },
            NetworkSignal::DeviceRemoved(path) => {
                self.devices.remove(&path);
                out.push(NetworkServiceEvent::DeviceRemoved(path));
            }
            NetworkSignal::AccessPointAdded { device, access_point } => {
                match self.load_access_point(&device, &access_point) {
                    Ok(()) => out.push(NetworkServiceEvent::AccessPointAdded {
                        device,
                        access_point,
                    }),
                    Err(err) => self.last_error = Some(err.to_string()),
                }
            }
            NetworkSignal::AccessPointRemoved { device, access_point } => {
                if let Some(dev) = self.devices.get_mut(&device)
                    && let Some(wifi) = dev.wifi.as_mut()
                {
                    wifi.networks.remove(&access_point);
                    wifi.sync_active_access_point();
                }
                out.push(NetworkServiceEvent::AccessPointRemoved { device, access_point });
            }
            NetworkSignal::SettingsConnectionAdded(path) => {
                match self.load_settings_connection(&path) {
                    Ok(()) => out.push(NetworkServiceEvent::SettingsUpdated(path)),
                    Err(err) => self.last_error = Some(err.to_string()),
                }
            }
            NetworkSignal::SettingsConnectionRemoved(path) => {
                self.settings.remove(&path);
                out.push(NetworkServiceEvent::SettingsRemoved(path));
            }
        }
    }

    fn handle_properties_changed(
        &mut self,
        path: String,
        interface: String,
        changed: PropMap,
        out: &mut Vec<NetworkServiceEvent>,
    ) {
        match interface.as_str() {
            NM_INTERFACE if path == NM_PATH => {
                let previous_connectivity = self.root.connectivity;
                self.root.apply_properties(&changed);
                let listed: Vec<String> = self.root.active_connections.clone();
                let current: Vec<String> = self.active.keys().cloned().collect();
                for active_path in current {
                    if !listed.contains(&active_path) {
                        self.remove_active_connection(&active_path);
                    }
                }
                for active_path in listed {
                    if !self.active.contains_key(&active_path) {
                        if let Err(err) = self.load_active_connection(&active_path) {
                            self.last_error = Some(err.to_string());
                        }
                    }
                }
                out.push(NetworkServiceEvent::RootChanged);
                if self.root.connectivity != previous_connectivity {
                    out.push(NetworkServiceEvent::ConnectivityChanged(self.root.connectivity));
                }
            }
            NM_ACCESS_POINT_INTERFACE => {
                if let Some(device_path) = self.find_device_for_access_point(&path) {
                    let mut updated = false;
                    if let Some(device) = self.devices.get_mut(&device_path)
                        && let Some(wifi) = device.wifi.as_mut()
                        && let Some(ap) = wifi.networks.get_mut(&path)
                    {
                        updated = ap.apply_properties(&changed);
                    }
                    if updated {
                        out.push(NetworkServiceEvent::AccessPointUpdated {
                            device: device_path,
                            access_point: path,
                        });
                    }
                } else if let Err(err) = self.load_access_point_from_path(&path) {
                    self.last_error = Some(err.to_string());
                }
            }
            NM_DEVICE_INTERFACE => {
                let mut updated = false;
                let mut active_changed = None;
                let mut ip4_changed = false;
                if let Some(device) = self.devices.get_mut(&path) {
                    let old_active = device.active_connection.clone();
                    let old_ip4 = device.ip4_config.clone();
                    updated = device.apply_properties(&changed);
                    if device.active_connection != old_active {
                        active_changed = device.active_connection.clone();
                    }
                    ip4_changed = device.ip4_config != old_ip4;
                    if let Some(ip4_path) = device.ip4_config.clone() {
                        if let Ok(ip4_props) = get_all_properties(
                            &self.conn,
                            NM_SERVICE,
                            &ip4_path,
                            NM_IP4_CONFIG_INTERFACE,
                        ) {
                            device.ip4_address = parse_ip4_address(&ip4_props);
                        }
                    }
                }
                if let Some(active_path) = active_changed {
                    let _ = self.load_active_connection(&active_path);
                }
                let _ = ip4_changed;
                if updated {
                    out.push(NetworkServiceEvent::DeviceUpdated(path));
                }
            }
            NM_WIRELESS_INTERFACE => {
                let mut updated = false;
                if let Some(device) = self.devices.get_mut(&path) {
                    let wifi = device.wifi.get_or_insert_with(|| WifiDevice {
                        path: path.clone(),
                        ..WifiDevice::default()
                    });
                    updated = wifi.apply_properties(&changed);
                    wifi.sync_active_access_point();
                }
                if updated {
                    out.push(NetworkServiceEvent::DeviceUpdated(path));
                }
            }
            NM_WIRED_INTERFACE => {
                let mut updated = false;
                if let Some(device) = self.devices.get_mut(&path) {
                    let wired = device.wired.get_or_insert_with(WiredDevice::default);
                    updated = wired.apply_properties(&changed);
                }
                if updated {
                    out.push(NetworkServiceEvent::DeviceUpdated(path));
                }
            }
            NM_ACTIVE_CONNECTION_INTERFACE => {
                if let Some(info) = self.active.get_mut(&path) {
                    let old_settings = info.settings_path.clone();
                    if info.apply_properties(&changed) {
                        if info.settings_path != old_settings {
                            if let Some(settings_path) = info.settings_path.clone() {
                                self.active_to_settings.insert(path.clone(), settings_path);
                            } else {
                                self.active_to_settings.remove(&path);
                            }
                        }
                        self.model.update_connection(info.connection.clone());
                    }
                } else if let Err(err) = self.load_active_connection(&path) {
                    self.last_error = Some(err.to_string());
                }
            }
            NM_SETTINGS_CONNECTION_INTERFACE => {
                match self.load_settings_connection(&path) {
                    Ok(()) => out.push(NetworkServiceEvent::SettingsUpdated(path)),
                    Err(err) => self.last_error = Some(err.to_string()),
                }
            }
            _ => {}
        }
    }

    fn load_access_point_from_path(&mut self, ap_path: &str) -> Result<()> {
        for (device_path, device) in &self.devices {
            if let Some(wifi) = &device.wifi
                && wifi.networks.contains_key(ap_path)
            {
                let device_path = device_path.clone();
                return self.load_access_point(&device_path, ap_path);
            }
        }
        Ok(())
    }

    fn find_device_for_access_point(&self, ap_path: &str) -> Option<String> {
        self.devices
            .iter()
            .find(|(_, device)| {
                device
                    .wifi
                    .as_ref()
                    .is_some_and(|wifi| wifi.networks.contains_key(ap_path))
            })
            .map(|(path, _)| path.clone())
    }

    pub fn model(&self) -> &NetworkManagerModel {
        &self.model
    }

    pub fn model_mut(&mut self) -> &mut NetworkManagerModel {
        &mut self.model
    }

    pub fn root(&self) -> &NetworkManagerRoot {
        &self.root
    }

    pub fn connectivity(&self) -> NetworkConnectivity {
        self.root.connectivity
    }

    pub fn wifi_enabled(&self) -> bool {
        self.root.wifi_enabled
    }

    pub fn wifi_hardware_enabled(&self) -> bool {
        self.root.wifi_hardware_enabled
    }

    pub fn devices(&self) -> impl Iterator<Item = &NetworkDevice> {
        self.devices.values()
    }

    pub fn device(&self, path: &str) -> Option<&NetworkDevice> {
        self.devices.get(path)
    }

    pub fn active_connections(&self) -> impl Iterator<Item = &ActiveConnectionInfo> {
        self.active.values()
    }

    pub fn active_connection(&self, path: &str) -> Option<&ActiveConnectionInfo> {
        self.active.get(path)
    }

    pub fn settings(&self) -> impl Iterator<Item = &NMSettings> {
        self.settings.values()
    }

    pub fn setting(&self, path: &str) -> Option<&NMSettings> {
        self.settings.get(path)
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn take_last_error(&mut self) -> Option<String> {
        self.last_error.take()
    }

    pub fn pump_running(&self) -> bool {
        self.pump.as_ref().is_some_and(EventPump::is_running)
    }

    /// Enables or disables Wi-Fi (`WirelessEnabled`). No other network
    /// operation is performed.
    pub fn enable_wifi(&mut self, enabled: bool) -> Result<()> {
        self.set_wireless_enabled(enabled)
    }

    pub fn set_wireless_enabled(&mut self, enabled: bool) -> Result<()> {
        set_property(&self.conn, NM_SERVICE, NM_PATH, NM_INTERFACE, "WirelessEnabled", enabled)?;
        self.root.wifi_enabled = enabled;
        Ok(())
    }

    pub fn set_networking_enabled(&mut self, enabled: bool) -> Result<()> {
        set_property(&self.conn, NM_SERVICE, NM_PATH, NM_INTERFACE, "NetworkingEnabled", enabled)?;
        self.root.networking_enabled = enabled;
        Ok(())
    }

    /// Calls `CheckConnectivity` and returns the updated connectivity state.
    pub fn check_connectivity(&mut self) -> Result<NetworkConnectivity> {
        let value = self.nm_proxy()?.check_connectivity()?;
        let connectivity = NetworkConnectivity::from_u32(value);
        self.root.connectivity = connectivity;
        Ok(connectivity)
    }

    /// Activates an existing settings connection on a device.
    pub fn connect(
        &mut self,
        connection_path: &str,
        device_path: &str,
        specific_object: &str,
    ) -> Result<String> {
        let active = self.nm_proxy()?.activate_connection(
            OwnedObjectPath::try_from(connection_path)?,
            OwnedObjectPath::try_from(device_path)?,
            OwnedObjectPath::try_from(specific_object)?,
        )?;
        Ok(active.to_string())
    }

    /// Creates explicit Wi-Fi connection settings and calls
    /// `AddAndActivateConnection` for the given access point.
    pub fn connect_with_psk(
        &mut self,
        device_path: &str,
        access_point_path: &str,
        ssid: &str,
        psk: Option<&str>,
    ) -> Result<String> {
        let key_mgmt = self
            .devices
            .get(device_path)
            .and_then(|device| device.wifi.as_ref())
            .and_then(|wifi| wifi.networks.get(access_point_path))
            .map(|ap| {
                if ap.security == WifiSecurityType::Wpa3Sae {
                    "sae"
                } else {
                    "wpa-psk"
                }
            })
            .unwrap_or("wpa-psk");
        let uuid = generate_uuid();
        let settings = build_wifi_settings_with_key_mgmt(ssid, psk, &uuid, None, key_mgmt);
        let dbus = settings_to_dbus(&settings)?;
        let mut connection: HashMap<String, HashMap<String, OwnedValue>> = HashMap::new();
        for (section, values) in dbus {
            let mut inner = HashMap::new();
            for (key, value) in values {
                inner.insert(key, OwnedValue::try_from(value)?);
            }
            connection.insert(section, inner);
        }
        let (_, active) = self.nm_proxy()?.add_and_activate_connection(
            connection,
            OwnedObjectPath::try_from(device_path)?,
            OwnedObjectPath::try_from(access_point_path)?,
        )?;
        Ok(active.to_string())
    }

    /// Deactivates an active connection path.
    pub fn disconnect(&mut self, active_path: &str) -> Result<()> {
        self.nm_proxy()?
            .deactivate_connection(OwnedObjectPath::try_from(active_path)?)?;
        Ok(())
    }

    /// Requests a Wi-Fi scan on a wireless device.
    pub fn request_scan(&self, device_path: &str) -> Result<()> {
        let options: HashMap<String, OwnedValue> = HashMap::new();
        call_method::<()>(
            &self.conn,
            NM_SERVICE,
            device_path,
            NM_WIRELESS_INTERFACE,
            "RequestScan",
            &options,
        )
    }

    /// Deletes a settings connection object.
    pub fn delete_connection(&self, settings_path: &str) -> Result<()> {
        let proxy = zbus::blocking::Proxy::new(
            &self.conn,
            NM_SERVICE,
            settings_path,
            NM_SETTINGS_CONNECTION_INTERFACE,
        )?;
        proxy.call::<_, _, ()>("Delete", &())?;
        Ok(())
    }

    /// Adds a Wi-Fi connection profile without activating it. Returns the new
    /// settings object path.
    pub fn add_wifi_connection(
        &mut self,
        ssid: &str,
        psk: Option<&str>,
        interface_name: Option<&str>,
    ) -> Result<String> {
        let uuid = generate_uuid();
        let settings = build_wifi_settings(ssid, psk, &uuid, interface_name);
        let dbus = settings_to_dbus(&settings)?;
        let path: OwnedObjectPath = call_method(
            &self.conn,
            NM_SERVICE,
            NM_SETTINGS_PATH,
            NM_SETTINGS_INTERFACE,
            "AddConnection",
            &dbus,
        )?;
        let path = path.to_string();
        if let Err(err) = self.load_settings_connection(&path) {
            self.last_error = Some(err.to_string());
        }
        Ok(path)
    }

    /// Executes a queued kani-shell [`NetworkAction`] against NetworkManager.
    pub fn apply_action(&mut self, action: &NetworkAction) -> Result<()> {
        match action {
            NetworkAction::Activate { connection_path, connection_uuid } => {
                let settings_path = self
                    .settings
                    .values()
                    .find(|settings| {
                        !connection_uuid.is_empty() && settings.uuid == *connection_uuid
                    })
                    .or_else(|| {
                        self.settings
                            .values()
                            .find(|settings| settings.path == *connection_path)
                    })
                    .map(|settings| settings.path.clone())
                    .or_else(|| self.active_to_settings.get(connection_path).cloned())
                    .unwrap_or_else(|| connection_path.clone());
                let wanted_type = self
                    .settings
                    .get(&settings_path)
                    .map(|settings| settings.connection_type.as_str());
                let device_path = self
                    .devices
                    .values()
                    .find(|device| match wanted_type {
                        Some("802-11-wireless") => device.is_wifi(),
                        Some("802-3-ethernet") => device.is_wired(),
                        _ => true,
                    })
                    .map(|device| device.path.clone())
                    .unwrap_or_else(|| "/".to_string());
                self.connect(&settings_path, &device_path, "/").map(|_| ())
            }
            NetworkAction::Deactivate { active_path } => self.disconnect(active_path),
            NetworkAction::AddWifi { ssid, psk } => {
                self.add_wifi_connection(ssid, psk.as_deref(), None).map(|_| ())
            }
            NetworkAction::Remove { connection_path } => {
                let settings_path = self
                    .settings
                    .contains_key(connection_path)
                    .then(|| connection_path.clone())
                    .or_else(|| self.active_to_settings.get(connection_path).cloned())
                    .unwrap_or_else(|| connection_path.clone());
                self.delete_connection(&settings_path)
            }
        }
    }

    /// Helper used by callers constructing a settings dict directly.
    pub fn wifi_settings(
        ssid: &str,
        psk: Option<&str>,
        uuid: &str,
        interface_name: Option<&str>,
    ) -> SettingsDict {
        build_wifi_settings(ssid, psk, uuid, interface_name)
    }

    /// Reloads one settings connection (convenience for tests/callers).
    pub fn reload_settings_connection(&mut self, path: &str) -> Result<()> {
        self.load_settings_connection(path)
    }

    /// Helper that reads settings properties from a [`PropMap`] (pure path).
    pub fn parse_settings(path: &str, props: &PropMap) -> Result<NMSettings> {
        if get_map(props, "connection").is_none() {
            return Err(DbusExtraError::InvalidProperty(format!(
                "settings {path} has no connection section"
            )));
        }
        Ok(NMSettings::parse(path, props))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::model::WifiNetwork;

    #[test]
    fn helper_functions_are_pure() {
        let settings = NetworkService::wifi_settings("Cafe", Some("pw"), "u", Some("wlan0"));
        assert_eq!(settings["802-11-wireless"]["ssid"], PropValue::Bytes(b"Cafe".to_vec()));
        let mut props = PropMap::new();
        props.insert(
            "connection".into(),
            PropValue::Map(BTreeMap::from([
                ("id".into(), PropValue::String("cafe".into())),
                ("type".into(), PropValue::String("802-11-wireless".into())),
            ])),
        );
        let parsed = NetworkService::parse_settings("/Settings/9", &props).unwrap();
        assert_eq!(parsed.id, "cafe");
        assert!(NetworkService::parse_settings("/Settings/9", &PropMap::new()).is_err());
    }

    #[test]
    fn ap_flags_and_connect_psk_builder_agree() {
        let mut ap = WifiNetwork::parse(
            "/AP/1",
            &PropMap::from([
                ("Ssid".into(), PropValue::Bytes(b"Wpa3".to_vec())),
                ("Flags".into(), PropValue::UInt(1)),
                ("RsnFlags".into(), PropValue::UInt(0x400)),
                ("Strength".into(), PropValue::UInt(90)),
            ]),
        );
        assert_eq!(ap.security, WifiSecurityType::Wpa3Sae);
        ap.apply_properties(&PropMap::from([("Strength".into(), PropValue::UInt(50))]));
        assert_eq!(ap.strength, 50);
    }
}
