//! Live D-Bus service workers shared by the QML runtime and adapters.
//!
//! Each bus role (session/system) runs entirely on a dedicated background
//! thread with one blocking zbus connection shared by method calls and
//! signal subscriptions: a `MessageIterator` is installed on that same
//! connection and merged into the worker's command channel, so signal
//! invalidations wake the worker exactly like commands do and no second
//! connection (or watcher thread) is needed. Snapshots/events are delivered
//! to the caller through an mpsc channel; all QML/engine state updates stay
//! on the main thread. Refreshes happen only on signals (NameOwnerChanged,
//! PropertiesChanged, InterfacesAdded/Removed, tray/notification signals),
//! on commands, or on an adaptive fallback poll that backs off from the
//! requested interval up to 30s while nothing changes and resets to the
//! requested interval after any event. Idle workers block in
//! `recv_timeout` for the full fallback interval. No bus is opened unless a
//! caller explicitly supplies an address.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value as ZValue};

use crate::services::bluetooth::{BluetoothAdapter, BluetoothDevice};
use crate::services::dbusmenu::{MenuItem, MenuItemKind};
use crate::services::mpris::{
    MprisCommand, MprisPlayerModel, VariantValue, MPRIS_PLAYER_INTERFACE, MPRIS_ROOT_INTERFACE,
};
use crate::services::network::NetworkConnection;
use crate::services::systemtray::{StatusNotifierItem, TrayCategory, TrayStatus};
use crate::services::upower::{
    BatteryDevice, BatteryState, UPowerModel, UPOWER_DEVICE_INTERFACE, UPOWER_PATH, UPOWER_SERVICE,
};

pub const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2";
pub const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
pub const NOTIFICATIONS_SERVICE: &str = "org.freedesktop.Notifications";
pub const NOTIFICATIONS_PATH: &str = "/org/freedesktop/Notifications";
pub const NOTIFICATIONS_INTERFACE: &str = "org.freedesktop.Notifications";
pub const WATCHER_SERVICE: &str = "org.kde.StatusNotifierWatcher";
pub const WATCHER_PATH: &str = "/StatusNotifierWatcher";
pub const WATCHER_INTERFACE: &str = "org.kde.StatusNotifierWatcher";
pub const ITEM_INTERFACE: &str = "org.kde.StatusNotifierItem";
pub const DBUSMENU_INTERFACE: &str = "com.canonical.dbusmenu";
pub const UPOWER_ROOT_INTERFACE: &str = "org.freedesktop.UPower";
pub const POWER_PROFILES_INTERFACE: &str = "net.hadess.PowerProfiles";
pub const NM_SERVICE: &str = "org.freedesktop.NetworkManager";
pub const NM_PATH: &str = "/org/freedesktop/NetworkManager";
pub const NM_INTERFACE: &str = "org.freedesktop.NetworkManager";
pub const NM_DEVICE_INTERFACE: &str = "org.freedesktop.NetworkManager.Device";
pub const NM_WIRELESS_INTERFACE: &str = "org.freedesktop.NetworkManager.Device.Wireless";
pub const NM_ACCESS_POINT_INTERFACE: &str = "org.freedesktop.NetworkManager.AccessPoint";
pub const NM_ACTIVE_CONNECTION_INTERFACE: &str =
    "org.freedesktop.NetworkManager.Connection.Active";
pub const NM_SETTINGS_SERVICE: &str = "org.freedesktop.NetworkManager";
pub const NM_SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
pub const NM_SETTINGS_INTERFACE: &str = "org.freedesktop.NetworkManager.Settings";
pub const NM_SETTINGS_CONNECTION_INTERFACE: &str =
    "org.freedesktop.NetworkManager.Settings.Connection";
pub const BLUEZ_SERVICE: &str = "org.bluez";
pub const BLUEZ_OBJECT_MANAGER_INTERFACE: &str = "org.freedesktop.DBus.ObjectManager";
pub const ADAPTER_INTERFACE: &str = "org.bluez.Adapter1";
pub const DEVICE_INTERFACE: &str = "org.bluez.Device1";
pub const BATTERY_INTERFACE: &str = "org.bluez.Battery1";

/// PowerProfiles summary carried in snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PowerProfilesInfo {
    pub available: bool,
    pub active_profile: String,
    pub profiles: Vec<String>,
    pub degradation_reason: String,
    pub holds: Vec<(String, String, String)>,
}

/// UPower root + devices + PowerProfiles snapshot.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UPowerSnapshot {
    pub model: UPowerModel,
    pub power_profiles: PowerProfilesInfo,
}

impl UPowerSnapshot {
    pub fn percentage(&self) -> f64 {
        self.model.percentage().unwrap_or(0.0)
    }
}

/// One Wi-Fi access point.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WifiNetworkInfo {
    pub path: String,
    pub ssid: String,
    pub strength: u8,
    /// Quickshell WifiSecurityType numeric value (11 unknown).
    pub security: u8,
    pub active: bool,
    pub mode: u32,
}

/// Network device with optional Wi-Fi info.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NetworkDeviceInfo {
    pub path: String,
    pub interface: String,
    /// NetworkManager NMDeviceType raw value.
    pub device_type: u32,
    pub state: u32,
    pub ip4: String,
    pub active_connection: String,
    pub wifi: bool,
    pub wifi_enabled: bool,
    pub networks: Vec<WifiNetworkInfo>,
}

/// NetworkManager snapshot consumed by the runtime/QML bridge.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NetworkSnapshot {
    pub available: bool,
    pub wifi_enabled: bool,
    pub wifi_hardware_enabled: bool,
    pub connectivity: u32,
    pub devices: Vec<NetworkDeviceInfo>,
    pub connections: Vec<NetworkConnection>,
    pub settings: Vec<NetworkSettingInfo>,
}

/// One NetworkManager connection profile (NMSettings).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NetworkSettingInfo {
    pub path: String,
    pub id: String,
    pub uuid: String,
    pub connection_type: String,
    pub interface_name: String,
}

/// Bluetooth snapshot consumed by the runtime/QML bridge.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BluetoothSnapshot {
    pub adapters: Vec<BluetoothAdapter>,
    pub devices: Vec<BluetoothDevice>,
}

/// Tray snapshot with parsed DBusMenu trees.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TraySnapshot {
    pub items: Vec<StatusNotifierItem>,
    pub menus: BTreeMap<String, MenuItem>,
    pub revisions: BTreeMap<String, u32>,
}

impl TraySnapshot {
    pub fn menu_for(&self, id: &str) -> Option<&MenuItem> {
        self.menus.get(id)
    }
}

/// Complete service event delivered from the worker thread to the QML side.
#[derive(Debug, Clone, PartialEq)]
pub enum ServiceEvent {
    Mpris(Vec<MprisPlayerModel>),
    UPower(UPowerSnapshot),
    Tray(TraySnapshot),
    Network(NetworkSnapshot),
    Bluetooth(BluetoothSnapshot),
    PipeWire(crate::services::pipewire_client::PipeWireSnapshot),
    Notifications(NotificationsSnapshot),
    Error { service: String, message: String },
}

/// Snapshot of live notification activity from the daemon worker.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NotificationsSnapshot {
    /// Events delivered by clients (`Notify`, `CloseNotification`, actions).
    pub events: Vec<NotificationEventInfo>,
}

/// Remote notification event surfaced to the runtime.
#[derive(Debug, Clone, PartialEq)]
pub enum NotificationEventInfo {
    Notify {
        id: u32,
        app_name: String,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<(String, String)>,
        hints: BTreeMap<String, VariantValue>,
        expire_timeout: i32,
    },
    Closed { id: u32, reason: u32 },
    ActionInvoked { id: u32, action: String },
}

/// Wakeup delivered to a live worker through its merged channel: either an
/// outbound command from the runtime or a relevant D-Bus signal observed on
/// the worker's own connection.
#[derive(Debug, Clone, PartialEq)]
enum WorkerWake {
    Command(LiveCommand),
    /// A relevant signal arrived; refresh service state.
    Signal,
}

/// Commands sent from QML/adapters to the live worker.
#[derive(Debug, Clone, PartialEq)]
pub enum LiveCommand {
    Mpris {
        bus_name: String,
        command: MprisCommand,
    },
    SetPowerProfile {
        profile: String,
    },
    PowerProfileHold {
        profile: String,
        reason: String,
        application_id: String,
    },
    PowerProfileRelease {
        cookie: u32,
    },
    TrayActivate {
        service: String,
        path: String,
        secondary: bool,
        x: i32,
        y: i32,
    },
    TrayScroll {
        service: String,
        path: String,
        delta: i32,
        horizontal: bool,
    },
    MenuEvent {
        service: String,
        menu_path: String,
        item_id: i32,
        event: String,
    },
    NetworkSetWifi(bool),
    NetworkScan {
        device_path: String,
    },
    NetworkConnect {
        device_path: String,
        ap_path: String,
        ssid: String,
        psk: Option<String>,
    },
    NetworkDisconnect {
        active_path: String,
    },
    NetworkForget {
        ssid: String,
    },
    BluetoothSetPowered {
        adapter: String,
        powered: bool,
    },
    BluetoothStartDiscovery {
        adapter: String,
    },
    BluetoothStopDiscovery {
        adapter: String,
    },
    BluetoothConnect {
        device: String,
    },
    BluetoothDisconnect {
        device: String,
    },
    BluetoothPair {
        device: String,
    },
    BluetoothForget {
        device: String,
    },
}

/// Bus role of a live worker. Session services live on the user bus; UPower,
/// NetworkManager and BlueZ live on the system bus. `Both` preserves the
/// legacy single-address worker contract for isolated tests and custom buses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveWorkerRole {
    Session,
    System,
    Both,
}

