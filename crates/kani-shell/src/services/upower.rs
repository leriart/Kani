//! UPower battery/power device model.
//!
//! Pure state model fed by property maps; the session/system-bus adapter is
//! intentionally a documented stub. Tests construct devices directly.

use std::collections::BTreeMap;

pub const UPOWER_SERVICE: &str = "org.freedesktop.UPower";
pub const UPOWER_PATH: &str = "/org/freedesktop/UPower";
pub const UPOWER_DEVICE_INTERFACE: &str = "org.freedesktop.UPower.Device";

/// `UPower.Device.State` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BatteryState {
    #[default]
    Unknown,
    Charging,
    Discharging,
    Empty,
    FullyCharged,
    PendingCharge,
    PendingDischarge,
}

impl BatteryState {
    pub fn from_u32(value: u32) -> Self {
        match value {
            1 => BatteryState::Charging,
            2 => BatteryState::Discharging,
            3 => BatteryState::Empty,
            4 => BatteryState::FullyCharged,
            5 => BatteryState::PendingCharge,
            6 => BatteryState::PendingDischarge,
            _ => BatteryState::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            BatteryState::Unknown => "Unknown",
            BatteryState::Charging => "Charging",
            BatteryState::Discharging => "Discharging",
            BatteryState::Empty => "Empty",
            BatteryState::FullyCharged => "FullyCharged",
            BatteryState::PendingCharge => "PendingCharge",
            BatteryState::PendingDischarge => "PendingDischarge",
        }
    }

    pub fn is_charging(self) -> bool {
        matches!(self, BatteryState::Charging | BatteryState::FullyCharged | BatteryState::PendingCharge)
    }
}

/// One UPower device (battery, mouse, UPS, ...).
#[derive(Debug, Clone, PartialEq)]
pub struct BatteryDevice {
    pub path: String,
    pub model: String,
    pub native_path: String,
    pub percentage: f64,
    pub state: BatteryState,
    pub energy: f64,
    pub energy_full: f64,
    pub energy_rate: f64,
    pub time_to_empty_s: i64,
    pub time_to_full_s: i64,
    pub capacity: f64,
    pub is_present: bool,
    pub icon_name: String,
}

impl Default for BatteryDevice {
    fn default() -> Self {
        Self {
            path: String::new(),
            model: String::new(),
            native_path: String::new(),
            percentage: 0.0,
            state: BatteryState::Unknown,
            energy: 0.0,
            energy_full: 0.0,
            energy_rate: 0.0,
            time_to_empty_s: 0,
            time_to_full_s: 0,
            capacity: 0.0,
            is_present: false,
            icon_name: String::from("battery-missing-symbolic"),
        }
    }
}

impl BatteryDevice {
    pub fn new(path: impl Into<String>) -> Self {
        Self { path: path.into(), ..Self::default() }
    }

    /// Clamped percentage in `0..=100`.
    pub fn percentage_clamped(&self) -> f64 {
        self.percentage.clamp(0.0, 100.0)
    }
}

/// Aggregate power state.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UPowerModel {
    pub on_battery: bool,
    pub lid_is_closed: bool,
    pub display_device: Option<String>,
    pub devices: BTreeMap<String, BatteryDevice>,
    pub service_available: bool,
}

impl UPowerModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts or updates a device; returns whether its value changed.
    pub fn update_device(&mut self, device: BatteryDevice) -> bool {
        let changed = self.devices.get(&device.path) != Some(&device);
        self.devices.insert(device.path.clone(), device);
        changed
    }

    pub fn remove_device(&mut self, path: &str) -> Option<BatteryDevice> {
        let removed = self.devices.remove(path);
        if self.display_device.as_deref() == Some(path) {
            self.display_device = None;
        }
        removed
    }

    pub fn set_display_device(&mut self, path: impl Into<String>) {
        self.display_device = Some(path.into());
    }

    pub fn display_device(&self) -> Option<&BatteryDevice> {
        self.display_device
            .as_deref()
            .and_then(|path| self.devices.get(path))
            .or_else(|| self.devices.values().next())
    }

    /// Aggregate percentage across present batteries, or `None` if none.
    pub fn percentage(&self) -> Option<f64> {
        let present: Vec<&BatteryDevice> = self.devices.values().filter(|d| d.is_present).collect();
        if present.is_empty() {
            return None;
        }
        let total: f64 = present.iter().map(|d| d.percentage_clamped()).sum();
        Some(total / present.len() as f64)
    }

    pub fn is_charging(&self) -> bool {
        self.devices.values().filter(|d| d.is_present).any(|d| d.state.is_charging())
    }

    /// Seconds until empty/full from the display device (or first present).
    pub fn time_remaining_s(&self) -> Option<i64> {
        self.display_device().and_then(|device| {
            let seconds = if device.state == BatteryState::Charging {
                device.time_to_full_s
            } else {
                device.time_to_empty_s
            };
            (seconds > 0).then_some(seconds)
        })
    }

    /// Applies the root UPower property snapshot (`OnBattery`, `LidIsClosed`).
    pub fn apply_root_properties(&mut self, on_battery: Option<bool>, lid_is_closed: Option<bool>) {
        if let Some(v) = on_battery {
            self.on_battery = v;
        }
        if let Some(v) = lid_is_closed {
            self.lid_is_closed = v;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn battery(path: &str, pct: f64, state: BatteryState) -> BatteryDevice {
        BatteryDevice {
            path: path.into(),
            is_present: true,
            percentage: pct,
            state,
            time_to_empty_s: 3600,
            time_to_full_s: 1800,
            ..BatteryDevice::default()
        }
    }

    #[test]
    fn updates_removes_and_aggregates_devices() {
        let mut model = UPowerModel::new();
        assert!(model.update_device(battery("/bat/BAT0", 80.0, BatteryState::Discharging)));
        assert!(!model.update_device(battery("/bat/BAT0", 80.0, BatteryState::Discharging)));
        model.update_device(battery("/bat/BAT1", 60.0, BatteryState::Charging));
        model.set_display_device("/bat/BAT0");
        assert_eq!(model.display_device().unwrap().path, "/bat/BAT0");
        assert_eq!(model.percentage(), Some(70.0));
        assert!(model.is_charging());
        assert_eq!(model.time_remaining_s(), Some(3600));

        model.set_display_device("/bat/BAT1");
        assert_eq!(model.time_remaining_s(), Some(1800));
        assert!(model.remove_device("/bat/BAT1").is_some());
        assert_eq!(model.display_device().unwrap().path, "/bat/BAT0");
        assert_eq!(model.percentage(), Some(80.0));
    }

    #[test]
    fn missing_devices_and_state_parsing() {
        let mut model = UPowerModel::new();
        assert_eq!(model.percentage(), None);
        assert_eq!(model.time_remaining_s(), None);
        assert!(!model.is_charging());
        model.apply_root_properties(Some(true), Some(false));
        assert!(model.on_battery);
        assert!(!model.lid_is_closed);
        assert_eq!(BatteryState::from_u32(1), BatteryState::Charging);
        assert_eq!(BatteryState::from_u32(2), BatteryState::Discharging);
        assert_eq!(BatteryState::from_u32(99), BatteryState::Unknown);
        assert_eq!(BatteryState::FullyCharged.as_str(), "FullyCharged");
        assert!(BatteryState::PendingCharge.is_charging());
        assert!(!BatteryState::Discharging.is_charging());
        assert_eq!(battery("p", 150.0, BatteryState::Empty).percentage_clamped(), 100.0);
    }
}
