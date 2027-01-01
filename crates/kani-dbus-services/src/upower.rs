//! UPower devices and PowerProfiles clients.
//!
//! The state machine is a pure wrapper around `kani_shell`'s [`UPowerModel`]
//! and [`BatteryDevice`] models; all D-Bus parsing can be exercised without a
//! bus through [`UPowerState`] and the conversion helpers.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use futures_util::future::{Either, select};
use futures_util::StreamExt;
use kani_shell::services::mpris::VariantValue;
use kani_shell::services::upower::{
    BatteryDevice, BatteryState, UPOWER_DEVICE_INTERFACE, UPOWER_PATH, UPOWER_SERVICE,
    UPowerModel,
};
use zbus::names::{BusName, InterfaceName};
use zbus::proxy::CacheProperties;
use zbus::zvariant::{DynamicTuple, OwnedObjectPath, OwnedValue, Value};

use crate::convert::{
    owned_map_to_variants, value_as_bool, value_as_f64, value_as_i64, value_as_str,
    value_as_string_list, value_as_raw_dict_entries, value_to_variant,
};
use crate::{Error, Result};

/// Root interface of the UPower service.
pub const UPOWER_ROOT_INTERFACE: &str = "org.freedesktop.UPower";

/// Legacy PowerProfiles daemon bus name.
pub const POWER_PROFILES_SERVICE_HADESS: &str = "net.hadess.PowerProfiles";
/// Newer UPower-hosted PowerProfiles bus name.
pub const POWER_PROFILES_SERVICE_UPOWER: &str = "org.freedesktop.UPower.PowerProfiles";
/// Interface exposed by power-profiles-daemon (also used by UPower's copy).
pub const POWER_PROFILES_INTERFACE: &str = "net.hadess.PowerProfiles";
/// Path used by power-profiles-daemon.
pub const POWER_PROFILES_PATH_HADESS: &str = "/net/hadess/PowerProfiles";
/// Path used by the UPower-hosted variant.
pub const POWER_PROFILES_PATH_UPOWER: &str = "/org/freedesktop/UPower/PowerProfiles";

/// Supported active power profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PowerProfile {
    Performance,
    #[default]
    Balanced,
    PowerSaver,
    Unknown,
}

impl PowerProfile {
    pub fn parse(value: &str) -> Self {
        match value {
            "performance" => PowerProfile::Performance,
            "balanced" => PowerProfile::Balanced,
            "power-saver" => PowerProfile::PowerSaver,
            _ => PowerProfile::Unknown,
        }
    }

    pub fn as_dbus(self) -> Option<&'static str> {
        match self {
            PowerProfile::Performance => Some("performance"),
            PowerProfile::Balanced => Some("balanced"),
            PowerProfile::PowerSaver => Some("power-saver"),
            PowerProfile::Unknown => None,
        }
    }
}

/// One application hold requested through PowerProfiles.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PowerProfileHold {
    pub application_id: String,
    pub profile: PowerProfile,
    pub reason: String,
}

/// Pure PowerProfiles state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PowerProfilesState {
    pub available: bool,
    pub active_profile: PowerProfile,
    pub profiles: Vec<String>,
    pub holds: Vec<PowerProfileHold>,
    pub degradation_reason: Option<String>,
}

impl PowerProfilesState {
    pub fn has_performance_profile(&self) -> bool {
        self.profiles.iter().any(|p| p == "performance")
    }

    pub fn is_degraded(&self) -> bool {
        self.degradation_reason.as_deref().is_some_and(|r| !r.is_empty())
    }

    /// Applies an already-converted property map (used by pure tests and by
    /// the `PropertiesChanged` path). `Holds` is ignored here because it needs
    /// the structured `aa{sv}` representation: use [`Self::apply_raw_properties`].
    pub fn apply_properties(&mut self, properties: &BTreeMap<String, VariantValue>) -> bool {
        let before = self.clone();
        if let Some(value) = properties
            .get("ActiveProfile")
            .or_else(|| properties.get("Profile"))
            .and_then(VariantValue::as_str)
        {
            self.active_profile = PowerProfile::parse(value);
        }
        if let Some(profiles) = properties.get("Profiles").and_then(VariantValue::as_string_list) {
            self.profiles = profiles;
        }
        for key in ["DegradationReason", "PerformanceDegraded"] {
            if let Some(reason) = properties.get(key).and_then(VariantValue::as_str) {
                self.degradation_reason = (!reason.is_empty()).then(|| reason.to_string());
            }
        }
        self.available = true;
        before != *self
    }