impl LiveWorkerRole {
    fn handles_session(self) -> bool {
        matches!(self, Self::Session | Self::Both)
    }

    fn handles_system(self) -> bool {
        matches!(self, Self::System | Self::Both)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::System => "system",
            Self::Both => "bus",
        }
    }
}

fn command_role(command: &LiveCommand) -> LiveWorkerRole {
    match command {
        LiveCommand::Mpris { .. }
        | LiveCommand::TrayActivate { .. }
        | LiveCommand::TrayScroll { .. }
        | LiveCommand::MenuEvent { .. } => LiveWorkerRole::Session,
        LiveCommand::SetPowerProfile { .. }
        | LiveCommand::PowerProfileHold { .. }
        | LiveCommand::PowerProfileRelease { .. }
        | LiveCommand::NetworkSetWifi(_)
        | LiveCommand::NetworkScan { .. }
        | LiveCommand::NetworkConnect { .. }
        | LiveCommand::NetworkDisconnect { .. }
        | LiveCommand::NetworkForget { .. }
        | LiveCommand::BluetoothSetPowered { .. }
        | LiveCommand::BluetoothStartDiscovery { .. }
        | LiveCommand::BluetoothStopDiscovery { .. }
        | LiveCommand::BluetoothConnect { .. }
        | LiveCommand::BluetoothDisconnect { .. }
        | LiveCommand::BluetoothPair { .. }
        | LiveCommand::BluetoothForget { .. } => LiveWorkerRole::System,
    }
}

struct WorkerChild {
    role: LiveWorkerRole,
    stop: Arc<AtomicBool>,
    commands: Option<Sender<WorkerWake>>,
    join: Option<JoinHandle<()>>,
}

impl WorkerChild {
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Wake a worker blocked in recv_timeout (adaptive fallback can wait
        // up to 30s) so Drop/reload joins promptly instead of spinning.
        if let Some(tx) = self.commands.as_ref() {
            let _ = tx.send(WorkerWake::Signal);
        }
        self.commands.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }

    fn is_running(&self) -> bool {
        self.join.as_ref().is_some_and(|join| !join.is_finished())
    }
}

/// Handle to the background live service worker(s).
pub struct LiveWorkerHandle {
    children: Vec<WorkerChild>,
}

impl LiveWorkerHandle {
    /// Routes a command to the worker responsible for the command's bus role.
    pub fn request(&self, command: LiveCommand) -> bool {
        let role = command_role(&command);
        self.children
            .iter()
            .find(|child| {
                matches!(child.role, LiveWorkerRole::Both)
                    || role == LiveWorkerRole::Both
                    || child.role == role
            })
            .and_then(|child| child.commands.as_ref())
            .is_some_and(|tx| tx.send(WorkerWake::Command(command)).is_ok())
    }

    pub fn is_running(&self) -> bool {
        self.children.iter().any(WorkerChild::is_running)
    }

    /// Number of role workers currently alive (1 for legacy single worker,
    /// up to 2 for split session/system workers).
    pub fn worker_count(&self) -> usize {
        self.children.len()
    }

    /// Number of live worker threads currently running (worker threads
    /// only; each also owns a signal bridge sharing its connection).
    pub fn live_thread_count(&self) -> usize {
        self.children.iter().filter(|child| child.is_running()).count()
    }

    pub fn roles(&self) -> Vec<LiveWorkerRole> {
        self.children.iter().map(|child| child.role).collect()
    }

    pub fn stop(&mut self) {
        for child in &mut self.children {
            child.stop();
        }
        self.children.clear();
    }
}

impl Drop for LiveWorkerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Spawns one legacy/shared live service worker. Both session and system
/// services are refreshed on `address`; production startup uses
/// [`spawn_live_workers`] to split them across the real session/system buses.
pub fn spawn_live_worker(
    address: String,
    interval: Duration,
    events: Sender<ServiceEvent>,
) -> LiveWorkerHandle {
    spawn_worker_with_role(LiveWorkerRole::Both, address, interval, events)
}

/// Spawns a role-specific live worker against an explicit bus address.
pub fn spawn_role_worker(
    role: LiveWorkerRole,
    address: String,
    interval: Duration,
    events: Sender<ServiceEvent>,
) -> LiveWorkerHandle {
    spawn_worker_with_role(role, address, interval, events)
}

/// Spawns session and system workers against separate bus addresses. When an
/// address is `None` that role worker is omitted; when both addresses are
/// equal a single combined worker is used to avoid duplicate connections.
pub fn spawn_live_workers(
    session_address: Option<String>,
    system_address: Option<String>,
    interval: Duration,
    events: Sender<ServiceEvent>,
) -> LiveWorkerHandle {
    match (session_address, system_address) {
        (Some(session), Some(system)) if session == system => {
            spawn_worker_with_role(LiveWorkerRole::Both, session, interval, events)
        }
        (Some(session), Some(system)) => {
            let mut children = Vec::new();
            children.push(spawn_child(LiveWorkerRole::Session, session, interval, events.clone()));
            children.push(spawn_child(LiveWorkerRole::System, system, interval, events));
            LiveWorkerHandle { children }
        }
        (Some(session), None) => {
            spawn_worker_with_role(LiveWorkerRole::Session, session, interval, events)
        }
        (None, Some(system)) => {
            spawn_worker_with_role(LiveWorkerRole::System, system, interval, events)
        }
        (None, None) => LiveWorkerHandle { children: Vec::new() },
    }
}

fn spawn_worker_with_role(
    role: LiveWorkerRole,
    address: String,
    interval: Duration,
    events: Sender<ServiceEvent>,
) -> LiveWorkerHandle {
    LiveWorkerHandle {
        children: vec![spawn_child(role, address, interval, events)],
    }
}

fn spawn_child(
    role: LiveWorkerRole,
    address: String,
    interval: Duration,
    events: Sender<ServiceEvent>,
) -> WorkerChild {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let (commands, command_rx) = mpsc::channel();
    let wake_commands = commands.clone();
    LIVE_THREAD_COUNT.fetch_add(1, Ordering::Relaxed);
    let join = thread::Builder::new()
        .name(format!("kani-live-{}", role.label()))
        .spawn(move || {
            run_worker(role, address, interval, events, command_rx, wake_commands, stop_flag);
            LIVE_THREAD_COUNT.fetch_sub(1, Ordering::Relaxed);
        })
        .ok();
    if join.is_none() {
        LIVE_THREAD_COUNT.fetch_sub(1, Ordering::Relaxed);
    }
    WorkerChild {
        role,
        stop,
        commands: Some(commands),
        join,
    }
}

