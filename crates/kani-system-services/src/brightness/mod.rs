// SPDX-License-Identifier: AGPL-3.0-only
//! Brightness device model, backend contract and change-event service.
//!
//! Three backends are provided:
//! * [`sysfs::SysfsBackend`] reads and writes `/sys/class/backlight` (root
//!   path injectable for temporary fixtures).
//! * [`ddc::DdcBackend`] wraps an external `ddcutil`-compatible command with
//!   explicit tool path and argument-list construction.
//! * [`MockBrightnessBackend`] for headless tests and shells.
//!
//! [`BrightnessService`] adds clamping, step adjustment, refresh diffing and a
//! queue of [`BrightnessEvent`] values. Construction never scans devices or
//! executes commands; callers explicitly call `refresh()`/`set_*`.

pub mod ddc;
pub mod sysfs;

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

/// Kind of brightness device / backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrightnessKind {
    Backlight,
    Ddc,
    Mock,
}

/// One controllable brightness device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrightnessDevice {
    pub id: String,
    pub name: String,
    pub kind: BrightnessKind,
    /// Current brightness value (`0..=max`).
    pub current: u32,
    /// Maximum raw brightness value; zero means unusable/unknown.
    pub max: u32,
    /// Optional actual hardware brightness (sysfs `actual_brightness`).
    pub actual: Option<u32>,
    /// Whether the current value could be read.
    pub readable: bool,
    /// Whether writes are expected to succeed (best-effort probe).
    pub writable: bool,
}

impl BrightnessDevice {
    /// Percentage in `0.0..=100.0`, or `0.0` when unavailable.
    pub fn percentage(&self) -> f32 {
        if self.max == 0 {
            0.0
        } else {
            ((self.current as f32 / self.max as f32) * 100.0).clamp(0.0, 100.0)
        }
    }

    /// Rounds `percentage` into a raw value clamped to `0..=max`.
    pub fn raw_from_percentage(&self, percentage: f32) -> u32 {
        if self.max == 0 || !percentage.is_finite() {
            return 0;
        }
        let percentage = percentage.clamp(0.0, 100.0);
        ((percentage / 100.0) * self.max as f32).round().clamp(0.0, self.max as f32) as u32
    }
}

/// Errors returned by brightness backends and the service.
#[derive(Debug)]
pub enum BrightnessError {
    NotFound(String),
    PermissionDenied(PathBuf),
    ReadOnly(String),
    InvalidValue(String),
    Io { path: PathBuf, source: std::io::Error },
    Parse(String),
    CommandFailed { command: String, status: Option<i32>, stderr: String },
    Timeout(String),
    Unsupported(String),
    Backend(String),
}

impl fmt::Display for BrightnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BrightnessError::NotFound(id) => write!(f, "brightness device not found: {id}"),
            BrightnessError::PermissionDenied(path) => {
                write!(f, "permission denied: {}", path.display())
            }
            BrightnessError::ReadOnly(id) => write!(f, "brightness device is read-only: {id}"),
            BrightnessError::InvalidValue(msg) => write!(f, "invalid brightness value: {msg}"),
            BrightnessError::Io { path, source } => {
                write!(f, "I/O error on {}: {source}", path.display())
            }
            BrightnessError::Parse(msg) => write!(f, "failed to parse brightness output: {msg}"),
            BrightnessError::CommandFailed { command, status, stderr } => write!(
                f,
                "brightness command failed ({command}, status {status:?}): {stderr}"
            ),
            BrightnessError::Timeout(msg) => write!(f, "brightness operation timed out: {msg}"),
            BrightnessError::Unsupported(msg) => write!(f, "unsupported brightness operation: {msg}"),
            BrightnessError::Backend(msg) => write!(f, "brightness backend error: {msg}"),
        }
    }
}

impl std::error::Error for BrightnessError {}

/// Backend boundary implemented by sysfs, ddcutil and mock backends.
pub trait BrightnessBackend {
    /// Lists all devices known to the backend.
    fn list_devices(&mut self) -> Result<Vec<BrightnessDevice>, BrightnessError>;

    /// Reads the current state of one device.
    fn refresh_device(&mut self, id: &str) -> Result<BrightnessDevice, BrightnessError>;

    /// Sets the raw brightness value of `id` and returns the refreshed device.
    fn set_brightness(&mut self, id: &str, value: u32) -> Result<BrightnessDevice, BrightnessError>;
}

/// Deterministic in-memory backend for tests and headless shells.
#[derive(Debug, Default)]
pub struct MockBrightnessBackend {
    devices: BTreeMap<String, BrightnessDevice>,
    /// Successful and attempted set calls, in order.
    pub sets: Vec<(String, u32)>,
    /// If set, `list_devices` fails with [`BrightnessError::Backend`].
    pub list_error: Option<String>,
    /// Per-device injected set error.
    pub set_errors: BTreeMap<String, String>,
}

