// SPDX-License-Identifier: AGPL-3.0-only
//! BlueZ (`org.bluez`) adapter over kani-shell's [`BluetoothModel`].
//!
//! Uses `org.freedesktop.DBus.ObjectManager` on `/` plus
//! `PropertiesChanged` to track `Adapter1`, `Device1` and `Battery1`.
//! Commands go through a [`BlueZBackend`] implementing the kani-shell
//! `BluetoothBackend` trait, while pairing, cancel, trust, forget and the
//! `AgentManager1` agent are handled directly by this service.

pub mod model;
pub mod proxy;

use std::collections::{BTreeMap, HashMap};

use kani_shell::services::{
    BluetoothAdapter, BluetoothBackend, BluetoothCommand, BluetoothDevice, BluetoothEvent,
    BluetoothModel,
};
use zbus::message::Message;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use crate::bluetooth::model::{
    BlueZSignal, BluetoothDeviceState, DeviceMeta, ManagedObjects, adapter_path_for_device,
    apply_adapter_properties, apply_device_properties, decode_signal, device_state,
    managed_objects_to_props, parse_adapter, parse_battery_percentage, parse_device,
    parse_interfaces, parse_managed_objects,
};
use crate::bluetooth::proxy::{
    ADAPTER_INTERFACE, AGENT_MANAGER_INTERFACE, AGENT_MANAGER_PATH, AGENT_PATH, BATTERY_INTERFACE,
    BLUEZ_SERVICE, DEVICE_INTERFACE, Device1ProxyBlocking, OBJECT_MANAGER_INTERFACE,
    OBJECT_MANAGER_PATH, ObjectManagerProxyBlocking, PROPERTIES_INTERFACE, PairingAgent,
    Adapter1ProxyBlocking, AgentManager1ProxyBlocking,
};
use crate::bus::{
    BusConnection, call_method, connect_address as bus_connect_address,
    connect_session as bus_connect_session, connect_system as bus_connect_system,
    get_all_properties, set_property,
};
use crate::error::{DbusExtraError, Result};
use crate::pump::{EventPump, run_signal_pump};
use crate::value::{PropMap, PropValue, prop_map_from_hash_map};

/// Events surfaced by [`BluetoothService::tick`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BluetoothServiceEvent {
    Model(BluetoothEvent),
    AdapterChanged(String),
    DeviceChanged(String),
    PairingChanged { device: String, pairing: bool, failed: bool },
    AgentChanged(bool),
}

/// Synchronous D-Bus backend implementing kani-shell's `BluetoothBackend`.
pub struct BlueZBackend {
    conn: BusConnection,
}

impl BlueZBackend {
    pub fn new(conn: &BusConnection) -> Self {
        Self { conn: conn.clone() }
    }
}

impl BluetoothBackend for BlueZBackend {
    fn apply(&mut self, command: &BluetoothCommand) -> std::result::Result<(), String> {
        self.dispatch(command).map_err(|err| err.to_string())
    }
}

impl BlueZBackend {
    fn dispatch(&self, command: &BluetoothCommand) -> Result<()> {
        match command {
            BluetoothCommand::SetPowered { adapter, powered } => set_property(
                &self.conn,
                BLUEZ_SERVICE,
                adapter,
                ADAPTER_INTERFACE,
                "Powered",
                *powered,
            ),
            BluetoothCommand::StartDiscovery { adapter } => call_method::<()>(
                &self.conn,
                BLUEZ_SERVICE,
                adapter,
                ADAPTER_INTERFACE,
                "StartDiscovery",
                &(),
            ),
            BluetoothCommand::StopDiscovery { adapter } => call_method::<()>(
                &self.conn,
                BLUEZ_SERVICE,
                adapter,
                ADAPTER_INTERFACE,
                "StopDiscovery",
                &(),
            ),
            BluetoothCommand::Connect { device } => call_method::<()>(
                &self.conn,
                BLUEZ_SERVICE,
                device,
                DEVICE_INTERFACE,
                "Connect",
                &(),
            ),
            BluetoothCommand::Disconnect { device } => call_method::<()>(
                &self.conn,
                BLUEZ_SERVICE,
                device,
                DEVICE_INTERFACE,
                "Disconnect",
                &(),
            ),
            BluetoothCommand::Pair { device } => call_method::<()>(
                &self.conn,
                BLUEZ_SERVICE,
                device,
                DEVICE_INTERFACE,
                "Pair",
                &(),
            ),
            BluetoothCommand::RemoveDevice { device } => {
                let adapter = adapter_path_for_device(device).ok_or_else(|| {
                    DbusExtraError::InvalidState(format!(
                        "cannot derive BlueZ adapter path from {device}"
                    ))
                })?;
                let device_path = OwnedObjectPath::try_from(device.as_str())?;
                call_method::<()>(
                    &self.conn,
                    BLUEZ_SERVICE,
                    &adapter,
                    ADAPTER_INTERFACE,
                    "RemoveDevice",
                    &device_path,
                )
            }
        }
    }
}