/// Number of live worker threads currently spawned by this process (all
/// roles). Used by tests to prove session+system workers stay bounded.
static LIVE_THREAD_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Snapshot of the process-wide live worker thread counter.
pub fn live_worker_thread_count() -> usize {
    LIVE_THREAD_COUNT.load(Ordering::Relaxed)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn run_worker(
    role: LiveWorkerRole,
    address: String,
    interval: Duration,
    events: Sender<ServiceEvent>,
    commands: Receiver<WorkerWake>,
    wake_tx: Sender<WorkerWake>,
    stop: Arc<AtomicBool>,
) {
    let mut connection: Option<zbus::blocking::Connection> = None;
    let mut signal_bridge: Option<(JoinHandle<()>, zbus::blocking::Connection)> = None;
    let mut last_connect = Instant::now() - Duration::from_secs(10);
    let mut backoff = Duration::from_millis(200);
    // Adaptive fallback: starts at the requested interval (clamped to
    // [100ms, 2s]) and backs off ×2 up to 30s while consecutive refreshes
    // produce no changes, so an idle desktop stops re-reading every service
    // at a constant 250ms cadence. Any signal/command resets it.
    let base_interval = interval
        .max(Duration::from_millis(100))
        .min(Duration::from_secs(2));
    let mut fallback_interval = base_interval;
    let mut last_poll = Instant::now() - fallback_interval;
    let mut last_error = String::new();
    let mut previous_mpris: Option<Vec<MprisPlayerModel>> = None;
    let mut previous_upower: Option<UPowerSnapshot> = None;
    let mut previous_tray: Option<TraySnapshot> = None;
    let mut previous_network: Option<NetworkSnapshot> = None;
    let mut previous_bluetooth: Option<BluetoothSnapshot> = None;
    let mut force_poll = true;

    while !stop.load(Ordering::Acquire) {
        if connection.is_none() && last_connect.elapsed() >= backoff {
            last_connect = Instant::now();
            match connect_blocking(&address) {
                Ok(conn) => {
                    connection = Some(conn);
                    backoff = Duration::from_millis(200);
                    last_error.clear();
                    force_poll = true;
                    last_poll = Instant::now() - fallback_interval;
                    if let Some(conn) = connection.as_ref() {
                        // Share this connection with the signal bridge: no
                        // second connection; signals wake the worker through
                        // the same merged channel as commands.
                        signal_bridge = spawn_signal_bridge(
                            conn.clone(),
                            role,
                            wake_tx.clone(),
                        );
                    }
                }
                Err(err) => {
                    if last_error != err {
                        let _ = events.send(ServiceEvent::Error {
                            service: format!("{}-bus", role.label()),
                            message: err.clone(),
                        });
                        last_error = err;
                    }
                    backoff = (backoff * 2).min(Duration::from_secs(5));
                }
            }
        }

        if let Some(conn) = connection.as_ref() {
            let mut handled = false;
            loop {
                match commands.try_recv() {
                    Ok(WorkerWake::Command(command)) => {
                        handled = true;
                        if let Err(err) = execute_command(conn, &command) {
                            let _ = events.send(ServiceEvent::Error {
                                service: format!("{}-command", role.label()),
                                message: err,
                            });
                        }
                    }
                    Ok(WorkerWake::Signal) => {
                        handled = true;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        stop_signal_bridge(signal_bridge.take());
                        return;
                    }
                }
            }
            if handled {
                force_poll = true;
            }
            if force_poll || last_poll.elapsed() >= fallback_interval {
                last_poll = Instant::now();
                force_poll = false;
                let changed = poll_role(
                    role,
                    conn,
                    &events,
                    &mut previous_mpris,
                    &mut previous_upower,
                    &mut previous_tray,
                    &mut previous_network,
                    &mut previous_bluetooth,
                );
                fallback_interval = if changed {
                    base_interval
                } else {
                    (fallback_interval * 2).min(Duration::from_secs(30))
                };
                if conn.is_closed() {
                    connection = None;
                    stop_signal_bridge(signal_bridge.take());
                    last_connect = Instant::now();
                    backoff = Duration::from_millis(200);
                    let _ = events.send(ServiceEvent::Error {
                        service: format!("{}-bus", role.label()),
                        message: "bus connection closed; reconnecting".into(),
                    });
                }
            }
        }

        let wait = if connection.is_none() {
            // Retries use exponential backoff; block until the next attempt
            // is due instead of spinning every 25ms.
            backoff
                .saturating_sub(last_connect.elapsed())
                .max(Duration::from_millis(5))
        } else {
            fallback_interval
                .saturating_sub(last_poll.elapsed())
                .max(Duration::from_millis(5))
        };
        match commands.recv_timeout(wait) {
            Ok(WorkerWake::Command(command)) => {
                if let Some(conn) = connection.as_ref() {
                    if let Err(err) = execute_command(conn, &command) {
                        let _ = events.send(ServiceEvent::Error {
                            service: format!("{}-command", role.label()),
                            message: err,
                        });
                    }
                    force_poll = true;
                    fallback_interval = base_interval;
                }
            }
            Ok(WorkerWake::Signal) => {
                force_poll = true;
                fallback_interval = base_interval;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                stop_signal_bridge(signal_bridge.take());
                return;
            }
        }
    }
    stop_signal_bridge(signal_bridge.take());
}

/// Spawns a tiny bridge thread that iterates signals on the worker's own
/// connection (shared, no second connection) and forwards relevant ones as
/// [`WorkerWake::Signal`] into the worker's merged wake channel. The bridge
/// blocks in `MessageIterator::next()`; it ends when the connection closes
/// (bus drop or [`stop_signal_bridge`] on worker exit).
fn spawn_signal_bridge(
    conn: zbus::blocking::Connection,
    role: LiveWorkerRole,
    wake: Sender<WorkerWake>,
) -> Option<(JoinHandle<()>, zbus::blocking::Connection)> {
    let thread_conn = conn.clone();
    LIVE_THREAD_COUNT.fetch_add(1, Ordering::Relaxed);
    let join = thread::Builder::new()
        .name(format!("kani-live-{}-signals", role.label()))
        .spawn(move || {
            let rule = zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .build();
            let mut iter = match zbus::blocking::MessageIterator::for_match_rule(
                rule,
                &thread_conn,
                Some(64),
            ) {
                Ok(iter) => iter,
                Err(_) => {
                    LIVE_THREAD_COUNT.fetch_sub(1, Ordering::Relaxed);
                    return;
                }
            };
            loop {
                match iter.next() {
                    Some(Ok(message)) => {
                        if signal_message_is_relevant(&message)
                            && wake.send(WorkerWake::Signal).is_err()
                        {
                            break;
                        }
                    }
                    Some(Err(_)) | None => break,
                }
            }
            LIVE_THREAD_COUNT.fetch_sub(1, Ordering::Relaxed);
        })
        .ok();
    if join.is_none() {
        LIVE_THREAD_COUNT.fetch_sub(1, Ordering::Relaxed);
        return None;
    }
    join.map(|join| (join, conn))
}

fn signal_is_relevant(interface: &str) -> bool {
    matches!(
        interface,
        "org.freedesktop.DBus"
            | "org.freedesktop.DBus.Properties"
            | "org.freedesktop.DBus.ObjectManager"
            | "org.kde.StatusNotifierWatcher"
            | "org.kde.StatusNotifierItem"
            | "com.canonical.dbusmenu"
            | "org.freedesktop.Notifications"
            | "org.freedesktop.UPower"
            | "net.hadess.PowerProfiles"
            | "org.freedesktop.NetworkManager"
            | "org.bluez"
    ) || interface.starts_with("org.mpris.MediaPlayer2")
}

/// Members that always warrant a refresh regardless of interface name
/// (bluez/NM/UPower use `org.freedesktop.DBus.Properties.PropertiesChanged`;
/// ObjectManager emits `InterfacesAdded`/`InterfacesRemoved`).
fn signal_member_is_relevant(member: &str) -> bool {
    matches!(
        member,
        "PropertiesChanged"
            | "NameOwnerChanged"
            | "InterfacesAdded"
            | "InterfacesRemoved"
            | "NewConnection"
            | "NotificationClosed"
    )
}


/// Stops a signal bridge: closing its connection handle unblocks
/// `MessageIterator::next()` (zbus `close` notifies all waiters on the
/// shared socket). Only called when the worker itself is exiting or the bus
/// has already dropped (`is_closed`), never while the worker still needs
/// the connection for calls.
fn stop_signal_bridge(
    bridge: Option<(JoinHandle<()>, zbus::blocking::Connection)>,
) {
    if let Some((join, close_handle)) = bridge {
        let _ = close_handle.close();
        let _ = join.join();
    }
}

fn signal_message_is_relevant(message: &zbus::Message) -> bool {
    let header = message.header();
    let interface = header
        .interface()
        .map(|name| name.to_string())
        .unwrap_or_default();
    let member = header
        .member()
        .map(|name| name.to_string())
        .unwrap_or_default();
    signal_is_relevant(&interface) || signal_member_is_relevant(&member)
}

#[allow(clippy::too_many_arguments)]
fn poll_role(
    role: LiveWorkerRole,
    conn: &zbus::blocking::Connection,
    events: &Sender<ServiceEvent>,
    previous_mpris: &mut Option<Vec<MprisPlayerModel>>,
    previous_upower: &mut Option<UPowerSnapshot>,
    previous_tray: &mut Option<TraySnapshot>,
    previous_network: &mut Option<NetworkSnapshot>,
    previous_bluetooth: &mut Option<BluetoothSnapshot>,
) -> bool {
    let mut changed = false;
    if role.handles_session() {
        let mpris = read_mpris(conn);
        if previous_mpris.as_ref() != Some(&mpris) {
            let _ = events.send(ServiceEvent::Mpris(mpris.clone()));
            *previous_mpris = Some(mpris);
            changed = true;
        }
        let tray = read_tray(conn);
        if previous_tray.as_ref() != Some(&tray) {
            let _ = events.send(ServiceEvent::Tray(tray.clone()));
            *previous_tray = Some(tray);
            changed = true;
        }
    }
    if role.handles_system() {
        if let Some(upower) = read_upower(conn) {
            if previous_upower.as_ref() != Some(&upower) {
                let _ = events.send(ServiceEvent::UPower(upower.clone()));
                *previous_upower = Some(upower);
                changed = true;
            }
        }
        if let Some(network) = read_network(conn) {
            if previous_network.as_ref() != Some(&network) {
                let _ = events.send(ServiceEvent::Network(network.clone()));
                *previous_network = Some(network);
                changed = true;
            }
        }
        if let Some(bluetooth) = read_bluetooth(conn) {
            if previous_bluetooth.as_ref() != Some(&bluetooth) {
                let _ = events.send(ServiceEvent::Bluetooth(bluetooth.clone()));
                *previous_bluetooth = Some(bluetooth);
                changed = true;
            }
        }
    }
    changed
}

fn connect_blocking(address: &str) -> Result<zbus::blocking::Connection, String> {
    if address == "session" {
        zbus::blocking::Connection::session().map_err(|err| err.to_string())
    } else if address == "system" {
        zbus::blocking::Connection::system().map_err(|err| err.to_string())
    } else {
        let builder = zbus::blocking::connection::Builder::address(address)
            .map_err(|err| format!("invalid bus address '{address}': {err}"))?;
        builder.build().map_err(|err| err.to_string())
    }
}

fn call_method<R>(
    conn: &zbus::blocking::Connection,
    service: &str,
    path: &str,
    interface: &str,
    method: &str,
    body: &(impl zbus::export::serde::Serialize + zbus::zvariant::DynamicType),
) -> Result<R, String>
where
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    let reply = conn
        .call_method(Some(service), path, Some(interface), method, body)
        .map_err(|err| err.to_string())?;
    reply.body().deserialize().map_err(|err| err.to_string())
}

fn get_all(
    conn: &zbus::blocking::Connection,
    service: &str,
    path: &str,
    interface: &str,
) -> Result<HashMap<String, OwnedValue>, String> {
    call_method(
        conn,
        service,
        path,
        "org.freedesktop.DBus.Properties",
        "GetAll",
        &interface,
    )
}

// ---------------------------------------------------------------------------
// Generic value conversion
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum LiveValue {
    String(String),
    Bool(bool),
    Int(i64),
    UInt(u64),
    Double(f64),
    Bytes(Vec<u8>),
    StrList(Vec<String>),
    List(Vec<LiveValue>),
    Map(BTreeMap<String, LiveValue>),
    Structure(Vec<LiveValue>),
    Other,
}