    /// Applies a raw `a{sv}` map from zbus, including structured `Holds`.
    pub fn apply_raw_properties(&mut self, properties: &HashMap<String, OwnedValue>) -> bool {
        let before = self.clone();
        if let Some(value) = properties
            .get("ActiveProfile")
            .or_else(|| properties.get("Profile"))
            .and_then(|v| value_as_str(v))
        {
            self.active_profile = PowerProfile::parse(&value);
        }
        if let Some(value) = properties.get("Profiles") {
            if let Some(profiles) = value_as_string_list(value) {
                self.profiles = profiles;
            }
        }
        if let Some(value) = properties
            .get("Holds")
            .or_else(|| properties.get("ActiveProfileHolds"))
        {
            self.holds = parse_holds_value(value);
        }
        for key in ["DegradationReason", "PerformanceDegraded"] {
            if let Some(value) = properties.get(key) {
                if let Some(reason) = value_as_str(value) {
                    self.degradation_reason = (!reason.is_empty()).then_some(reason);
                }
            }
        }
        self.available = true;
        before != *self
    }
}

fn parse_holds_value(value: &Value<'_>) -> Vec<PowerProfileHold> {
    match crate::convert::unwrap_value(value) {
        Value::Array(array) => array.iter().flat_map(parse_hold_item).collect(),
        other => parse_hold_dict(other).into_iter().collect(),
    }
}

fn parse_hold_item(value: &Value<'_>) -> Option<PowerProfileHold> {
    match crate::convert::unwrap_value(value) {
        Value::Dict(_) => parse_hold_dict(value),
        _ => None,
    }
}

fn parse_hold_dict(value: &Value<'_>) -> Option<PowerProfileHold> {
    let entries = value_as_raw_dict_entries(value);
    if entries.is_empty() {
        return None;
    }
    let mut hold = PowerProfileHold::default();
    for (key, value) in entries {
        match key.as_str() {
            "application_id" | "applicationId" | "application-id" | "app_id" => {
                if let Some(s) = value_as_str(value) {
                    hold.application_id = s;
                }
            }
            "profile" => {
                if let Some(s) = value_as_str(value) {
                    hold.profile = PowerProfile::parse(&s);
                }
            }
            "reason" => {
                if let Some(s) = value_as_str(value) {
                    hold.reason = s;
                }
            }
            _ => {}
        }
    }
    Some(hold)
}

/// Candidate endpoint for the PowerProfiles D-Bus service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerProfilesEndpoint {
    pub service: &'static str,
    pub path: &'static str,
    pub interface: &'static str,
}

impl PowerProfilesEndpoint {
    pub const CANDIDATES: [Self; 4] = [
        Self {
            service: POWER_PROFILES_SERVICE_HADESS,
            path: POWER_PROFILES_PATH_HADESS,
            interface: POWER_PROFILES_INTERFACE,
        },
        Self {
            service: POWER_PROFILES_SERVICE_UPOWER,
            path: POWER_PROFILES_PATH_UPOWER,
            interface: POWER_PROFILES_INTERFACE,
        },
        Self {
            service: POWER_PROFILES_SERVICE_UPOWER,
            path: POWER_PROFILES_PATH_UPOWER,
            interface: "org.freedesktop.UPower.PowerProfiles",
        },
        Self {
            service: UPOWER_SERVICE,
            path: POWER_PROFILES_PATH_UPOWER,
            interface: "org.freedesktop.UPower.PowerProfiles",
        },
    ];

    /// Probes the bus for the first available PowerProfiles endpoint.
    pub async fn detect(connection: &zbus::Connection) -> Option<Self> {
        for endpoint in Self::CANDIDATES {
            let proxy = match properties_proxy(connection, endpoint.service, endpoint.path).await {
                Ok(proxy) => proxy,
                Err(_) => continue,
            };
            let interface = match interface_name(endpoint.interface) {
                Ok(interface) => interface,
                Err(_) => continue,
            };
            let reply: std::result::Result<HashMap<String, OwnedValue>, _> =
                proxy
                .call("GetAll", &DynamicTuple((interface,)))
                .await;
            if reply.is_ok() {
                return Some(endpoint);
            }
        }
        None
    }
}

/// Pure UPower state plus PowerProfiles state.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UPowerState {
    pub model: UPowerModel,
    pub power_profiles: PowerProfilesState,
}