impl MockBrightnessBackend {
    pub fn new(devices: impl IntoIterator<Item = BrightnessDevice>) -> Self {
        Self {
            devices: devices
                .into_iter()
                .map(|device| (device.id.clone(), device))
                .collect(),
            ..Self::default()
        }
    }

    pub fn with_default() -> Self {
        Self::new([BrightnessDevice {
            id: "panel".into(),
            name: "Panel".into(),
            kind: BrightnessKind::Mock,
            current: 50,
            max: 100,
            actual: Some(50),
            readable: true,
            writable: true,
        }])
    }

    pub fn insert(&mut self, device: BrightnessDevice) {
        self.devices.insert(device.id.clone(), device);
    }

    pub fn remove(&mut self, id: &str) -> Option<BrightnessDevice> {
        self.devices.remove(id)
    }
}

fn find_mock<'a>(
    devices: &'a BTreeMap<String, BrightnessDevice>,
    id: &str,
) -> Result<&'a BrightnessDevice, BrightnessError> {
    devices
        .get(id)
        .ok_or_else(|| BrightnessError::NotFound(id.to_string()))
}

impl BrightnessBackend for MockBrightnessBackend {
    fn list_devices(&mut self) -> Result<Vec<BrightnessDevice>, BrightnessError> {
        if let Some(message) = &self.list_error {
            return Err(BrightnessError::Backend(message.clone()));
        }
        Ok(self.devices.values().cloned().collect())
    }

    fn refresh_device(&mut self, id: &str) -> Result<BrightnessDevice, BrightnessError> {
        find_mock(&self.devices, id).cloned()
    }

    fn set_brightness(&mut self, id: &str, value: u32) -> Result<BrightnessDevice, BrightnessError> {
        self.sets.push((id.to_string(), value));
        if let Some(message) = self.set_errors.get(id) {
            return Err(BrightnessError::Backend(message.clone()));
        }
        let device = self
            .devices
            .get_mut(id)
            .ok_or_else(|| BrightnessError::NotFound(id.to_string()))?;
        if !device.writable {
            return Err(BrightnessError::ReadOnly(id.to_string()));
        }
        if device.max == 0 {
            return Err(BrightnessError::InvalidValue(format!(
                "device {id} has max_brightness 0"
            )));
        }
        if value > device.max {
            return Err(BrightnessError::InvalidValue(format!(
                "value {value} exceeds max_brightness {}",
                device.max
            )));
        }
        device.current = value;
        if device.actual.is_some() {
            device.actual = Some(value);
        }
        Ok(device.clone())
    }
}

/// Change event emitted by [`BrightnessService`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrightnessEvent {
    DeviceAdded(BrightnessDevice),
    DeviceRemoved { id: String },
    DeviceChanged {
        device: BrightnessDevice,
        previous: BrightnessDevice,
    },
}

/// High-level brightness service with clamping, stepping and change events.
///
/// The service owns its backend and never blocks implicitly: `refresh()` and
/// `set_*` call the backend synchronously on the caller's thread. Shells that
/// cannot block their UI thread should drive it from a worker.
pub struct BrightnessService<B: BrightnessBackend = MockBrightnessBackend> {
    backend: B,
    devices: Vec<BrightnessDevice>,
    events: Vec<BrightnessEvent>,
}