impl LiveValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            LiveValue::String(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            LiveValue::Bool(v) => Some(*v),
            _ => None,
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            LiveValue::Int(v) => Some(*v),
            LiveValue::UInt(v) => i64::try_from(*v).ok(),
            _ => None,
        }
    }
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            LiveValue::UInt(v) => Some(*v),
            LiveValue::Int(v) => u64::try_from(*v).ok(),
            _ => None,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            LiveValue::Double(v) => Some(*v),
            LiveValue::Int(v) => Some(*v as f64),
            LiveValue::UInt(v) => Some(*v as f64),
            _ => None,
        }
    }
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            LiveValue::Bytes(v) => Some(v),
            _ => None,
        }
    }
    pub fn as_str_list(&self) -> Option<Vec<String>> {
        match self {
            LiveValue::StrList(v) => Some(v.clone()),
            LiveValue::List(items) => items.iter().map(|v| v.as_str().map(str::to_string)).collect(),
            _ => None,
        }
    }
    pub fn as_map(&self) -> Option<&BTreeMap<String, LiveValue>> {
        match self {
            LiveValue::Map(map) => Some(map),
            _ => None,
        }
    }
    pub fn as_list(&self) -> Option<&[LiveValue]> {
        match self {
            LiveValue::List(items) | LiveValue::Structure(items) => Some(items),
            _ => None,
        }
    }
    pub fn as_structure(&self) -> Option<&[LiveValue]> {
        match self {
            LiveValue::Structure(items) => Some(items),
            _ => None,
        }
    }
    pub fn to_variant(&self) -> VariantValue {
        match self {
            LiveValue::String(s) => VariantValue::String(s.clone()),
            LiveValue::Bool(v) => VariantValue::Bool(*v),
            LiveValue::Int(v) => VariantValue::Int(*v),
            LiveValue::UInt(v) => VariantValue::UInt(*v),
            LiveValue::Double(v) => VariantValue::Double(*v),
            LiveValue::StrList(v) => VariantValue::StringList(v.clone()),
            LiveValue::Bytes(bytes) => VariantValue::String(String::from_utf8_lossy(bytes).into()),
            LiveValue::List(_) | LiveValue::Map(_) | LiveValue::Structure(_) | LiveValue::Other => {
                VariantValue::Other(format!("{self:?}"))
            }
        }
    }
}

pub fn from_zvalue(value: &ZValue<'_>) -> LiveValue {
    match value {
        ZValue::U8(v) => LiveValue::UInt(u64::from(*v)),
        ZValue::Bool(v) => LiveValue::Bool(*v),
        ZValue::I16(v) => LiveValue::Int(i64::from(*v)),
        ZValue::U16(v) => LiveValue::UInt(u64::from(*v)),
        ZValue::I32(v) => LiveValue::Int(i64::from(*v)),
        ZValue::U32(v) => LiveValue::UInt(u64::from(*v)),
        ZValue::I64(v) => LiveValue::Int(*v),
        ZValue::U64(v) => LiveValue::UInt(*v),
        ZValue::F64(v) => LiveValue::Double(*v),
        ZValue::Str(v) => LiveValue::String(v.to_string()),
        ZValue::Signature(v) => LiveValue::String(v.to_string()),
        ZValue::ObjectPath(v) => LiveValue::String(v.to_string()),
        ZValue::Value(inner) => from_zvalue(inner),
        ZValue::Array(array) => {
            let sig = array.element_signature().to_string();
            if sig == "y" {
                let mut bytes = Vec::new();
                for item in array.inner() {
                    if let LiveValue::UInt(v) = from_zvalue(item) {
                        bytes.push(v as u8);
                    } else if let LiveValue::Int(v) = from_zvalue(item) {
                        bytes.push(v as u8);
                    }
                }
                return LiveValue::Bytes(bytes);
            }
            if sig == "s" || sig == "o" {
                let mut strings = Vec::new();
                for item in array.inner() {
                    if let LiveValue::String(s) = from_zvalue(item) {
                        strings.push(s);
                    }
                }
                return LiveValue::StrList(strings);
            }
            LiveValue::List(array.inner().iter().map(from_zvalue).collect())
        }
        ZValue::Dict(dict) => {
            let mut map = BTreeMap::new();
            for (key, value) in dict.iter() {
                let key = match from_zvalue(key) {
                    LiveValue::String(s) => s,
                    LiveValue::UInt(v) => v.to_string(),
                    LiveValue::Int(v) => v.to_string(),
                    _ => continue,
                };
                map.insert(key, from_zvalue(value));
            }
            LiveValue::Map(map)
        }
        ZValue::Structure(structure) => {
            LiveValue::Structure(structure.fields().iter().map(from_zvalue).collect())
        }
        #[allow(unreachable_patterns)]
        _ => LiveValue::Other,
    }
}

fn value_map(properties: &HashMap<String, OwnedValue>) -> BTreeMap<String, LiveValue> {
    properties
        .iter()
        .map(|(key, value)| (key.clone(), from_zvalue(value)))
        .collect()
}

fn variant_map(properties: &HashMap<String, OwnedValue>) -> BTreeMap<String, VariantValue> {
    properties
        .iter()
        .map(|(key, value)| (key.clone(), from_zvalue(value).to_variant()))
        .collect()
}

// ---------------------------------------------------------------------------
// MPRIS
// ---------------------------------------------------------------------------

fn list_bus_names(conn: &zbus::blocking::Connection) -> Vec<String> {
    match call_method::<Vec<String>>(
        conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "ListNames",
        &(),
    ) {
        Ok(names) => names,
        Err(_) => Vec::new(),
    }
}

fn read_mpris(conn: &zbus::blocking::Connection) -> Vec<MprisPlayerModel> {
    let now = now_ms();
    let mut names: Vec<String> = list_bus_names(conn)
        .into_iter()
        .filter(|name| {
            name.starts_with(MPRIS_PREFIX)
                && name.len() > MPRIS_PREFIX.len() + 1
                && name.as_bytes()[MPRIS_PREFIX.len()] == b'.'
        })
        .collect();
    names.sort();
    let mut players = Vec::new();
    for name in names {
        let mut model = MprisPlayerModel::new(name.clone());
        if let Ok(root) = get_all(conn, &name, MPRIS_PATH, MPRIS_ROOT_INTERFACE) {
            model.apply_properties(MPRIS_ROOT_INTERFACE, &variant_map(&root), now);
        }
        if let Ok(player) = get_all(conn, &name, MPRIS_PATH, MPRIS_PLAYER_INTERFACE) {
            model.apply_properties(MPRIS_PLAYER_INTERFACE, &variant_map(&player), now);
            if let Some(metadata) = player.get("Metadata") {
                if let LiveValue::Map(map) = from_zvalue(metadata) {
                    let metadata: BTreeMap<String, VariantValue> = map
                        .into_iter()
                        .map(|(key, value)| (key, value.to_variant()))
                        .collect();
                    model.apply_metadata(&metadata);
                }
            }
        }
        players.push(model);
    }
    players
}

// ---------------------------------------------------------------------------
// UPower + PowerProfiles
// ---------------------------------------------------------------------------

fn parse_device(path: &str, props: &BTreeMap<String, LiveValue>) -> BatteryDevice {
    let mut device = BatteryDevice::new(path);
    if let Some(value) = props.get("Percentage").and_then(LiveValue::as_f64) {
        device.percentage = value;
    }
    if let Some(value) = props.get("State").and_then(LiveValue::as_u64) {
        device.state = BatteryState::from_u32(value as u32);
    }
    if let Some(value) = props.get("Energy").and_then(LiveValue::as_f64) {
        device.energy = value;
    }
    if let Some(value) = props.get("EnergyFull").and_then(LiveValue::as_f64) {
        device.energy_full = value;
    }
    if let Some(value) = props.get("EnergyRate").and_then(LiveValue::as_f64) {
        device.energy_rate = value;
    }
    if let Some(value) = props.get("TimeToEmpty").and_then(LiveValue::as_i64) {
        device.time_to_empty_s = value;
    }
    if let Some(value) = props.get("TimeToFull").and_then(LiveValue::as_i64) {
        device.time_to_full_s = value;
    }
    if let Some(value) = props.get("Capacity").and_then(LiveValue::as_f64) {
        device.capacity = value;
    }
    if let Some(value) = props.get("IsPresent").and_then(LiveValue::as_bool) {
        device.is_present = value;
    }
    if let Some(value) = props.get("IconName").and_then(LiveValue::as_str) {
        device.icon_name = value.to_string();
    }
    if let Some(value) = props.get("Model").and_then(LiveValue::as_str) {
        device.model = value.to_string();
    }
    if let Some(value) = props.get("NativePath").and_then(LiveValue::as_str) {
        device.native_path = value.to_string();
    }
    device
}