impl UPowerState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Health percentage is UPower's `Capacity` field on the battery device.
    pub fn health_percentage(&self, path: &str) -> Option<f64> {
        self.model.devices.get(path).map(health_percentage)
    }

    /// Applies root UPower properties (`OnBattery`, `LidIsClosed`,
    /// `DisplayDevice`).
    pub fn apply_root_properties(&mut self, properties: &BTreeMap<String, VariantValue>) -> bool {
        let before = self.model.clone();
        self.model.apply_root_properties(
            properties.get("OnBattery").and_then(VariantValue::as_bool),
            properties.get("LidIsClosed").and_then(VariantValue::as_bool),
        );
        if let Some(path) = properties.get("DisplayDevice").and_then(VariantValue::as_str) {
            if !path.is_empty() {
                self.model.set_display_device(path);
            }
        }
        before != self.model
    }

    pub fn apply_root_raw_properties(&mut self, properties: &HashMap<String, OwnedValue>) -> bool {
        self.apply_root_properties(&owned_map_to_variants(properties))
    }

    /// Inserts or updates one device from a property map.
    pub fn apply_device_properties(
        &mut self,
        path: &str,
        properties: &BTreeMap<String, VariantValue>,
    ) -> bool {
        let mut device = self
            .model
            .devices
            .get(path)
            .cloned()
            .unwrap_or_else(|| BatteryDevice::new(path));
        if !apply_device_properties(&mut device, properties) {
            // Still ensure the device exists even for an empty first snapshot.
            return self.model.update_device(device);
        }
        self.model.update_device(device)
    }

    pub fn apply_device_raw_properties(
        &mut self,
        path: &str,
        properties: &HashMap<String, OwnedValue>,
    ) -> bool {
        self.apply_device_properties(path, &owned_map_to_variants(properties))
    }
}

/// UPower `Capacity`/health percentage, clamped to `0..=100`.
pub fn health_percentage(device: &BatteryDevice) -> f64 {
    device.capacity.clamp(0.0, 100.0)
}

/// Converts a UPower device property map into a [`BatteryDevice`].
pub fn device_from_properties(
    path: &str,
    properties: &BTreeMap<String, VariantValue>,
) -> BatteryDevice {
    let mut device = BatteryDevice::new(path);
    apply_device_properties(&mut device, properties);
    device
}

/// Updates a device model from a property map; returns whether anything changed.
pub fn apply_device_properties(
    device: &mut BatteryDevice,
    properties: &BTreeMap<String, VariantValue>,
) -> bool {
    let before = device.clone();
    if let Some(v) = properties.get("Percentage").and_then(VariantValue::as_f64) {
        device.percentage = v;
    }
    if let Some(v) = properties.get("State").and_then(VariantValue::as_i64) {
        device.state = BatteryState::from_u32(v as u32);
    }
    if let Some(v) = properties.get("Energy").and_then(VariantValue::as_f64) {
        device.energy = v;
    }
    if let Some(v) = properties.get("EnergyFull").and_then(VariantValue::as_f64) {
        device.energy_full = v;
    }
    if let Some(v) = properties.get("EnergyRate").and_then(VariantValue::as_f64) {
        device.energy_rate = v;
    }
    if let Some(v) = properties.get("TimeToEmpty").and_then(VariantValue::as_i64) {
        device.time_to_empty_s = v;
    }
    if let Some(v) = properties.get("TimeToFull").and_then(VariantValue::as_i64) {
        device.time_to_full_s = v;
    }
    if let Some(v) = properties.get("Capacity").and_then(VariantValue::as_f64) {
        device.capacity = v;
    }
    if let Some(v) = properties.get("IsPresent").and_then(VariantValue::as_bool) {
        device.is_present = v;
    }
    if let Some(v) = properties.get("IconName").and_then(VariantValue::as_str) {
        device.icon_name = v.to_string();
    }
    if let Some(v) = properties.get("Model").and_then(VariantValue::as_str) {
        device.model = v.to_string();
    }
    if let Some(v) = properties.get("NativePath").and_then(VariantValue::as_str) {
        device.native_path = v.to_string();
    }
    before != *device
}

/// Events emitted by the UPower watcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UPowerEvent {
    RootChanged,
    DeviceChanged { path: String },
    DeviceAdded { path: String },
    DeviceRemoved { path: String },
    PowerProfilesChanged,
}

/// UPower + PowerProfiles service handle.
#[derive(Clone)]
pub struct UPowerService {
    connection: zbus::Connection,
    state: Arc<Mutex<UPowerState>>,
    power_profiles_endpoint: Arc<Mutex<Option<PowerProfilesEndpoint>>>,
}

impl UPowerService {
    /// Creates a handle around an existing connection. Does not perform I/O or
    /// connect to any bus; call [`Self::refresh`] or [`Self::watch`] to poll.
    pub fn new(connection: zbus::Connection) -> Self {
        Self {
            connection,
            state: Arc::new(Mutex::new(UPowerState::default())),
            power_profiles_endpoint: Arc::new(Mutex::new(None)),
        }
    }