impl<B: BrightnessBackend> BrightnessService<B> {
    /// Creates the service without touching the backend.
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            devices: Vec::new(),
            events: Vec::new(),
        }
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    pub fn devices(&self) -> &[BrightnessDevice] {
        &self.devices
    }

    pub fn device(&self, id: &str) -> Option<&BrightnessDevice> {
        self.devices.iter().find(|device| device.id == id)
    }

    /// Lists devices from the backend, diffs against the local snapshot and
    /// queues add/remove/change events.
    pub fn refresh(&mut self) -> Result<(), BrightnessError> {
        let new_devices = self.backend.list_devices()?;
        let old_by_id: BTreeMap<String, BrightnessDevice> = self
            .devices
            .iter()
            .cloned()
            .map(|device| (device.id.clone(), device))
            .collect();
        let new_by_id: BTreeMap<String, BrightnessDevice> = new_devices
            .iter()
            .cloned()
            .map(|device| (device.id.clone(), device))
            .collect();

        for (id, previous) in &old_by_id {
            if !new_by_id.contains_key(id) {
                self.events.push(BrightnessEvent::DeviceRemoved { id: id.clone() });
                let _ = previous;
            }
        }
        for (id, device) in &new_by_id {
            match old_by_id.get(id) {
                None => self.events.push(BrightnessEvent::DeviceAdded(device.clone())),
                Some(previous) if previous != device => {
                    self.events.push(BrightnessEvent::DeviceChanged {
                        device: device.clone(),
                        previous: previous.clone(),
                    })
                }
                Some(_) => {}
            }
        }
        self.devices = new_devices;
        Ok(())
    }

    fn replace_device(&mut self, updated: BrightnessDevice) -> Option<BrightnessDevice> {
        let previous = self
            .devices
            .iter_mut()
            .find(|device| device.id == updated.id)
            .map(|slot| std::mem::replace(slot, updated.clone()));
        if let Some(previous) = &previous {
            if previous != &updated {
                self.events.push(BrightnessEvent::DeviceChanged {
                    device: updated,
                    previous: previous.clone(),
                });
            }
        }
        previous
    }

    fn local_device(&self, id: &str) -> Result<BrightnessDevice, BrightnessError> {
        self.device(id)
            .cloned()
            .ok_or_else(|| BrightnessError::NotFound(id.to_string()))
    }

    /// Sets a raw value, clamping it to the device's `0..=max` range.
    pub fn set_raw(&mut self, id: &str, value: u32) -> Result<BrightnessDevice, BrightnessError> {
        let local = self.local_device(id)?;
        if local.max == 0 {
            return Err(BrightnessError::InvalidValue(format!(
                "device {id} has max_brightness 0"
            )));
        }
        let clamped = value.min(local.max);
        let updated = self.backend.set_brightness(id, clamped)?;
        self.replace_device(updated.clone());
        Ok(updated)
    }

    /// Sets brightness from a percentage; non-finite values are rejected and
    /// finite values are clamped to `0.0..=100.0`.
    pub fn set_percent(
        &mut self,
        id: &str,
        percentage: f32,
    ) -> Result<BrightnessDevice, BrightnessError> {
        if !percentage.is_finite() {
            return Err(BrightnessError::InvalidValue(format!(
                "non-finite brightness percentage {percentage}"
            )));
        }
        let local = self.local_device(id)?;
        if local.max == 0 {
            return Err(BrightnessError::InvalidValue(format!(
                "device {id} has max_brightness 0"
            )));
        }
        let raw = local.raw_from_percentage(percentage);
        self.set_raw(id, raw)
    }

    /// Adjusts brightness by `delta_percent` percentage points, clamping at
    /// 0% and 100%.
    pub fn step_percent(
        &mut self,
        id: &str,
        delta_percent: f32,
    ) -> Result<BrightnessDevice, BrightnessError> {
        if !delta_percent.is_finite() {
            return Err(BrightnessError::InvalidValue(format!(
                "non-finite brightness step {delta_percent}"
            )));
        }
        let local = self.local_device(id)?;
        let target = (local.percentage() + delta_percent).clamp(0.0, 100.0);
        self.set_percent(id, target)
    }

    /// Adjusts brightness by raw units, clamping to `0..=max`.
    pub fn step_raw(
        &mut self,
        id: &str,
        delta: i64,
    ) -> Result<BrightnessDevice, BrightnessError> {
        let local = self.local_device(id)?;
        let target = (local.current as i64).saturating_add(delta).clamp(0, local.max as i64) as u32;
        self.set_raw(id, target)
    }

    /// Drains queued change events in order.
    pub fn drain_events(&mut self) -> Vec<BrightnessEvent> {
        std::mem::take(&mut self.events)
    }

    /// Returns queued change events without consuming them.
    pub fn pending_events(&self) -> Vec<BrightnessEvent> {
        self.events.clone()
    }
}