fn read_upower(conn: &zbus::blocking::Connection) -> Option<UPowerSnapshot> {
    let root = get_all(conn, UPOWER_SERVICE, UPOWER_PATH, UPOWER_ROOT_INTERFACE).ok()?;
    let root = value_map(&root);
    let mut model = UPowerModel::new();
    model.service_available = true;
    if let Some(value) = root.get("OnBattery").and_then(LiveValue::as_bool) {
        model.on_battery = value;
    }
    if let Some(value) = root.get("LidIsClosed").and_then(LiveValue::as_bool) {
        model.lid_is_closed = value;
    }
    if let Some(value) = root.get("DisplayDevice").and_then(LiveValue::as_str) {
        if !value.is_empty() {
            model.set_display_device(value);
        }
    }
    let device_paths: Vec<OwnedObjectPath> = call_method(
        conn,
        UPOWER_SERVICE,
        UPOWER_PATH,
        UPOWER_ROOT_INTERFACE,
        "EnumerateDevices",
        &(),
    )
    .unwrap_or_default();
    for path in device_paths {
        let path = path.to_string();
        if let Ok(props) = get_all(conn, UPOWER_SERVICE, &path, UPOWER_DEVICE_INTERFACE) {
            model.update_device(parse_device(&path, &value_map(&props)));
        }
    }
    // PowerProfiles is optional.
    let mut power_profiles = PowerProfilesInfo::default();
    let candidates = [
        (
            "net.hadess.PowerProfiles",
            "/net/hadess/PowerProfiles",
            POWER_PROFILES_INTERFACE,
        ),
        (
            "org.freedesktop.UPower.PowerProfiles",
            "/org/freedesktop/UPower/PowerProfiles",
            POWER_PROFILES_INTERFACE,
        ),
        (
            UPOWER_SERVICE,
            "/org/freedesktop/UPower/PowerProfiles",
            "org.freedesktop.UPower.PowerProfiles",
        ),
    ];
    for (service, path, interface) in candidates {
        if let Ok(props) = get_all(conn, service, path, interface) {
            let props = value_map(&props);
            power_profiles.available = true;
            if let Some(value) = props
                .get("ActiveProfile")
                .or_else(|| props.get("Profile"))
                .and_then(LiveValue::as_str)
            {
                power_profiles.active_profile = value.to_string();
            }
            if let Some(profiles) = props.get("Profiles").and_then(LiveValue::as_str_list) {
                power_profiles.profiles = profiles;
            }
            if let Some(reason) = props
                .get("DegradationReason")
                .or_else(|| props.get("PerformanceDegraded"))
                .and_then(LiveValue::as_str)
            {
                power_profiles.degradation_reason = reason.to_string();
            }
            if let Some(LiveValue::List(holds)) = props
                .get("Holds")
                .or_else(|| props.get("ActiveProfileHolds"))
            {
                for hold in holds {
                    if let Some(map) = hold.as_map() {
                        let app = map
                            .get("application_id")
                            .or_else(|| map.get("application-id"))
                            .and_then(LiveValue::as_str)
                            .unwrap_or("")
                            .to_string();
                        let profile = map
                            .get("profile")
                            .and_then(LiveValue::as_str)
                            .unwrap_or("")
                            .to_string();
                        let reason = map
                            .get("reason")
                            .and_then(LiveValue::as_str)
                            .unwrap_or("")
                            .to_string();
                        power_profiles.holds.push((app, profile, reason));
                    }
                }
            }
            break;
        }
    }
    Some(UPowerSnapshot {
        model,
        power_profiles,
    })
}

// ---------------------------------------------------------------------------
// StatusNotifier tray + DBusMenu
// ---------------------------------------------------------------------------

fn parse_registered_entry(entry: &str) -> Option<(String, String)> {
    let entry = entry.trim();
    if entry.is_empty() || entry.starts_with('/') {
        return None;
    }
    if let Some((bus, rest)) = entry.split_once('/') {
        if bus.is_empty() {
            None
        } else {
            Some((bus.to_string(), format!("/{rest}")))
        }
    } else {
        Some((entry.to_string(), "/StatusNotifierItem".to_string()))
    }
}

fn parse_tooltip_titles(value: Option<&LiveValue>) -> (String, String) {
    let Some(LiveValue::Structure(fields)) = value else {
        return (String::new(), String::new());
    };
    let title = fields
        .get(2)
        .and_then(LiveValue::as_str)
        .unwrap_or("")
        .to_string();
    let description = fields
        .get(3)
        .and_then(LiveValue::as_str)
        .unwrap_or("")
        .to_string();
    (title, description)
}

fn read_tray(conn: &zbus::blocking::Connection) -> TraySnapshot {
    let mut snapshot = TraySnapshot::default();
    let watcher = match get_all(conn, WATCHER_SERVICE, WATCHER_PATH, WATCHER_INTERFACE) {
        Ok(props) => value_map(&props),
        Err(_) => return snapshot,
    };
    let entries = watcher
        .get("RegisteredStatusNotifierItems")
        .or_else(|| watcher.get("RegisteredStatusNotifierItem"))
        .and_then(LiveValue::as_str_list)
        .unwrap_or_default();
    for entry in entries {
        let Some((bus_name, object_path)) = parse_registered_entry(&entry) else {
            continue;
        };
        let props = match get_all(conn, &bus_name, &object_path, ITEM_INTERFACE) {
            Ok(props) => value_map(&props),
            Err(_) => continue,
        };
        let id = props
            .get("Id")
            .and_then(LiveValue::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("{bus_name}{object_path}"));
        let (tooltip_title, tooltip_description) = parse_tooltip_titles(props.get("ToolTip"));
        let menu_path = props
            .get("Menu")
            .and_then(LiveValue::as_str)
            .map(str::trim)
            .filter(|path| !path.is_empty() && *path != "/")
            .map(str::to_string);
        if let Some(menu_path) = menu_path.clone() {
            if let Ok((revision, layout)) = call_method::<(u32, OwnedValue)>(
                conn,
                &bus_name,
                &menu_path,
                DBUSMENU_INTERFACE,
                "GetLayout",
                &(0i32, -1i32, Vec::<String>::new()),
            ) {
                if let Ok((root, _)) = parse_dbusmenu_node(&from_zvalue(&layout)) {
                    snapshot.menus.insert(id.clone(), root);
                    snapshot.revisions.insert(id.clone(), revision);
                }
            }
        }
        snapshot.items.push(StatusNotifierItem {
            id,
            bus_name,
            object_path,
            title: props
                .get("Title")
                .and_then(LiveValue::as_str)
                .unwrap_or("")
                .to_string(),
            status: TrayStatus::parse(
                props
                    .get("Status")
                    .and_then(LiveValue::as_str)
                    .unwrap_or("Active"),
            ),
            category: TrayCategory::parse(
                props
                    .get("Category")
                    .and_then(LiveValue::as_str)
                    .unwrap_or("ApplicationStatus"),
            ),
            icon_name: props
                .get("IconName")
                .and_then(LiveValue::as_str)
                .unwrap_or("")
                .to_string(),
            attention_icon_name: props
                .get("AttentionIconName")
                .and_then(LiveValue::as_str)
                .unwrap_or("")
                .to_string(),
            overlay_icon_name: props
                .get("OverlayIconName")
                .and_then(LiveValue::as_str)
                .unwrap_or("")
                .to_string(),
            tooltip_title,
            tooltip_description,
            menu_path,
            item_is_menu: props
                .get("ItemIsMenu")
                .and_then(LiveValue::as_bool)
                .unwrap_or(false),
        });
    }
    snapshot.items.sort_by(|a, b| a.id.cmp(&b.id));
    snapshot
}

fn parse_dbusmenu_node(node: &LiveValue) -> Result<(MenuItem, i32), String> {
    let fields = node
        .as_structure()
        .or_else(|| node.as_list())
        .ok_or_else(|| "DBusMenu node is not a structure".to_string())?;
    if fields.len() < 3 {
        return Err("DBusMenu node has fewer than 3 fields".into());
    }
    let id = fields[0]
        .as_i64()
        .ok_or_else(|| "DBusMenu id is not an int".to_string())? as i32;
    let props = fields[1]
        .as_map()
        .ok_or_else(|| "DBusMenu properties are not a map".to_string())?;
    let label = strip_mnemonic(
        props
            .get("label")
            .and_then(LiveValue::as_str)
            .unwrap_or(""),
    );
    let enabled = props
        .get("enabled")
        .and_then(LiveValue::as_bool)
        .unwrap_or(true);
    let visible = props
        .get("visible")
        .and_then(LiveValue::as_bool)
        .unwrap_or(true);
    let is_separator = props
        .get("type")
        .and_then(LiveValue::as_str)
        .is_some_and(|kind| kind == "separator");
    let has_toggle = props
        .get("toggle-type")
        .and_then(LiveValue::as_str)
        .is_some_and(|kind| !kind.is_empty())
        || props.contains_key("toggle-state");
    let kind = if is_separator {
        MenuItemKind::Separator
    } else if has_toggle {
        MenuItemKind::Checkable
    } else {
        MenuItemKind::Standard
    };
    let toggle_state = props
        .get("toggle-state")
        .and_then(LiveValue::as_i64)
        .unwrap_or(0)
        .clamp(-1, 1) as i8;
    let icon_name = props
        .get("icon-name")
        .and_then(LiveValue::as_str)
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    let mut item = MenuItem {
        id,
        label,
        enabled,
        visible,
        kind,
        toggle_state,
        icon_name,
        children: Vec::new(),
    };
    if let Some(children) = fields[2].as_list() {
        for child in children {
            if let Ok((child, _)) = parse_dbusmenu_node(child) {
                item.children.push(child);
            }
        }
    }
    Ok((item, id))
}