    pub fn connection(&self) -> &zbus::Connection {
        &self.connection
    }

    /// Snapshot of the current pure state.
    pub fn state(&self) -> UPowerState {
        self.state.lock().expect("UPower state lock poisoned").clone()
    }

    pub fn on_battery(&self) -> bool {
        self.state.lock().expect("UPower state lock poisoned").model.on_battery
    }

    pub fn devices(&self) -> Vec<BatteryDevice> {
        self.state
            .lock()
            .expect("UPower state lock poisoned")
            .model
            .devices
            .values()
            .cloned()
            .collect()
    }

    pub fn display_device(&self) -> Option<BatteryDevice> {
        self.state
            .lock()
            .expect("UPower state lock poisoned")
            .model
            .display_device()
            .cloned()
    }

    pub fn power_profiles(&self) -> PowerProfilesState {
        self.state
            .lock()
            .expect("UPower state lock poisoned")
            .power_profiles
            .clone()
    }

    /// Refreshes UPower devices and PowerProfiles state. PowerProfiles is
    /// best-effort: its absence is not an error.
    pub async fn refresh(&self) -> Result<()> {
        self.refresh_upower().await?;
        let _ = self.refresh_power_profiles().await;
        Ok(())
    }

    pub async fn refresh_upower(&self) -> Result<()> {
        let props = properties_proxy(&self.connection, UPOWER_SERVICE, UPOWER_PATH).await?;
        let root_map: HashMap<String, OwnedValue> = props
            .call(
                "GetAll",
                &DynamicTuple((interface_name(UPOWER_ROOT_INTERFACE)?,)),
            )
            .await?;
        let root_variants = owned_map_to_variants(&root_map);
        let paths = match enumerate_devices(&self.connection).await {
            Ok(paths) => Some(paths),
            Err(_) => None,
        };

        let mut device_snapshots = Vec::new();
        if let Some(paths) = &paths {
            for path in paths {
                let path = path.as_str().to_string();
                if let Ok(map) = self.fetch_device_properties(&path).await {
                    device_snapshots.push((path, map));
                }
            }
        }

        {
            let mut state = self.state.lock().expect("UPower state lock poisoned");
            state.apply_root_properties(&root_variants);
            state.model.service_available = true;
            if let Some(paths) = paths {
                let keep: std::collections::BTreeSet<String> =
                    paths.iter().map(|p| p.as_str().to_string()).collect();
                let stale: Vec<String> = state
                    .model
                    .devices
                    .keys()
                    .filter(|path| !keep.contains(*path))
                    .cloned()
                    .collect();
                for path in stale {
                    state.model.remove_device(&path);
                }
            }
            for (path, map) in device_snapshots {
                state.apply_device_properties(&path, &map);
            }
        }
        Ok(())
    }

    async fn fetch_device_properties(
        &self,
        path: &str,
    ) -> Result<BTreeMap<String, VariantValue>> {
        let props = properties_proxy(&self.connection, UPOWER_SERVICE, path).await?;
        let map: HashMap<String, OwnedValue> = props
            .call(
                "GetAll",
                &DynamicTuple((interface_name(UPOWER_DEVICE_INTERFACE)?,)),
            )
            .await?;
        Ok(owned_map_to_variants(&map))
    }

    /// Fetches and applies one device snapshot.
    pub async fn sync_device(&self, path: &str) -> Result<()> {
        let map = self.fetch_device_properties(path).await?;
        let mut state = self.state.lock().expect("UPower state lock poisoned");
        state.apply_device_properties(path, &map);
        Ok(())
    }

    /// Fetches and applies the UPower root property snapshot.
    pub async fn sync_root(&self) -> Result<()> {
        let props = properties_proxy(&self.connection, UPOWER_SERVICE, UPOWER_PATH).await?;
        let map: HashMap<String, OwnedValue> = props
            .call(
                "GetAll",
                &DynamicTuple((interface_name(UPOWER_ROOT_INTERFACE)?,)),
            )
            .await?;
        let mut state = self.state.lock().expect("UPower state lock poisoned");
        state.apply_root_raw_properties(&map);
        state.model.service_available = true;
        Ok(())
    }

    /// Refreshes PowerProfiles; returns `false` when no endpoint is available.
    pub async fn refresh_power_profiles(&self) -> Result<bool> {
        let endpoint = match self.endpoint().await {
            Some(endpoint) => endpoint,
            None => {
                let mut state = self.state.lock().expect("UPower state lock poisoned");
                state.power_profiles.available = false;
                return Ok(false);
            }
        };
        let props = properties_proxy(&self.connection, endpoint.service, endpoint.path).await?;
        let map: HashMap<String, OwnedValue> = props
            .call(
                "GetAll",
                &DynamicTuple((interface_name(endpoint.interface)?,)),
            )
            .await?;
        let mut state = self.state.lock().expect("UPower state lock poisoned");
        state.power_profiles.apply_raw_properties(&map);
        Ok(true)
    }