fn decode_bluetooth_message(message: &Message) -> Option<BlueZSignal> {
    let interface = message.header().interface()?.to_string();
    let member = message.header().member()?.to_string();
    let path = message.header().path()?.to_string();
    let body = message.body();
    match (interface.as_str(), member.as_str()) {
        (OBJECT_MANAGER_INTERFACE, "InterfacesAdded") => {
            let (path, interfaces): (OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>) =
                body.deserialize().ok()?;
            let interfaces: PropMap = interfaces
                .into_iter()
                .map(|(iface, props)| (iface, PropValue::Map(prop_map_from_hash_map(props))))
                .collect();
            let args = vec![PropValue::String(path.to_string()), PropValue::Map(interfaces)];
            decode_signal(&interface, &member, &path.to_string(), &args)
        }
        (OBJECT_MANAGER_INTERFACE, "InterfacesRemoved") => {
            let (path, interfaces): (OwnedObjectPath, Vec<String>) = body.deserialize().ok()?;
            let args = vec![
                PropValue::String(path.to_string()),
                PropValue::StrList(interfaces),
            ];
            decode_signal(&interface, &member, &path.to_string(), &args)
        }
        (PROPERTIES_INTERFACE, "PropertiesChanged") => {
            if !path.starts_with("/org/bluez") {
                return None;
            }
            let (changed_interface, changed, invalidated): (
                String,
                HashMap<String, OwnedValue>,
                Vec<String>,
            ) = body.deserialize().ok()?;
            let args = vec![
                PropValue::String(changed_interface),
                PropValue::Map(prop_map_from_hash_map(changed)),
                PropValue::StrList(invalidated),
            ];
            decode_signal(&interface, &member, &path, &args)
        }
        _ => None,
    }
}

/// System-bus BlueZ service bound to kani-shell models.
pub struct BluetoothService {
    conn: BusConnection,
    model: BluetoothModel<BlueZBackend>,
    meta: BTreeMap<String, DeviceMeta>,
    pending_events: Vec<BluetoothServiceEvent>,
    agent_registered: bool,
    pump: Option<EventPump<BlueZSignal>>,
    last_error: Option<String>,
}

impl BluetoothService {
    /// Creates a BlueZ service over an existing system-bus connection. No D-Bus
    /// method call happens at construction; call [`BluetoothService::refresh`]
    /// to load adapters and devices.
    pub fn new(conn: BusConnection) -> Self {
        let backend = BlueZBackend::new(&conn);
        let async_conn = conn.inner().clone();
        let pump = EventPump::spawn(
            "kani-bluetooth-pump",
            async_conn,
            move |conn, tx, stop| async move {
                run_signal_pump(
                    &conn,
                    &[OBJECT_MANAGER_INTERFACE, PROPERTIES_INTERFACE],
                    stop,
                    tx,
                    |message: &Message| decode_bluetooth_message(message),
                )
                .await
            },
        );
        Self {
            conn,
            model: BluetoothModel::new(backend),
            meta: BTreeMap::new(),
            pending_events: Vec::new(),
            agent_registered: false,
            pump: Some(pump),
            last_error: None,
        }
    }