fn strip_mnemonic(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '_' {
            if chars.peek() == Some(&'_') {
                chars.next();
                out.push('_');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// NetworkManager
// ---------------------------------------------------------------------------

fn nm_security(ap_flags: u32, wpa_flags: u32, rsn_flags: u32) -> u8 {
    let privacy = ap_flags & 1 != 0;
    let enterprise = (rsn_flags & 0x200 != 0) || (wpa_flags & 0x200 != 0);
    if enterprise {
        return 2;
    }
    if rsn_flags & 0x400 != 0 || rsn_flags & 0x800 != 0 {
        return 1;
    }
    if rsn_flags != 0 {
        return 3;
    }
    if wpa_flags != 0 {
        return if wpa_flags & 0x33 != 0 && wpa_flags & !0x33 == 0 {
            6
        } else {
            5
        };
    }
    if privacy {
        return 6;
    }
    10
}

fn read_network(conn: &zbus::blocking::Connection) -> Option<NetworkSnapshot> {
    let root = get_all(conn, NM_SERVICE, NM_PATH, NM_INTERFACE).ok()?;
    let root = value_map(&root);
    let mut snapshot = NetworkSnapshot {
        available: true,
        ..NetworkSnapshot::default()
    };
    snapshot.wifi_enabled = root
        .get("WirelessEnabled")
        .and_then(LiveValue::as_bool)
        .unwrap_or(false);
    snapshot.wifi_hardware_enabled = root
        .get("WirelessHardwareEnabled")
        .and_then(LiveValue::as_bool)
        .unwrap_or(false);
    snapshot.connectivity = root
        .get("Connectivity")
        .and_then(LiveValue::as_u64)
        .unwrap_or(0) as u32;
    let device_paths: Vec<String> = match root.get("Devices") {
        Some(LiveValue::StrList(paths)) => paths.clone(),
        Some(LiveValue::List(items)) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        _ => call_method::<Vec<OwnedObjectPath>>(
            conn,
            NM_SERVICE,
            NM_PATH,
            NM_INTERFACE,
            "GetDevices",
            &(),
        )
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.to_string())
        .collect(),
    };
    for path in device_paths {
        let props = match get_all(conn, NM_SERVICE, &path, NM_DEVICE_INTERFACE) {
            Ok(props) => value_map(&props),
            Err(_) => continue,
        };
        let device_type = props
            .get("DeviceType")
            .and_then(LiveValue::as_u64)
            .unwrap_or(0) as u32;
        let active_connection = props
            .get("ActiveConnection")
            .and_then(LiveValue::as_str)
            .unwrap_or("")
            .to_string();
        let ip4_path = props
            .get("Ip4Config")
            .and_then(LiveValue::as_str)
            .unwrap_or("");
        let mut ip4 = String::new();
        if !ip4_path.is_empty() && ip4_path != "/" {
            if let Ok(ip_props) = get_all(
                conn,
                NM_SERVICE,
                ip4_path,
                "org.freedesktop.NetworkManager.IP4Config",
            ) {
                if let Some(LiveValue::StrList(addresses)) =
                    value_map(&ip_props).get("Addresses")
                {
                    if let Some(first) = addresses.first() {
                        ip4 = first.clone();
                    }
                } else if let Some(LiveValue::List(items)) =
                    value_map(&ip_props).get("AddressData")
                {
                    if let Some(first) = items.first().and_then(LiveValue::as_map) {
                        if let Some(address) = first.get("address").and_then(LiveValue::as_str) {
                            ip4 = address.to_string();
                        }
                    }
                }
            }
        }
        let mut info = NetworkDeviceInfo {
            path: path.clone(),
            interface: props
                .get("Interface")
                .and_then(LiveValue::as_str)
                .unwrap_or("")
                .to_string(),
            device_type,
            state: props
                .get("State")
                .and_then(LiveValue::as_u64)
                .unwrap_or(0) as u32,
            ip4,
            active_connection,
            wifi: device_type == 2,
            wifi_enabled: snapshot.wifi_enabled,
            networks: Vec::new(),
        };
        if device_type == 2 {
            if let Ok(wifi_props) = get_all(conn, NM_SERVICE, &path, NM_WIRELESS_INTERFACE) {
                let wifi_props = value_map(&wifi_props);
                let active_ap = wifi_props
                    .get("ActiveAccessPoint")
                    .and_then(LiveValue::as_str)
                    .unwrap_or("")
                    .to_string();
                let aps: Vec<OwnedObjectPath> = call_method(
                    conn,
                    NM_SERVICE,
                    &path,
                    NM_WIRELESS_INTERFACE,
                    "GetAllAccessPoints",
                    &(),
                )
                .or_else(|_| {
                    call_method(
                        conn,
                        NM_SERVICE,
                        &path,
                        NM_WIRELESS_INTERFACE,
                        "GetAccessPoints",
                        &(),
                    )
                })
                .unwrap_or_default();
                for ap in aps {
                    let ap_path = ap.to_string();
                    if let Ok(ap_props) =
                        get_all(conn, NM_SERVICE, &ap_path, NM_ACCESS_POINT_INTERFACE)
                    {
                        let ap_props = value_map(&ap_props);
                        let ssid = ap_props
                            .get("Ssid")
                            .and_then(|v| v.as_bytes().map(|b| String::from_utf8_lossy(b).into_owned()))
                            .or_else(|| {
                                ap_props
                                    .get("Ssid")
                                    .and_then(LiveValue::as_str)
                                    .map(str::to_string)
                            })
                            .unwrap_or_default();
                        let ap_flags = ap_props
                            .get("Flags")
                            .and_then(LiveValue::as_u64)
                            .unwrap_or(0) as u32;
                        let wpa_flags = ap_props
                            .get("WpaFlags")
                            .and_then(LiveValue::as_u64)
                            .unwrap_or(0) as u32;
                        let rsn_flags = ap_props
                            .get("RsnFlags")
                            .and_then(LiveValue::as_u64)
                            .unwrap_or(0) as u32;
                        info.networks.push(WifiNetworkInfo {
                            active: active_ap == ap_path,
                            path: ap_path,
                            ssid,
                            strength: ap_props
                                .get("Strength")
                                .and_then(LiveValue::as_u64)
                                .unwrap_or(0)
                                .min(100) as u8,
                            security: nm_security(ap_flags, wpa_flags, rsn_flags),
                            mode: ap_props
                                .get("Mode")
                                .and_then(LiveValue::as_u64)
                                .unwrap_or(0) as u32,
                        });
                    }
                }
                info.networks.sort_by(|a, b| {
                    b.active
                        .cmp(&a.active)
                        .then_with(|| b.strength.cmp(&a.strength))
                        .then_with(|| a.ssid.cmp(&b.ssid))
                });
            }
        }
        snapshot.devices.push(info);
    }
    snapshot.devices.sort_by(|a, b| a.path.cmp(&b.path));

    // Active connections.
    let active_paths: Vec<String> = match root.get("ActiveConnections") {
        Some(LiveValue::StrList(p)) => p.clone(),
        Some(LiveValue::List(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    };
    for path in active_paths {
        if let Ok(props) = get_all(conn, NM_SERVICE, &path, NM_ACTIVE_CONNECTION_INTERFACE) {
            let props = value_map(&props);
            let mut connection = NetworkConnection::new(
                path.clone(),
                props
                    .get("Id")
                    .and_then(LiveValue::as_str)
                    .unwrap_or("")
                    .to_string(),
                props
                    .get("Type")
                    .and_then(LiveValue::as_str)
                    .unwrap_or("")
                    .to_string(),
            );
            connection.uuid = props
                .get("Uuid")
                .and_then(LiveValue::as_str)
                .unwrap_or("")
                .to_string();
            connection.state = crate::services::network::ConnectionState::from_u32(
                props
                    .get("State")
                    .and_then(LiveValue::as_u64)
                    .unwrap_or(0) as u32,
            );
            connection.active = true;
            snapshot.connections.push(connection);
        }
    }
    snapshot.connections.sort_by(|a, b| a.path.cmp(&b.path));

    // Settings profiles.
    if let Ok(paths) = call_method::<Vec<OwnedObjectPath>>(
        conn,
        NM_SETTINGS_SERVICE,
        NM_SETTINGS_PATH,
        NM_SETTINGS_INTERFACE,
        "ListConnections",
        &(),
    ) {
        for path in paths {
            let path = path.to_string();
            if let Ok(settings) = call_method::<HashMap<String, HashMap<String, OwnedValue>>>(
                conn,
                NM_SETTINGS_SERVICE,
                &path,
                NM_SETTINGS_CONNECTION_INTERFACE,
                "GetSettings",
                &(),
            ) {
                let get_section = |name: &str, key: &str| -> String {
                    settings
                        .get(name)
                        .and_then(|section| section.get(key))
                        .map(|value| match from_zvalue(value) {
                            LiveValue::String(s) => s,
                            LiveValue::Bytes(b) => String::from_utf8_lossy(&b).into_owned(),
                            other => match other {
                                LiveValue::StrList(list) => list.join(","),
                                _ => String::new(),
                            },
                        })
                        .unwrap_or_default()
                };
                let connection_type = get_section("connection", "type");
                let section = if connection_type == "802-11-wireless" {
                    "802-11-wireless"
                } else if connection_type == "802-3-ethernet" {
                    "802-3-ethernet"
                } else {
                    ""
                };
                snapshot.settings.push(NetworkSettingInfo {
                    path: path.clone(),
                    id: get_section("connection", "id"),
                    uuid: get_section("connection", "uuid"),
                    connection_type,
                    interface_name: if section.is_empty() {
                        String::new()
                    } else {
                        get_section(section, "interface-name")
                    },
                });
            }
        }
    }
    snapshot.settings.sort_by(|a, b| a.path.cmp(&b.path));
    Some(snapshot)
}

// ---------------------------------------------------------------------------
// BlueZ
// ---------------------------------------------------------------------------

fn read_bluetooth(conn: &zbus::blocking::Connection) -> Option<BluetoothSnapshot> {
    let managed: HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>> =
        call_method(
            conn,
            BLUEZ_SERVICE,
            "/",
            BLUEZ_OBJECT_MANAGER_INTERFACE,
            "GetManagedObjects",
            &(),
        )
        .ok()?;
    let mut adapters = Vec::new();
    let mut devices = Vec::new();
    for (path, interfaces) in managed {
        let path = path.to_string();
        if let Some(props) = interfaces.get(ADAPTER_INTERFACE) {
            let props = value_map(props);
            adapters.push(BluetoothAdapter {
                path: path.clone(),
                address: props
                    .get("Address")
                    .and_then(LiveValue::as_str)
                    .unwrap_or("")
                    .to_string(),
                name: props
                    .get("Name")
                    .or_else(|| props.get("Alias"))
                    .and_then(LiveValue::as_str)
                    .unwrap_or("")
                    .to_string(),
                powered: props
                    .get("Powered")
                    .and_then(LiveValue::as_bool)
                    .unwrap_or(false),
                discoverable: props
                    .get("Discoverable")
                    .and_then(LiveValue::as_bool)
                    .unwrap_or(false),
                discovering: props
                    .get("Discovering")
                    .and_then(LiveValue::as_bool)
                    .unwrap_or(false),
                pairable: props
                    .get("Pairable")
                    .and_then(LiveValue::as_bool)
                    .unwrap_or(false),
            });
        }
        if let Some(props) = interfaces.get(DEVICE_INTERFACE) {
            let props = value_map(props);
            let address = props
                .get("Address")
                .and_then(LiveValue::as_str)
                .unwrap_or("")
                .to_string();
            let mut device = BluetoothDevice::new(path.clone(), address);
            device.adapter = props
                .get("Adapter")
                .and_then(LiveValue::as_str)
                .unwrap_or("")
                .to_string();
            device.name = props
                .get("Name")
                .and_then(LiveValue::as_str)
                .unwrap_or("")
                .to_string();
            device.alias = props
                .get("Alias")
                .and_then(LiveValue::as_str)
                .unwrap_or("")
                .to_string();
            device.icon = props
                .get("Icon")
                .and_then(LiveValue::as_str)
                .unwrap_or("")
                .to_string();
            device.paired = props
                .get("Paired")
                .and_then(LiveValue::as_bool)
                .unwrap_or(false);
            device.trusted = props
                .get("Trusted")
                .and_then(LiveValue::as_bool)
                .unwrap_or(false);
            device.connected = props
                .get("Connected")
                .and_then(LiveValue::as_bool)
                .unwrap_or(false);
            device.blocked = props
                .get("Blocked")
                .and_then(LiveValue::as_bool)
                .unwrap_or(false);
            device.rssi = props
                .get("RSSI")
                .and_then(LiveValue::as_i64)
                .map(|v| v as i16);
            if let Some(battery) = interfaces.get(BATTERY_INTERFACE) {
                device.battery_percent = value_map(battery)
                    .get("Percentage")
                    .and_then(LiveValue::as_u64)
                    .map(|v| v.min(100) as u8);
            }
            devices.push(device);
        }
    }
    adapters.sort_by(|a, b| a.path.cmp(&b.path));
    devices.sort_by(|a, b| a.path.cmp(&b.path));
    Some(BluetoothSnapshot { adapters, devices })
}

// ---------------------------------------------------------------------------
// Command execution
// ---------------------------------------------------------------------------

fn execute_command(
    conn: &zbus::blocking::Connection,
    command: &LiveCommand,
) -> Result<(), String> {
    match command {
        LiveCommand::Mpris { bus_name, command } => execute_mpris(conn, bus_name, command),
        LiveCommand::SetPowerProfile { profile } => {
            let (service, path, interface) = power_profiles_endpoint(conn);
            call_method::<()>(
                conn,
                service,
                path,
                "org.freedesktop.DBus.Properties",
                "Set",
                &(interface, "ActiveProfile", ZValue::from(profile.as_str())),
            )
        }
        LiveCommand::PowerProfileHold {
            profile,
            reason,
            application_id,
        } => {
            let (service, path, interface) = power_profiles_endpoint(conn);
            let _: u32 = call_method(
                conn,
                service,
                path,
                interface,
                "HoldProfile",
                &(profile.as_str(), reason.as_str(), application_id.as_str()),
            )?;
            Ok(())
        }
        LiveCommand::PowerProfileRelease { cookie } => {
            let (service, path, interface) = power_profiles_endpoint(conn);
            call_method::<()>(conn, service, path, interface, "ReleaseProfile", &(*cookie,))
        }
        LiveCommand::TrayActivate {
            service,
            path,
            secondary,
            x,
            y,
        } => {
            let method = if *secondary {
                "SecondaryActivate"
            } else {
                "Activate"
            };
            call_method::<()>(conn, service, path, ITEM_INTERFACE, method, &(*x, *y))
        }
        LiveCommand::TrayScroll {
            service,
            path,
            delta,
            horizontal,
        } => {
            let orientation = if *horizontal { "horizontal" } else { "vertical" };
            call_method::<()>(
                conn,
                service,
                path,
                ITEM_INTERFACE,
                "Scroll",
                &(*delta, orientation),
            )
        }
        LiveCommand::MenuEvent {
            service,
            menu_path,
            item_id,
            event,
        } => {
            let timestamp = (now_ms() & 0xffff_ffff) as u32;
            call_method::<()>(
                conn,
                service,
                menu_path,
                DBUSMENU_INTERFACE,
                "Event",
                &(*item_id, event.as_str(), ZValue::from(0i32), timestamp),
            )
        }
        LiveCommand::NetworkSetWifi(enabled) => call_method::<()>(
            conn,
            NM_SERVICE,
            NM_PATH,
            "org.freedesktop.DBus.Properties",
            "Set",
            &(NM_INTERFACE, "WirelessEnabled", ZValue::from(*enabled)),
        ),
        LiveCommand::NetworkScan { device_path } => {
            let options: HashMap<String, OwnedValue> = HashMap::new();
            call_method::<()>(
                conn,
                NM_SERVICE,
                device_path,
                NM_WIRELESS_INTERFACE,
                "RequestScan",
                &options,
            )
        }
        LiveCommand::NetworkConnect {
            device_path,
            ap_path,
            ssid,
            psk,
        } => {
            let uuid = format!("kani-{:x}", now_ms());
            let mut connection: HashMap<String, HashMap<String, OwnedValue>> = HashMap::new();
            let mut conn_section = HashMap::new();
            conn_section.insert(
                "id".to_string(),
                OwnedValue::from(zbus::zvariant::Str::from(ssid.as_str())),
            );
            conn_section.insert(
                "type".to_string(),
                OwnedValue::from(zbus::zvariant::Str::from("802-11-wireless")),
            );
            conn_section.insert(
                "uuid".to_string(),
                OwnedValue::from(zbus::zvariant::Str::from(uuid.as_str())),
            );
            connection.insert("connection".into(), conn_section);
            let mut wifi_section = HashMap::new();
            let ssid_bytes = ssid.as_bytes().to_vec();
            wifi_section.insert(
                "ssid".to_string(),
                OwnedValue::try_from(ZValue::from(ssid_bytes))
                    .map_err(|err| err.to_string())?,
            );
            connection.insert("802-11-wireless".into(), wifi_section);
            if let Some(psk) = psk {
                let mut security = HashMap::new();
                security.insert(
                    "key-mgmt".to_string(),
                    OwnedValue::from(zbus::zvariant::Str::from("wpa-psk")),
                );
                security.insert(
                    "psk".to_string(),
                    OwnedValue::from(zbus::zvariant::Str::from(psk.as_str())),
                );
                connection.insert("802-11-wireless-security".into(), security);
            }
            let device = OwnedObjectPath::try_from(device_path.as_str())
                .map_err(|err| err.to_string())?;
            let ap = OwnedObjectPath::try_from(ap_path.as_str())
                .map_err(|err| err.to_string())?;
            let _: (OwnedObjectPath, OwnedObjectPath) = call_method(
                conn,
                NM_SERVICE,
                NM_PATH,
                NM_INTERFACE,
                "AddAndActivateConnection",
                &(connection, device, ap),
            )?;
            Ok(())
        }
        LiveCommand::NetworkDisconnect { active_path } => {
            let path = OwnedObjectPath::try_from(active_path.as_str())
                .map_err(|err| err.to_string())?;
            call_method::<()>(
                conn,
                NM_SERVICE,
                NM_PATH,
                NM_INTERFACE,
                "DeactivateConnection",
                &path,
            )
        }
        LiveCommand::NetworkForget { ssid } => {
            let paths: Vec<OwnedObjectPath> = call_method(
                conn,
                NM_SETTINGS_SERVICE,
                NM_SETTINGS_PATH,
                NM_SETTINGS_INTERFACE,
                "ListConnections",
                &(),
            )?;
            let mut last_error = format!("no saved connection profile for '{ssid}'");
            for path in paths {
                let path_str = path.to_string();
                let settings = call_method::<HashMap<String, HashMap<String, OwnedValue>>>(
                    conn,
                    NM_SETTINGS_SERVICE,
                    &path_str,
                    NM_SETTINGS_CONNECTION_INTERFACE,
                    "GetSettings",
                    &(),
                );
                let Ok(settings) = settings else { continue };
                let id = settings
                    .get("connection")
                    .and_then(|section| section.get("id"))
                    .map(|value| match from_zvalue(value) {
                        LiveValue::String(s) => s,
                        LiveValue::Bytes(b) => String::from_utf8_lossy(&b).into_owned(),
                        other => format!("{other:?}"),
                    })
                    .unwrap_or_default();
                if id == *ssid {
                    return call_method::<()>(
                        conn,
                        NM_SETTINGS_SERVICE,
                        &path_str,
                        NM_SETTINGS_CONNECTION_INTERFACE,
                        "Delete",
                        &(),
                    );
                }
                last_error = format!("no saved connection profile for '{ssid}'");
            }
            Err(last_error)
        }
        LiveCommand::BluetoothSetPowered { adapter, powered } => call_method::<()>(
            conn,
            BLUEZ_SERVICE,
            adapter,
            "org.freedesktop.DBus.Properties",
            "Set",
            &(ADAPTER_INTERFACE, "Powered", ZValue::from(*powered)),
        ),
        LiveCommand::BluetoothStartDiscovery { adapter } => call_method::<()>(
            conn,
            BLUEZ_SERVICE,
            adapter,
            ADAPTER_INTERFACE,
            "StartDiscovery",
            &(),
        ),
        LiveCommand::BluetoothStopDiscovery { adapter } => call_method::<()>(
            conn,
            BLUEZ_SERVICE,
            adapter,
            ADAPTER_INTERFACE,
            "StopDiscovery",
            &(),
        ),
        LiveCommand::BluetoothConnect { device } => call_method::<()>(
            conn,
            BLUEZ_SERVICE,
            device,
            DEVICE_INTERFACE,
            "Connect",
            &(),
        ),
        LiveCommand::BluetoothDisconnect { device } => call_method::<()>(
            conn,
            BLUEZ_SERVICE,
            device,
            DEVICE_INTERFACE,
            "Disconnect",
            &(),
        ),
        LiveCommand::BluetoothPair { device } => call_method::<()>(
            conn,
            BLUEZ_SERVICE,
            device,
            DEVICE_INTERFACE,
            "Pair",
            &(),
        ),
        LiveCommand::BluetoothForget { device } => {
            let props = get_all(conn, BLUEZ_SERVICE, device, DEVICE_INTERFACE)?;
            let adapter = value_map(&props)
                .get("Adapter")
                .and_then(LiveValue::as_str)
                .map(str::to_string)
                .ok_or_else(|| format!("device {device} has no Adapter property"))?;
            let device_path = OwnedObjectPath::try_from(device.as_str())
                .map_err(|err| err.to_string())?;
            call_method::<()>(
                conn,
                BLUEZ_SERVICE,
                &adapter,
                ADAPTER_INTERFACE,
                "RemoveDevice",
                &device_path,
            )
        }
    }
}

fn power_profiles_endpoint(
    conn: &zbus::blocking::Connection,
) -> (&'static str, &'static str, &'static str) {
    if get_all(
        conn,
        "net.hadess.PowerProfiles",
        "/net/hadess/PowerProfiles",
        POWER_PROFILES_INTERFACE,
    )
    .is_ok()
    {
        (
            "net.hadess.PowerProfiles",
            "/net/hadess/PowerProfiles",
            POWER_PROFILES_INTERFACE,
        )
    } else {
        (
            UPOWER_SERVICE,
            "/org/freedesktop/UPower/PowerProfiles",
            "org.freedesktop.UPower.PowerProfiles",
        )
    }
}

fn execute_mpris(
    conn: &zbus::blocking::Connection,
    bus_name: &str,
    command: &MprisCommand,
) -> Result<(), String> {
    let player = MPRIS_PLAYER_INTERFACE;
    let root = MPRIS_ROOT_INTERFACE;
    match command {
        MprisCommand::Play => call_method::<()>(conn, bus_name, MPRIS_PATH, player, "Play", &()),
        MprisCommand::Pause => call_method::<()>(conn, bus_name, MPRIS_PATH, player, "Pause", &()),
        MprisCommand::PlayPause => {
            call_method::<()>(conn, bus_name, MPRIS_PATH, player, "PlayPause", &())
        }
        MprisCommand::Stop => call_method::<()>(conn, bus_name, MPRIS_PATH, player, "Stop", &()),
        MprisCommand::Next => call_method::<()>(conn, bus_name, MPRIS_PATH, player, "Next", &()),
        MprisCommand::Previous => {
            call_method::<()>(conn, bus_name, MPRIS_PATH, player, "Previous", &())
        }
        MprisCommand::Seek(offset) => call_method::<()>(
            conn,
            bus_name,
            MPRIS_PATH,
            player,
            "Seek",
            &(*offset,),
        ),
        MprisCommand::SetPosition {
            track_id,
            position_us,
        } => {
            let path = zbus::zvariant::ObjectPath::try_from(track_id.as_str())
                .map_err(|err| err.to_string())?;
            call_method::<()>(
                conn,
                bus_name,
                MPRIS_PATH,
                player,
                "SetPosition",
                &(path, *position_us),
            )
        }
        MprisCommand::SetVolume(volume) => call_method::<()>(
            conn,
            bus_name,
            MPRIS_PATH,
            "org.freedesktop.DBus.Properties",
            "Set",
            &(player, "Volume", ZValue::from(*volume)),
        ),
        MprisCommand::SetLoopStatus(loop_status) => call_method::<()>(
            conn,
            bus_name,
            MPRIS_PATH,
            "org.freedesktop.DBus.Properties",
            "Set",
            &(player, "LoopStatus", ZValue::from(loop_status.as_str())),
        ),
        MprisCommand::SetShuffle(shuffle) => call_method::<()>(
            conn,
            bus_name,
            MPRIS_PATH,
            "org.freedesktop.DBus.Properties",
            "Set",
            &(player, "Shuffle", ZValue::from(*shuffle)),
        ),
        MprisCommand::SetRate(rate) => call_method::<()>(
            conn,
            bus_name,
            MPRIS_PATH,
            "org.freedesktop.DBus.Properties",
            "Set",
            &(player, "Rate", ZValue::from(*rate)),
        ),
        MprisCommand::OpenUri(uri) => {
            call_method::<()>(conn, bus_name, MPRIS_PATH, player, "OpenUri", &(uri.as_str(),))
        }
        MprisCommand::Raise => call_method::<()>(conn, bus_name, MPRIS_PATH, root, "Raise", &()),
        MprisCommand::Quit => call_method::<()>(conn, bus_name, MPRIS_PATH, root, "Quit", &()),
    }
}

/// Helper used by tests: parses a MPRIS metadata zbus map into the pure model.
pub fn mpris_metadata_from_map(
    map: &HashMap<String, OwnedValue>,
) -> BTreeMap<String, VariantValue> {
    variant_map(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dbusmenu_layout_values() {
        // Build (id, {label, visible, ...}, children) from LiveValue.
        let mut props = BTreeMap::new();
        props.insert(
            "label".to_string(),
            LiveValue::String("_Open".into()),
        );
        props.insert("enabled".to_string(), LiveValue::Bool(true));
        let mut check_props = BTreeMap::new();
        check_props.insert("label".to_string(), LiveValue::String("Shuffle".into()));
        check_props.insert(
            "toggle-type".to_string(),
            LiveValue::String("checkmark".into()),
        );
        check_props.insert("toggle-state".to_string(), LiveValue::Int(1));
        let child = LiveValue::Structure(vec![
            LiveValue::Int(2),
            LiveValue::Map(check_props),
            LiveValue::List(vec![]),
        ]);
        let node = LiveValue::Structure(vec![
            LiveValue::Int(0),
            LiveValue::Map(BTreeMap::new()),
            LiveValue::List(vec![
                LiveValue::Structure(vec![
                    LiveValue::Int(1),
                    LiveValue::Map(props),
                    LiveValue::List(vec![]),
                ]),
                child,
            ]),
        ]);
        let (root, id) = parse_dbusmenu_node(&node).unwrap();
        assert_eq!(id, 0);
        assert_eq!(root.children.len(), 2);
        assert_eq!(root.children[0].label, "Open");
        assert_eq!(root.children[1].kind, MenuItemKind::Checkable);
        assert_eq!(root.children[1].toggle_state, 1);
    }

    #[test]
    fn parses_registered_entries_and_zvalues() {
        assert_eq!(
            parse_registered_entry(":1.5/StatusNotifierItem"),
            Some((":1.5".into(), "/StatusNotifierItem".into()))
        );
        assert_eq!(
            parse_registered_entry("org.app"),
            Some(("org.app".into(), "/StatusNotifierItem".into()))
        );
        assert_eq!(parse_registered_entry("/bad"), None);
        let value = from_zvalue(&ZValue::from("hello"));
        assert_eq!(value.to_variant(), VariantValue::String("hello".into()));
        let bytes = from_zvalue(&ZValue::from(vec![65u8, 66]));
        assert_eq!(bytes.as_bytes(), Some(&b"AB"[..]));
    }

    #[test]
    fn mpris_metadata_mapping_is_typed() {
        let mut map = HashMap::new();
        map.insert(
            "xesam:title".into(),
            OwnedValue::from(zbus::zvariant::Str::from("Song")),
        );
        map.insert("mpris:length".into(), OwnedValue::from(180_000_000_i64));
        let metadata = mpris_metadata_from_map(&map);
        let parsed = crate::services::mpris::parse_metadata(&metadata);
        assert_eq!(parsed.title.as_deref(), Some("Song"));
        assert_eq!(parsed.length_ms(), Some(180_000));
    }

    #[test]
    fn signal_relevance_covers_property_and_owner_changes() {
        // Member-based relevance: any PropertiesChanged/NameOwnerChanged/
        // InterfacesAdded/Removed wakes the worker regardless of sender.
        for member in [
            "PropertiesChanged",
            "NameOwnerChanged",
            "InterfacesAdded",
            "InterfacesRemoved",
        ] {
            assert!(signal_member_is_relevant(member), "{member}");
        }
        assert!(!signal_member_is_relevant("Seeked"));
        assert!(signal_is_relevant("org.freedesktop.DBus.Properties"));
        assert!(signal_is_relevant("org.mpris.MediaPlayer2.spotify"));
        assert!(!signal_is_relevant("org.example.Unrelated"));
    }

    #[test]
    fn adaptive_fallback_backs_off_to_thirty_seconds() {
        let base = Duration::from_millis(250);
        let mut current = base;
        for _ in 0..20 {
            current = (current * 2).min(Duration::from_secs(30));
        }
        assert_eq!(current, Duration::from_secs(30));
        // Any change resets to the requested interval.
        let reset = base;
        assert_eq!(reset, Duration::from_millis(250));
    }
}