    async fn endpoint(&self) -> Option<PowerProfilesEndpoint> {
        if let Some(endpoint) = *self
            .power_profiles_endpoint
            .lock()
            .expect("PowerProfiles endpoint lock poisoned")
        {
            return Some(endpoint);
        }
        let endpoint = PowerProfilesEndpoint::detect(&self.connection).await?;
        *self
            .power_profiles_endpoint
            .lock()
            .expect("PowerProfiles endpoint lock poisoned") = Some(endpoint);
        Some(endpoint)
    }

    /// Sets the active PowerProfiles profile.
    pub async fn set_active_profile(&self, profile: PowerProfile) -> Result<()> {
        let profile_str = profile.as_dbus().ok_or_else(|| {
            Error::InvalidArgument(format!("unsupported power profile: {profile:?}"))
        })?;
        let endpoint = self
            .endpoint()
            .await
            .ok_or(Error::PowerProfilesUnavailable)?;
        let props = properties_proxy(&self.connection, endpoint.service, endpoint.path).await?;
        props
            .call_method(
                "Set",
                &DynamicTuple((
                    interface_name(endpoint.interface)?,
                    "ActiveProfile",
                    Value::from(profile_str),
                )),
            )
            .await?;
        let mut state = self.state.lock().expect("UPower state lock poisoned");
        state.power_profiles.active_profile = profile;
        state.power_profiles.available = true;
        Ok(())
    }

    /// Alias matching Quickshell's `PowerProfiles.profile` naming.
    pub async fn set_profile(&self, profile: PowerProfile) -> Result<()> {
        self.set_active_profile(profile).await
    }

    /// Requests an application hold on a power profile (`HoldProfile`).
    pub async fn hold_profile(
        &self,
        application_id: &str,
        reason: &str,
        profile: PowerProfile,
    ) -> Result<u32> {
        let profile_str = profile.as_dbus().ok_or_else(|| {
            Error::InvalidArgument(format!("unsupported power profile: {profile:?}"))
        })?;
        let endpoint = self
            .endpoint()
            .await
            .ok_or(Error::PowerProfilesUnavailable)?;
        let hold: u32 = self
            .connection
            .call_method(
                Some(endpoint.service),
                endpoint.path,
                Some(endpoint.interface),
                "HoldProfile",
                &(application_id, reason, profile_str),
            )
            .await?
            .body()
            .deserialize()?;
        Ok(hold)
    }

    /// Releases a previously requested PowerProfiles hold (`ReleaseProfile`).
    pub async fn release_profile(&self, hold_id: u32) -> Result<()> {
        let endpoint = self
            .endpoint()
            .await
            .ok_or(Error::PowerProfilesUnavailable)?;
        self.connection
            .call_method(
                Some(endpoint.service),
                endpoint.path,
                Some(endpoint.interface),
                "ReleaseProfile",
                &(hold_id,),
            )
            .await?;
        Ok(())
    }

    /// Applies a `PropertiesChanged` payload to pure state (also used directly
    /// by tests).
    pub fn apply_properties_changed(
        &self,
        path: &str,
        interface: &str,
        changed: &BTreeMap<String, VariantValue>,
        _invalidated: &[String],
    ) -> bool {
        let mut state = self.state.lock().expect("UPower state lock poisoned");
        if path == UPOWER_PATH && interface == UPOWER_ROOT_INTERFACE {
            state.apply_root_properties(changed)
        } else if interface == UPOWER_DEVICE_INTERFACE {
            state.apply_device_properties(path, changed)
        } else {
            false
        }
    }

    /// Removes a device from pure state.
    pub fn remove_device(&self, path: &str) -> Option<BatteryDevice> {
        self.state
            .lock()
            .expect("UPower state lock poisoned")
            .model
            .remove_device(path)
    }

    /// Adds a device snapshot from pure state (used by tests/adapters).
    pub fn update_device(&self, device: BatteryDevice) -> bool {
        self.state
            .lock()
            .expect("UPower state lock poisoned")
            .model
            .update_device(device)
    }