impl FromStr for BrightnessKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "backlight" | "sysfs" => Ok(BrightnessKind::Backlight),
            "ddc" | "ddcutil" => Ok(BrightnessKind::Ddc),
            "mock" => Ok(BrightnessKind::Mock),
            other => Err(format!("unknown brightness kind: {other}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, current: u32, max: u32) -> BrightnessDevice {
        BrightnessDevice {
            id: id.into(),
            name: id.to_uppercase(),
            kind: BrightnessKind::Mock,
            current,
            max,
            actual: Some(current),
            readable: true,
            writable: true,
        }
    }

    #[test]
    fn percentage_and_raw_roundtrip_and_clamp() {
        let dev = device("p", 25, 200);
        assert_eq!(dev.percentage(), 12.5);
        assert_eq!(dev.raw_from_percentage(50.0), 100);
        assert_eq!(dev.raw_from_percentage(-5.0), 0);
        assert_eq!(dev.raw_from_percentage(150.0), 200);
        assert_eq!(dev.raw_from_percentage(f32::NAN), 0);
        let zero = device("z", 0, 0);
        assert_eq!(zero.percentage(), 0.0);
        assert_eq!(zero.raw_from_percentage(50.0), 0);
    }

    #[test]
    fn refresh_emits_add_change_remove_events() {
        let backend = MockBrightnessBackend::with_default();
        let mut service = BrightnessService::new(backend);
        assert!(service.devices().is_empty());
        service.refresh().unwrap();
        assert_eq!(service.pending_events().len(), 1);
        assert!(matches!(
            service.pending_events()[0],
            BrightnessEvent::DeviceAdded(_)
        ));
        service.drain_events();

        // No change -> no event.
        service.refresh().unwrap();
        assert!(service.pending_events().is_empty());

        // Backend gains a device and changes the existing one.
        let mut panel = service.device("panel").unwrap().clone();
        panel.current = 75;
        service.backend_mut().insert(panel);
        service.backend_mut().insert(device("external", 10, 100));
        service.refresh().unwrap();
        let events = service.drain_events();
        assert_eq!(events.len(), 2);
        // Events are emitted in device-id order.
        assert!(matches!(events[0], BrightnessEvent::DeviceAdded(_)));
        assert!(matches!(events[1], BrightnessEvent::DeviceChanged { .. }));
        assert_eq!(service.device("panel").unwrap().percentage(), 75.0);

        service.backend_mut().remove("external");
        service.refresh().unwrap();
        assert_eq!(
            service.drain_events(),
            vec![BrightnessEvent::DeviceRemoved { id: "external".into() }]
        );
        assert!(service.device("external").is_none());
    }

    #[test]
    fn set_percent_clamps_rounds_and_emits_change() {
        let backend = MockBrightnessBackend::with_default();
        let mut service = BrightnessService::new(backend);
        service.refresh().unwrap();
        service.drain_events();

        let updated = service.set_percent("panel", 150.0).unwrap();
        assert_eq!(updated.current, 100);
        assert_eq!(service.device("panel").unwrap().current, 100);
        let events = service.drain_events();
        assert_eq!(events.len(), 1);
        match &events[0] {
            BrightnessEvent::DeviceChanged { device, previous } => {
                assert_eq!(device.current, 100);
                assert_eq!(previous.current, 50);
            }
            other => panic!("unexpected event {other:?}"),
        }

        let updated = service.set_percent("panel", -20.0).unwrap();
        assert_eq!(updated.current, 0);
        service.drain_events();

        // Raw values clamp to max.
        let updated = service.set_raw("panel", 500).unwrap();
        assert_eq!(updated.current, 100);
        assert_eq!(service.backend().sets.last(), Some(&("panel".to_string(), 100)));

        // Same value succeeds without a change event.
        service.drain_events();
        let updated = service.set_raw("panel", 100).unwrap();
        assert_eq!(updated.current, 100);
        assert!(service.pending_events().is_empty());
    }

    #[test]
    fn step_percent_and_step_raw_clamp_at_bounds() {
        let backend = MockBrightnessBackend::new([device("p", 50, 100)]);
        let mut service = BrightnessService::new(backend);
        service.refresh().unwrap();
        service.drain_events();
        let updated = service.step_percent("p", 10.0).unwrap();
        assert_eq!(updated.current, 60);
        let updated = service.step_percent("p", 200.0).unwrap();
        assert_eq!(updated.current, 100);
        let updated = service.step_raw("p", -150).unwrap();
        assert_eq!(updated.current, 0);
        let updated = service.step_raw("p", 1_000).unwrap();
        assert_eq!(updated.current, 100);
        assert!(service.set_percent("p", f32::NAN).is_err());
        assert!(service.step_percent("p", f32::INFINITY).is_err());
        assert!(matches!(
            service.set_percent("missing", 10.0),
            Err(BrightnessError::NotFound(_))
        ));
    }

    #[test]
    fn backend_errors_propagate_without_mutating_state() {
        let mut backend = MockBrightnessBackend::with_default();
        backend.set_errors.insert("panel".into(), "hardware gone".into());
        let mut service = BrightnessService::new(backend);
        service.refresh().unwrap();
        service.drain_events();
        let err = service.set_percent("panel", 10.0).unwrap_err();
        assert!(matches!(err, BrightnessError::Backend(_)));
        assert_eq!(service.device("panel").unwrap().current, 50);
        assert!(service.pending_events().is_empty());

        // Read-only device is rejected by the mock backend.
        let mut readonly = device("ro", 10, 100);
        readonly.writable = false;
        let backend = MockBrightnessBackend::new([readonly]);
        let mut service = BrightnessService::new(backend);
        service.refresh().unwrap();
        assert!(matches!(
            service.set_raw("ro", 20),
            Err(BrightnessError::ReadOnly(_))
        ));
    }
}
