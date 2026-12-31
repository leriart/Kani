//! BlueZ adapter/device model.
//!
//! Pure model with injectable backend commands; no Bluetooth sockets or D-Bus
//! system bus are touched. The future adapter connects this to
//! `org.bluez` on the system bus.

use std::collections::BTreeMap;

pub const BLUEZ_SERVICE: &str = "org.bluez";
pub const ADAPTER_INTERFACE: &str = "org.bluez.Adapter1";
pub const DEVICE_INTERFACE: &str = "org.bluez.Device1";

#[derive(Debug, Clone, PartialEq, Default)]
pub struct BluetoothAdapter {
    pub path: String,
    pub address: String,
    pub name: String,
    pub powered: bool,
    pub discoverable: bool,
    pub discovering: bool,
    pub pairable: bool,
}

impl BluetoothAdapter {
    pub fn new(path: impl Into<String>) -> Self {
        Self { path: path.into(), ..Self::default() }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct BluetoothDevice {
    pub path: String,
    pub adapter: String,
    pub address: String,
    pub name: String,
    pub alias: String,
    pub icon: String,
    pub paired: bool,
    pub trusted: bool,
    pub connected: bool,
    pub blocked: bool,
    pub battery_percent: Option<u8>,
    pub rssi: Option<i16>,
}

impl BluetoothDevice {
    pub fn new(path: impl Into<String>, address: impl Into<String>) -> Self {
        Self { path: path.into(), address: address.into(), ..Self::default() }
    }

    pub fn display_name(&self) -> &str {
        if !self.alias.is_empty() {
            &self.alias
        } else if !self.name.is_empty() {
            &self.name
        } else {
            &self.address
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BluetoothCommand {
    SetPowered { adapter: String, powered: bool },
    StartDiscovery { adapter: String },
    StopDiscovery { adapter: String },
    Connect { device: String },
    Disconnect { device: String },
    Pair { device: String },
    RemoveDevice { device: String },
}

pub trait BluetoothBackend {
    fn apply(&mut self, command: &BluetoothCommand) -> Result<(), String>;
}

#[derive(Debug, Default)]
pub struct OfflineBluetoothBackend;

impl BluetoothBackend for OfflineBluetoothBackend {
    fn apply(&mut self, _command: &BluetoothCommand) -> Result<(), String> {
        Err("Bluetooth backend not connected".into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BluetoothEvent {
    AdapterAdded(String),
    AdapterRemoved(String),
    DeviceAdded(String),
    DeviceRemoved(String),
    Connected(String),
    Disconnected(String),
}

pub struct BluetoothModel<T: BluetoothBackend = OfflineBluetoothBackend> {
    adapters: BTreeMap<String, BluetoothAdapter>,
    devices: BTreeMap<String, BluetoothDevice>,
    events: Vec<BluetoothEvent>,
    backend: T,
}

impl<T: BluetoothBackend> BluetoothModel<T> {
    pub fn new(backend: T) -> Self {
        Self { adapters: BTreeMap::new(), devices: BTreeMap::new(), events: Vec::new(), backend }
    }

    pub fn adapters(&self) -> impl Iterator<Item = &BluetoothAdapter> {
        self.adapters.values()
    }

    pub fn devices(&self) -> impl Iterator<Item = &BluetoothDevice> {
        self.devices.values()
    }

    pub fn adapter(&self, path: &str) -> Option<&BluetoothAdapter> {
        self.adapters.get(path)
    }

    pub fn device(&self, path: &str) -> Option<&BluetoothDevice> {
        self.devices.get(path)
    }

    pub fn update_adapter(&mut self, adapter: BluetoothAdapter) {
        let path = adapter.path.clone();
        if self.adapters.insert(path.clone(), adapter).is_none() {
            self.events.push(BluetoothEvent::AdapterAdded(path));
        }
    }

    pub fn remove_adapter(&mut self, path: &str) -> Option<BluetoothAdapter> {
        let removed = self.adapters.remove(path)?;
        let device_paths: Vec<String> = self
            .devices
            .values()
            .filter(|d| d.adapter == path)
            .map(|d| d.path.clone())
            .collect();
        for device_path in device_paths {
            if self.devices.remove(&device_path).is_some() {
                self.events.push(BluetoothEvent::DeviceRemoved(device_path));
            }
        }
        self.events.push(BluetoothEvent::AdapterRemoved(path.to_string()));
        Some(removed)
    }

    pub fn update_device(&mut self, device: BluetoothDevice) {
        let path = device.path.clone();
        let was_connected = self.devices.get(&path).is_some_and(|d| d.connected);
        let now_connected = device.connected;
        if self.devices.insert(path.clone(), device).is_none() {
            self.events.push(BluetoothEvent::DeviceAdded(path.clone()));
        }
        if !was_connected && now_connected {
            self.events.push(BluetoothEvent::Connected(path));
        } else if was_connected && !now_connected {
            self.events.push(BluetoothEvent::Disconnected(path));
        }
    }

    pub fn remove_device(&mut self, path: &str) -> Option<BluetoothDevice> {
        let removed = self.devices.remove(path)?;
        self.events.push(BluetoothEvent::DeviceRemoved(path.to_string()));
        Some(removed)
    }

    pub fn set_powered(&mut self, adapter: &str, powered: bool) -> Result<(), String> {
        if !self.adapters.contains_key(adapter) {
            return Err(format!("unknown adapter {adapter}"));
        }
        self.backend
            .apply(&BluetoothCommand::SetPowered { adapter: adapter.to_string(), powered })?;
        if let Some(a) = self.adapters.get_mut(adapter) {
            a.powered = powered;
        }
        Ok(())
    }

    pub fn connect(&mut self, device_path: &str) -> Result<(), String> {
        if !self.devices.contains_key(device_path) {
            return Err(format!("unknown device {device_path}"));
        }
        self.backend.apply(&BluetoothCommand::Connect { device: device_path.to_string() })?;
        if let Some(d) = self.devices.get_mut(device_path) {
            d.connected = true;
        }
        self.events.push(BluetoothEvent::Connected(device_path.to_string()));
        Ok(())
    }

    pub fn disconnect(&mut self, device_path: &str) -> Result<(), String> {
        if !self.devices.contains_key(device_path) {
            return Err(format!("unknown device {device_path}"));
        }
        self.backend
            .apply(&BluetoothCommand::Disconnect { device: device_path.to_string() })?;
        if let Some(d) = self.devices.get_mut(device_path) {
            d.connected = false;
        }
        self.events.push(BluetoothEvent::Disconnected(device_path.to_string()));
        Ok(())
    }

    pub fn connected_devices(&self) -> impl Iterator<Item = &BluetoothDevice> {
        self.devices.values().filter(|d| d.connected)
    }

    pub fn drain_events(&mut self) -> Vec<BluetoothEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn backend_mut(&mut self) -> &mut T {
        &mut self.backend
    }
}

impl BluetoothModel<OfflineBluetoothBackend> {
    pub fn offline() -> Self {
        Self::new(OfflineBluetoothBackend)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct RecordingBackend {
        commands: Vec<BluetoothCommand>,
    }

    impl BluetoothBackend for RecordingBackend {
        fn apply(&mut self, command: &BluetoothCommand) -> Result<(), String> {
            self.commands.push(command.clone());
            Ok(())
        }
    }

    #[test]
    fn adapters_devices_and_connection_events() {
        let mut model = BluetoothModel::new(RecordingBackend { commands: Vec::new() });
        let mut adapter = BluetoothAdapter::new("/org/bluez/hci0");
        adapter.address = "00:11:22:33:44:55".into();
        model.update_adapter(adapter);
        assert_eq!(model.drain_events(), vec![BluetoothEvent::AdapterAdded("/org/bluez/hci0".into())]);
        model.set_powered("/org/bluez/hci0", true).unwrap();
        assert!(model.adapter("/org/bluez/hci0").unwrap().powered);
        assert!(model.set_powered("/missing", true).is_err());

        let mut device = BluetoothDevice::new("/org/bluez/hci0/dev_AA", "AA:BB:CC:DD:EE:FF");
        device.adapter = "/org/bluez/hci0".into();
        device.alias = "Headphones".into();
        model.update_device(device.clone());
        assert_eq!(model.device(&device.path).unwrap().display_name(), "Headphones");
        model.connect(&device.path).unwrap();
        assert_eq!(model.connected_devices().count(), 1);
        model.disconnect(&device.path).unwrap();
        assert_eq!(model.connected_devices().count(), 0);
        assert!(model.connect("/missing").is_err());

        // Incoming property update also emits connect/disconnect events.
        device.connected = true;
        model.update_device(device.clone());
        device.connected = false;
        model.update_device(device);
        let events = model.drain_events();
        assert!(events.contains(&BluetoothEvent::DeviceAdded("/org/bluez/hci0/dev_AA".into())));
        assert!(events.iter().filter(|e| matches!(e, BluetoothEvent::Connected(_))).count() >= 2);

        model.remove_adapter("/org/bluez/hci0");
        assert_eq!(model.devices().count(), 0);
        assert!(BluetoothModel::offline().set_powered("/x", true).is_err());
    }
}