    /// Watches UPower and PowerProfiles signals until the connection closes.
    ///
    /// The callback runs on the polling thread/executor and must not block.
    pub async fn watch<F>(&self, mut on_event: F) -> Result<()>
    where
        F: FnMut(&UPowerEvent) + Send,
    {
        let upower_rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .path_namespace(UPOWER_PATH)
            .map_err(|e| Error::InvalidArgument(e.to_string()))?
            .build();
        let pp_rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .path_namespace(POWER_PROFILES_PATH_HADESS)
            .map_err(|e| Error::InvalidArgument(e.to_string()))?
            .build();
        let upower_stream =
            zbus::MessageStream::for_match_rule(upower_rule, &self.connection, None).await?;
        let pp_stream =
            zbus::MessageStream::for_match_rule(pp_rule, &self.connection, None).await?;

        // Initial snapshot after the match rules are registered, so no updates
        // are lost in the gap.
        let initial = self.refresh().await;
        let _ = initial;

        let mut upower_stream = std::pin::pin!(upower_stream);
        let mut pp_stream = std::pin::pin!(pp_stream);
        loop {
            let item = match select(upower_stream.next(), pp_stream.next()).await {
                Either::Left((Some(item), _)) => (true, item),
                Either::Right((Some(item), _)) => (false, item),
                Either::Left((None, _)) | Either::Right((None, _)) => return Ok(()),
            };
            let (from_upower, message) = item;
            let message = message?;
            let events = self.handle_watch_message(&message, from_upower).await;
            for event in &events {
                on_event(event);
            }
        }
    }

    async fn handle_watch_message(
        &self,
        message: &zbus::Message,
        from_upower: bool,
    ) -> Vec<UPowerEvent> {
        let header = message.header();
        let member = header.member().map(|m| m.to_string()).unwrap_or_default();
        let _interface = header.interface().map(|i| i.to_string()).unwrap_or_default();
        let path = header.path().map(|p| p.to_string()).unwrap_or_default();
        let mut events = Vec::new();
        match member.as_str() {
            "PropertiesChanged" => {
                let Ok((iface, changed, _invalidated)) = message.body().deserialize::<(
                    String,
                    HashMap<String, OwnedValue>,
                    Vec<String>,
                )>() else {
                    return events;
                };
                if from_upower && path == UPOWER_PATH && iface == UPOWER_ROOT_INTERFACE {
                    let mut state = self.state.lock().expect("UPower state lock poisoned");
                    if state.apply_root_raw_properties(&changed) {
                        events.push(UPowerEvent::RootChanged);
                    }
                } else if from_upower && iface == UPOWER_DEVICE_INTERFACE {
                    let mut state = self.state.lock().expect("UPower state lock poisoned");
                    if state.apply_device_raw_properties(&path, &changed) {
                        events.push(UPowerEvent::DeviceChanged { path: path.clone() });
                    }
                } else if !from_upower
                    || iface == POWER_PROFILES_INTERFACE
                    || iface == "org.freedesktop.UPower.PowerProfiles"
                {
                    let mut state = self.state.lock().expect("UPower state lock poisoned");
                    if state.power_profiles.apply_raw_properties(&changed) {
                        events.push(UPowerEvent::PowerProfilesChanged);
                    }
                }
            }
            "DeviceAdded" => {
                if let Ok(object_path) = message.body().deserialize::<OwnedObjectPath>() {
                    let path = object_path.as_str().to_string();
                    if let Ok(map) = self.fetch_device_properties(&path).await {
                        let mut state = self.state.lock().expect("UPower state lock poisoned");
                        state.apply_device_properties(&path, &map);
                        events.push(UPowerEvent::DeviceAdded { path });
                    }
                }
            }
            "DeviceRemoved" => {
                if let Ok(object_path) = message.body().deserialize::<OwnedObjectPath>() {
                    let path = object_path.as_str().to_string();
                    let mut state = self.state.lock().expect("UPower state lock poisoned");
                    if state.model.remove_device(&path).is_some() {
                        events.push(UPowerEvent::DeviceRemoved { path });
                    }
                }
            }
            _ => {}
        }
        events
    }

    /// Spawns [`Self::watch`] on the connection's executor, detached.
    pub fn spawn_watch<F>(&self, on_event: F)
    where
        F: FnMut(&UPowerEvent) + Send + 'static,
    {
        let service = self.clone();
        self.connection
            .executor()
            .spawn(
                async move {
                    let _ = service.watch(on_event).await;
                },
                "kani-upower-watch",
            )
            .detach();
    }
}

async fn properties_proxy<'a>(
    connection: &'a zbus::Connection,
    destination: &str,
    path: &str,
) -> Result<zbus::Proxy<'a>> {
    Ok(zbus::proxy::Builder::<zbus::Proxy<'_>>::new(connection)
        .destination(destination.to_string())?
        .path(path.to_string())?
        .interface("org.freedesktop.DBus.Properties")?
        .cache_properties(CacheProperties::No)
        .build()
        .await?)
}