    pub fn connect_system() -> Result<Self> {
        Ok(Self::new(bus_connect_system()?))
    }

    pub fn connect_session() -> Result<Self> {
        Ok(Self::new(bus_connect_session()?))
    }

    pub fn connect_address(address: &str) -> Result<Self> {
        Ok(Self::new(bus_connect_address(address)?))
    }

    fn object_manager_proxy(&self) -> Result<ObjectManagerProxyBlocking<'static>> {
        Ok(ObjectManagerProxyBlocking::builder(&self.conn)
            .destination(BLUEZ_SERVICE)?
            .path(OBJECT_MANAGER_PATH)?
            .build()?)
    }

    fn adapter_proxy(&self, path: &str) -> Result<Adapter1ProxyBlocking<'static>> {
        Ok(Adapter1ProxyBlocking::builder(&self.conn)
            .destination(BLUEZ_SERVICE)?
            .path(path.to_string())?
            .build()?)
    }

    fn device_proxy(&self, path: &str) -> Result<Device1ProxyBlocking<'static>> {
        Ok(Device1ProxyBlocking::builder(&self.conn)
            .destination(BLUEZ_SERVICE)?
            .path(path.to_string())?
            .build()?)
    }

    fn agent_manager_proxy(&self) -> Result<AgentManager1ProxyBlocking<'static>> {
        Ok(AgentManager1ProxyBlocking::builder(&self.conn)
            .destination(BLUEZ_SERVICE)?
            .path(AGENT_MANAGER_PATH)?
            .build()?)
    }

    /// Loads the full ObjectManager graph into the local BluetoothModel.
    pub fn refresh(&mut self) -> Result<()> {
        let managed = self.object_manager_proxy()?.get_managed_objects()?;
        let props = managed_objects_to_props(managed);
        let parsed: ManagedObjects = parse_managed_objects(&props)?;
        let adapter_paths: Vec<String> = parsed.adapters.iter().map(|a| a.path.clone()).collect();
        let device_paths: Vec<String> = parsed.devices.iter().map(|d| d.path.clone()).collect();

        let existing_devices: Vec<String> = self.model.devices().map(|d| d.path.clone()).collect();
        for path in existing_devices {
            if !device_paths.contains(&path) {
                self.model.remove_device(&path);
                self.meta.remove(&path);
            }
        }
        let existing_adapters: Vec<String> = self.model.adapters().map(|a| a.path.clone()).collect();
        for path in existing_adapters {
            if !adapter_paths.contains(&path) {
                self.model.remove_adapter(&path);
            }
        }
        for adapter in parsed.adapters {
            self.model.update_adapter(adapter);
        }
        for (path, new_meta) in parsed.metas {
            let previous = self.meta.get(&path).cloned().unwrap_or_default();
            let meta = DeviceMeta {
                pairing: previous.pairing,
                pairing_failed: previous.pairing_failed,
                ..new_meta
            };
            self.meta.insert(path, meta);
        }
        for device in parsed.devices {
            self.model.update_device(device);
        }
        self.meta.retain(|path, _| self.model.device(path).is_some());
        Ok(())
    }

    /// Drains pump events, applies to the model and returns model/service
    /// events.
    pub fn tick(&mut self) -> Vec<BluetoothServiceEvent> {
        let mut out = Vec::new();
        let raw_events: Vec<_> = self
            .pump
            .as_ref()
            .map(|pump| pump.drain())
            .unwrap_or_default();
        for item in raw_events {
            match item {
                Ok(signal) => self.handle_signal(signal, &mut out),
                Err(err) => self.last_error = Some(err),
            }
        }
        for event in self.model.drain_events() {
            out.push(BluetoothServiceEvent::Model(event));
        }
        out.append(&mut self.pending_events);
        out
    }

    fn handle_signal(&mut self, signal: BlueZSignal, out: &mut Vec<BluetoothServiceEvent>) {
        match signal {
            BlueZSignal::InterfacesAdded { path, interfaces } => {
                let parsed = parse_interfaces(&path, &interfaces);
                if let Some(adapter) = parsed.adapter {
                    self.model.update_adapter(adapter);
                    out.push(BluetoothServiceEvent::AdapterChanged(path.clone()));
                }
                if let Some(device) = parsed.device {
                    let previous = self.meta.get(&path).cloned().unwrap_or_default();
                    let meta = DeviceMeta {
                        pairing: previous.pairing,
                        pairing_failed: previous.pairing_failed,
                        ..parsed.meta.unwrap_or_default()
                    };
                    self.meta.insert(path.clone(), meta);
                    self.model.update_device(device);
                    out.push(BluetoothServiceEvent::DeviceChanged(path.clone()));
                } else if parsed.has_battery && let Some(percent) = parsed.battery_percent {
                    if let Some(mut device) = self.model.device(&path).cloned() {
                        device.battery_percent = Some(percent);
                        self.model.update_device(device);
                        out.push(BluetoothServiceEvent::DeviceChanged(path.clone()));
                    }
                }
            }
            BlueZSignal::InterfacesRemoved { path, interfaces } => {
                if interfaces.iter().any(|iface| iface == DEVICE_INTERFACE)
                    || interfaces.iter().any(|iface| iface == BATTERY_INTERFACE)
                {
                    self.model.remove_device(&path);
                    self.meta.remove(&path);
                }
                if interfaces.iter().any(|iface| iface == ADAPTER_INTERFACE) {
                    let removed: Vec<String> = self
                        .model
                        .devices()
                        .filter(|device| device.adapter == path)
                        .map(|device| device.path.clone())
                        .collect();
                    self.model.remove_adapter(&path);
                    for device_path in removed {
                        self.meta.remove(&device_path);
                    }
                    out.push(BluetoothServiceEvent::AdapterChanged(path));
                }
            }
            BlueZSignal::PropertiesChanged { path, interface, changed, invalidated } => {
                match interface.as_str() {
                    ADAPTER_INTERFACE => {
                        if let Some(mut adapter) = self.model.adapter(&path).cloned() {
                            if apply_adapter_properties(&mut adapter, &changed) {
                                self.model.update_adapter(adapter);
                                out.push(BluetoothServiceEvent::AdapterChanged(path));
                            } else if !invalidated.is_empty() {
                                self.reload_adapter(&path, out);
                            }
                        } else {
                            self.reload_adapter(&path, out);
                        }
                    }
                    DEVICE_INTERFACE => {
                        if let Some(mut device) = self.model.device(&path).cloned() {
                            let mut changed_any = apply_device_properties(&mut device, &changed);
                            if changed_any {
                                self.model.update_device(device);
                            }
                            let meta = self.meta.entry(path.clone()).or_default();
                            changed_any |= meta.apply_properties(&changed);
                            if changed_any {
                                out.push(BluetoothServiceEvent::DeviceChanged(path));
                            } else if !invalidated.is_empty() {
                                self.reload_device(&path, out);
                            }
                        } else {
                            self.reload_device(&path, out);
                        }
                    }
                    BATTERY_INTERFACE => {
                        if let Some(mut device) = self.model.device(&path).cloned() {
                            if let Some(percent) = parse_battery_percentage(&changed) {
                                device.battery_percent = Some(percent);
                                self.model.update_device(device);
                                out.push(BluetoothServiceEvent::DeviceChanged(path));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn reload_adapter(&mut self, path: &str, out: &mut Vec<BluetoothServiceEvent>) {
        match get_all_properties(&self.conn, BLUEZ_SERVICE, path, ADAPTER_INTERFACE) {
            Ok(props) => {
                self.model.update_adapter(parse_adapter(path, &props));
                out.push(BluetoothServiceEvent::AdapterChanged(path.to_string()));
            }
            Err(err) => self.last_error = Some(err.to_string()),
        }
    }

    fn reload_device(&mut self, path: &str, out: &mut Vec<BluetoothServiceEvent>) {
        match get_all_properties(&self.conn, BLUEZ_SERVICE, path, DEVICE_INTERFACE) {
            Ok(props) => {
                let mut device = parse_device(path, &props);
                if let Ok(battery) =
                    get_all_properties(&self.conn, BLUEZ_SERVICE, path, BATTERY_INTERFACE)
                {
                    device.battery_percent = parse_battery_percentage(&battery);
                }
                let previous = self.meta.get(path).cloned().unwrap_or_default();
                let meta = DeviceMeta {
                    pairing: previous.pairing,
                    pairing_failed: previous.pairing_failed,
                    ..DeviceMeta::parse(&props)
                };
                self.meta.insert(path.to_string(), meta);
                self.model.update_device(device);
                out.push(BluetoothServiceEvent::DeviceChanged(path.to_string()));
            }
            Err(err) => self.last_error = Some(err.to_string()),
        }
    }

    pub fn model(&self) -> &BluetoothModel<BlueZBackend> {
        &self.model
    }

    pub fn model_mut(&mut self) -> &mut BluetoothModel<BlueZBackend> {
        &mut self.model
    }

    pub fn adapters(&self) -> impl Iterator<Item = &BluetoothAdapter> {
        self.model.adapters()
    }

    pub fn devices(&self) -> impl Iterator<Item = &BluetoothDevice> {
        self.model.devices()
    }

    pub fn adapter(&self, path: &str) -> Option<&BluetoothAdapter> {
        self.model.adapter(path)
    }

    pub fn device(&self, path: &str) -> Option<&BluetoothDevice> {
        self.model.device(path)
    }

    pub fn meta(&self, path: &str) -> Option<&DeviceMeta> {
        self.meta.get(path)
    }

    /// Derived BlueZ state for a device (pairing/connected/disconnected).
    pub fn device_state(&self, path: &str) -> BluetoothDeviceState {
        match (self.model.device(path), self.meta.get(path)) {
            (Some(device), meta) => device_state(device, meta.unwrap_or(&DeviceMeta::default())),
            (None, _) => BluetoothDeviceState::Unknown,
        }
    }

    pub fn is_pairing(&self, path: &str) -> bool {
        self.meta.get(path).is_some_and(|meta| meta.pairing)
    }

    pub fn is_agent_registered(&self) -> bool {
        self.agent_registered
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

    /// Powers an adapter on/off through the kani-shell model backend.
    pub fn set_powered(&mut self, adapter_path: &str, powered: bool) -> Result<()> {
        self.model
            .set_powered(adapter_path, powered)
            .map_err(DbusExtraError::Backend)
    }

    /// Starts device discovery on an adapter.
    pub fn start_discovery(&mut self, adapter_path: &str) -> Result<()> {
        self.adapter_proxy(adapter_path)?.start_discovery()?;
        if let Some(mut adapter) = self.model.adapter(adapter_path).cloned() {
            adapter.discovering = true;
            self.model.update_adapter(adapter);
        }
        self.pending_events
            .push(BluetoothServiceEvent::AdapterChanged(adapter_path.to_string()));
        Ok(())
    }

    pub fn stop_discovery(&mut self, adapter_path: &str) -> Result<()> {
        self.adapter_proxy(adapter_path)?.stop_discovery()?;
        if let Some(mut adapter) = self.model.adapter(adapter_path).cloned() {
            adapter.discovering = false;
            self.model.update_adapter(adapter);
        }
        self.pending_events
            .push(BluetoothServiceEvent::AdapterChanged(adapter_path.to_string()));
        Ok(())
    }

    pub fn set_discoverable(&mut self, adapter_path: &str, discoverable: bool) -> Result<()> {
        set_property(
            &self.conn,
            BLUEZ_SERVICE,
            adapter_path,
            ADAPTER_INTERFACE,
            "Discoverable",
            discoverable,
        )?;
        if let Some(mut adapter) = self.model.adapter(adapter_path).cloned() {
            adapter.discoverable = discoverable;
            self.model.update_adapter(adapter);
        }
        Ok(())
    }

    pub fn set_pairable(&mut self, adapter_path: &str, pairable: bool) -> Result<()> {
        set_property(
            &self.conn,
            BLUEZ_SERVICE,
            adapter_path,
            ADAPTER_INTERFACE,
            "Pairable",
            pairable,
        )?;
        if let Some(mut adapter) = self.model.adapter(adapter_path).cloned() {
            adapter.pairable = pairable;
            self.model.update_adapter(adapter);
        }
        Ok(())
    }

    pub fn connect(&mut self, device_path: &str) -> Result<()> {
        self.model
            .connect(device_path)
            .map_err(DbusExtraError::Backend)
    }

    pub fn disconnect(&mut self, device_path: &str) -> Result<()> {
        self.model
            .disconnect(device_path)
            .map_err(DbusExtraError::Backend)
    }

    /// Runs `Device1.Pair` and tracks pairing/pairing-failed state.
    pub fn pair(&mut self, device_path: &str) -> Result<()> {
        if self.model.device(device_path).is_none() {
            return Err(DbusExtraError::NotFound(format!("Bluetooth device {device_path}")));
        }
        {
            let meta = self.meta.entry(device_path.to_string()).or_default();
            meta.pairing = true;
            meta.pairing_failed = false;
        }
        self.pending_events.push(BluetoothServiceEvent::PairingChanged {
            device: device_path.to_string(),
            pairing: true,
            failed: false,
        });
        let result = self.device_proxy(device_path)?.pair();
        match result {
            Ok(()) => {
                if let Some(meta) = self.meta.get_mut(device_path) {
                    meta.pairing = false;
                    meta.pairing_failed = false;
                }
                if let Some(mut device) = self.model.device(device_path).cloned() {
                    device.paired = true;
                    self.model.update_device(device);
                }
                self.pending_events.push(BluetoothServiceEvent::PairingChanged {
                    device: device_path.to_string(),
                    pairing: false,
                    failed: false,
                });
                Ok(())
            }
            Err(err) => {
                if let Some(meta) = self.meta.get_mut(device_path) {
                    meta.pairing = false;
                    meta.pairing_failed = true;
                }
                self.pending_events.push(BluetoothServiceEvent::PairingChanged {
                    device: device_path.to_string(),
                    pairing: false,
                    failed: true,
                });
                Err(err.into())
            }
        }
    }

    pub fn cancel_pair(&mut self, device_path: &str) -> Result<()> {
        self.device_proxy(device_path)?.cancel_pairing()?;
        if let Some(meta) = self.meta.get_mut(device_path) {
            meta.pairing = false;
            meta.pairing_failed = false;
        }
        self.pending_events.push(BluetoothServiceEvent::PairingChanged {
            device: device_path.to_string(),
            pairing: false,
            failed: false,
        });
        Ok(())
    }

    pub fn trust(&mut self, device_path: &str, trusted: bool) -> Result<()> {
        self.device_proxy(device_path)?.set_trusted(trusted)?;
        if let Some(mut device) = self.model.device(device_path).cloned() {
            device.trusted = trusted;
            self.model.update_device(device);
        }
        self.pending_events
            .push(BluetoothServiceEvent::DeviceChanged(device_path.to_string()));
        Ok(())
    }

    pub fn forget(&mut self, device_path: &str) -> Result<()> {
        let Some(device) = self.model.device(device_path).cloned() else {
            return Err(DbusExtraError::NotFound(format!("Bluetooth device {device_path}")));
        };
        let adapter_path = if device.adapter.is_empty() {
            adapter_path_for_device(device_path).ok_or_else(|| {
                DbusExtraError::InvalidState(format!(
                    "cannot derive adapter path for {device_path}"
                ))
            })?
        } else {
            device.adapter.clone()
        };
        let path = OwnedObjectPath::try_from(device_path)?;
        self.adapter_proxy(&adapter_path)?.remove_device(path)?;
        self.model.remove_device(device_path);
        self.meta.remove(device_path);
        Ok(())
    }

    /// Registers the auto-accepting `PairingAgent` with capability
    /// `NoInputNoOutput` and requests it as the default agent.
    pub fn register_agent(&mut self) -> Result<()> {
        self.register_agent_with_capability("NoInputNoOutput")
    }

    pub fn register_agent_with_capability(&mut self, capability: &str) -> Result<()> {
        self.conn.object_server().at(AGENT_PATH, PairingAgent)?;
        let agent_path = OwnedObjectPath::try_from(AGENT_PATH)?;
        let manager = self.agent_manager_proxy()?;
        manager.register_agent(agent_path.clone(), capability)?;
        let _ = manager.request_default_agent(agent_path);
        self.agent_registered = true;
        self.pending_events
            .push(BluetoothServiceEvent::AgentChanged(true));
        Ok(())
    }

    pub fn unregister_agent(&mut self) -> Result<()> {
        let agent_path = OwnedObjectPath::try_from(AGENT_PATH)?;
        let manager = self.agent_manager_proxy()?;
        let result = manager.unregister_agent(agent_path);
        if let Ok(true) = self
            .conn
            .object_server()
            .remove::<PairingAgent, _>(AGENT_PATH)
        {}
        self.agent_registered = false;
        self.pending_events
            .push(BluetoothServiceEvent::AgentChanged(false));
        result?;
        Ok(())
    }

    /// Sets a discovery filter map on an adapter (empty map clears filters
    /// only when BlueZ accepts it).
    pub fn set_discovery_filter(
        &self,
        adapter_path: &str,
        filter: HashMap<String, OwnedValue>,
    ) -> Result<()> {
        self.adapter_proxy(adapter_path)?
            .set_discovery_filter(filter)?;
        Ok(())
    }

    /// Converts a raw BlueZ cap helper for tests.
    pub fn agent_path() -> &'static str {
        AGENT_PATH
    }

    /// Keeps the interface name list referenced for documentation.
    pub fn interfaces() -> [&'static str; 5] {
        [
            OBJECT_MANAGER_INTERFACE,
            ADAPTER_INTERFACE,
            DEVICE_INTERFACE,
            BATTERY_INTERFACE,
            AGENT_MANAGER_INTERFACE,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bluetooth::model::{
        BlueZSignal as Signal, DeviceMeta, parse_interfaces,
    };
    use crate::value::PropValue;

    fn s(v: &str) -> PropValue {
        PropValue::String(v.into())
    }

    #[test]
    fn backend_command_dispatch_is_pure_for_unknown_device() {
        // BlueZBackend dispatch needs a bus, but path derivation is pure and
        // checked here without creating a connection.
        assert_eq!(
            adapter_path_for_device("/org/bluez/hci0/dev_AA_BB"),
            Some("/org/bluez/hci0".into())
        );
        let _ = BlueZBackend::new as fn(&BusConnection) -> BlueZBackend;
        assert_eq!(BluetoothService::agent_path(), AGENT_PATH);
        assert_eq!(BluetoothService::interfaces().len(), 5);
    }

    #[test]
    fn pure_signal_parsing_matches_interfaces_added() {
        let mut device_props = PropMap::new();
        device_props.insert("Address".into(), s("AA:BB:CC:DD:EE:FF"));
        device_props.insert("Alias".into(), s("Mouse"));
        device_props.insert("Connected".into(), PropValue::Bool(true));
        device_props.insert("Adapter".into(), s("/org/bluez/hci0"));
        let mut interfaces = PropMap::new();
        interfaces.insert(DEVICE_INTERFACE.into(), PropValue::Map(device_props.clone()));
        let signal = Signal::InterfacesAdded {
            path: "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF".into(),
            interfaces,
        };
        match signal {
            Signal::InterfacesAdded { path, interfaces } => {
                let parsed = parse_interfaces(&path, &interfaces);
                let device = parsed.device.unwrap();
                assert_eq!(device.alias, "Mouse");
                assert!(device.connected);
                assert_eq!(parsed.meta.unwrap(), DeviceMeta::default());
            }
            _ => unreachable!(),
        }
    }
}