fn interface_name(name: &str) -> Result<InterfaceName<'static>> {
    InterfaceName::try_from(name.to_string())
        .map_err(|err| Error::InvalidName(format!("{name}: {err}")))
}

async fn enumerate_devices(connection: &zbus::Connection) -> Result<Vec<OwnedObjectPath>> {
    let root = zbus::proxy::Builder::<zbus::Proxy<'_>>::new(connection)
        .destination(UPOWER_SERVICE.to_string())?
        .path(UPOWER_PATH.to_string())?
        .interface(UPOWER_ROOT_INTERFACE.to_string())?
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let paths: Vec<OwnedObjectPath> = root
        .call("EnumerateDevices", &DynamicTuple(()))
        .await?;
    Ok(paths)
}

/// Converts a raw device property map from `PropertiesChanged` in tests.
pub fn device_from_owned_properties(
    path: &str,
    properties: &HashMap<String, OwnedValue>,
) -> BatteryDevice {
    let mut device = BatteryDevice::new(path);
    apply_device_properties(&mut device, &owned_map_to_variants(properties));
    device
}

/// Helper to construct a `VariantValue` map from key/value pairs in tests.
pub fn variant_map(pairs: &[(&str, VariantValue)]) -> BTreeMap<String, VariantValue> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect()
}

/// Converts a raw D-Bus value to the pure variant subset.
pub fn raw_to_variant(value: &Value<'_>) -> VariantValue {
    value_to_variant(value)
}

/// Helper used by external adapters to test value extraction.
pub fn extract_f64(value: &Value<'_>) -> Option<f64> {
    value_as_f64(value)
}

/// Helper used by external adapters to test value extraction.
pub fn extract_i64(value: &Value<'_>) -> Option<i64> {
    value_as_i64(value)
}

/// Helper used by external adapters to test value extraction.
pub fn extract_bool(value: &Value<'_>) -> Option<bool> {
    value_as_bool(value)
}

/// Ensures a bus name is valid; mainly useful for endpoint validation.
pub fn validate_bus_name(name: &str) -> bool {
    BusName::try_from(name.to_string()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v_str(s: &str) -> VariantValue {
        VariantValue::String(s.into())
    }

    #[test]
    fn device_property_mapping_covers_all_fields() {
        let device = device_from_properties(
            "/org/freedesktop/UPower/devices/battery_BAT0",
            &variant_map(&[
                ("Percentage", VariantValue::Double(73.5)),
                ("State", VariantValue::UInt(2)),
                ("Energy", VariantValue::Double(42.0)),
                ("EnergyFull", VariantValue::Double(60.0)),
                ("EnergyRate", VariantValue::Double(10.5)),
                ("TimeToEmpty", VariantValue::Int(7200)),
                ("TimeToFull", VariantValue::Int(0)),
                ("Capacity", VariantValue::Double(91.25)),
                ("IsPresent", VariantValue::Bool(true)),
                ("IconName", v_str("battery-good-symbolic")),
                ("Model", v_str("Li-ion")),
                ("NativePath", v_str("BAT0")),
            ]),
        );
        assert_eq!(device.percentage, 73.5);
        assert_eq!(device.state, BatteryState::Discharging);
        assert_eq!(device.energy, 42.0);
        assert_eq!(device.energy_full, 60.0);
        assert_eq!(device.energy_rate, 10.5);
        assert_eq!(device.time_to_empty_s, 7200);
        assert_eq!(device.capacity, 91.25);
        assert!(device.is_present);
        assert_eq!(device.icon_name, "battery-good-symbolic");
        assert_eq!(device.model, "Li-ion");
        assert_eq!(device.native_path, "BAT0");
        assert_eq!(health_percentage(&device), 91.25);
    }

    #[test]
    fn root_and_state_aggregation() {
        let mut state = UPowerState::new();
        assert!(state.apply_root_properties(&variant_map(&[
            ("OnBattery", VariantValue::Bool(true)),
            ("LidIsClosed", VariantValue::Bool(false)),
            (
                "DisplayDevice",
                v_str("/org/freedesktop/UPower/devices/battery_BAT0")
            ),
        ])));
        assert!(state.model.on_battery);
        assert!(!state.model.lid_is_closed);
        assert_eq!(
            state.model.display_device.as_deref(),
            Some("/org/freedesktop/UPower/devices/battery_BAT0")
        );
        state.apply_device_properties(
            "/org/freedesktop/UPower/devices/battery_BAT0",
            &variant_map(&[
                ("Percentage", VariantValue::Double(80.0)),
                ("State", VariantValue::UInt(2)),
                ("Capacity", VariantValue::Double(95.0)),
                ("IsPresent", VariantValue::Bool(true)),
                ("TimeToEmpty", VariantValue::Int(3600)),
            ]),
        );
        assert_eq!(state.model.percentage(), Some(80.0));
        assert!(!state.model.is_charging());
        assert_eq!(state.model.time_remaining_s(), Some(3600));
        assert_eq!(
            state.health_percentage("/org/freedesktop/UPower/devices/battery_BAT0"),
            Some(95.0)
        );
        assert!(state.apply_device_properties(
            "/org/freedesktop/UPower/devices/battery_BAT0",
            &variant_map(&[
                ("State", VariantValue::UInt(1)),
                ("TimeToFull", VariantValue::Int(1800)),
            ]),
        ));
        assert!(state.model.is_charging());
        assert_eq!(state.model.time_remaining_s(), Some(1800));
    }

    #[test]
    fn properties_changed_parsing_through_raw_zvariant_values() {
        let mut map = HashMap::new();
        map.insert("Percentage".into(), OwnedValue::from(50.0_f64));
        map.insert("State".into(), OwnedValue::from(1_u32));
        map.insert("IsPresent".into(), OwnedValue::from(true));
        map.insert("Capacity".into(), OwnedValue::from(88.0_f64));
        let device = device_from_owned_properties("/bat", &map);
        assert_eq!(device.percentage, 50.0);
        assert_eq!(device.state, BatteryState::Charging);
        assert!(device.is_present);
        assert_eq!(device.capacity, 88.0);

        let mut root = HashMap::new();
        root.insert("OnBattery".into(), OwnedValue::from(false));
        root.insert("LidIsClosed".into(), OwnedValue::from(true));
        let mut state = UPowerState::new();
        assert!(state.apply_root_raw_properties(&root));
        assert!(!state.model.on_battery);
        assert!(state.model.lid_is_closed);
    }

    #[test]
    fn power_profiles_state_parses_profile_holds_and_degradation() {
        let mut state = PowerProfilesState::default();
        assert!(state.apply_properties(&variant_map(&[
            ("ActiveProfile", v_str("performance")),
            (
                "Profiles",
                VariantValue::StringList(vec![
                    "power-saver".into(),
                    "balanced".into(),
                    "performance".into(),
                ]),
            ),
            ("PerformanceDegraded", v_str("high-operating-temperature")),
        ])));
        assert_eq!(state.active_profile, PowerProfile::Performance);
        assert!(state.has_performance_profile());
        assert!(state.is_degraded());
        assert_eq!(
            state.degradation_reason.as_deref(),
            Some("high-operating-temperature")
        );

        let mut holds = HashMap::new();
        holds.insert(
            "ActiveProfile".into(),
            OwnedValue::from(zbus::zvariant::Str::from("balanced")),
        );
        holds.insert(
            "DegradationReason".into(),
            OwnedValue::from(zbus::zvariant::Str::from("")),
        );
        // Build an `aa{sv}` holds array through zvariant structures.
        let mut hold = HashMap::new();
        hold.insert("application_id".to_string(), OwnedValue::from(zbus::zvariant::Str::from("org.example.Game")));
        hold.insert("profile".to_string(), OwnedValue::from(zbus::zvariant::Str::from("performance")));
        hold.insert("reason".to_string(), OwnedValue::from(zbus::zvariant::Str::from("gaming")));
        let holds_value = Value::from(vec![hold.clone()]);
        holds.insert(
            "Holds".into(),
            OwnedValue::try_from(holds_value).expect("owned holds value"),
        );
        assert!(state.apply_raw_properties(&holds));
        assert_eq!(state.active_profile, PowerProfile::Balanced);
        assert!(!state.is_degraded());
        assert_eq!(state.holds.len(), 1);
        assert_eq!(state.holds[0].application_id, "org.example.Game");
        assert_eq!(state.holds[0].profile, PowerProfile::Performance);
        assert_eq!(state.holds[0].reason, "gaming");
    }

    #[test]
    fn profile_round_trips_dbus_names() {
        for profile in [
            PowerProfile::Performance,
            PowerProfile::Balanced,
            PowerProfile::PowerSaver,
            PowerProfile::Unknown,
        ] {
            if let Some(name) = profile.as_dbus() {
                assert_eq!(PowerProfile::parse(name), profile);
            }
        }
        assert_eq!(PowerProfile::parse("bogus"), PowerProfile::Unknown);
        assert_eq!(PowerProfile::Unknown.as_dbus(), None);
        assert!(validate_bus_name("net.hadess.PowerProfiles"));
        assert!(!validate_bus_name("not a bus name"));
    }
}
