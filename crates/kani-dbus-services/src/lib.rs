//! Real D-Bus adapters for the Kani desktop services.
//!
//! This crate sits between the pure service models in `kani-shell` and a real
//! session D-Bus connection. It contains three independent service adapters:
//!
//! * [`mpris::MprisService`] — MPRIS player watcher, proxies and control.
//! * [`upower::UPowerService`] — UPower devices plus PowerProfiles.
//! * [`notifications::NotificationDaemon`] — `org.freedesktop.Notifications`
//!   server built on `kani_shell::services::notifications::NotificationServer`.
//!
//! # Connection and executor model
//!
//! The crate never connects to a bus implicitly: callers create a connection
//! with [`connect_session`] or [`connect_address`] and pass it to a service
//! handle. Tests must only use [`connect_address`] with an isolated bus.
//!
//! All async methods are runtime-agnostic and compile on zbus' default
//! `async-io` backend. They can be driven with [`zbus::block_on`], a dedicated
//! thread, or any executor able to poll futures (tokio with `zbus/tokio` is
//! also supported by the caller). Background watchers are explicit futures;
//! [`MprisService::spawn_watch`], [`UPowerService::spawn_watch`] and the
//! notification daemon internally use the connection's executor so they keep
//! running without an external runtime, while callbacks run on that executor
//! thread and must not block.
//!
//! Locking is limited to short synchronous critical sections around the pure
//! state models; no mutex guard is held across an `.await`.

pub mod convert;
pub mod global_shortcuts;
pub mod mpris;
pub mod notifications;
pub mod pipewire;
pub mod upower;

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

pub use global_shortcuts::{PortalActivation, PortalGlobalShortcuts, PortalShortcut};
pub use mpris::{
    MprisCommand, MprisCommandTransport, MprisEvent, MprisLoopStatus, MprisMetadataExt,
    MprisRegistry, MprisService, PlaybackStatus as MprisPlaybackStatus, ZbusMprisTransport,
};
pub use notifications::{
    NotificationDaemon, NotificationDaemonSignal, NotificationHandler, NotificationsInterface,
};
pub use upower::{
    device_from_properties, health_percentage, PowerProfile, PowerProfileHold,
    PowerProfilesEndpoint, PowerProfilesState, UPowerEvent, UPowerService, UPowerState,
    POWER_PROFILES_SERVICE_HADESS, POWER_PROFILES_SERVICE_UPOWER,
};

/// Error type shared by all connectors and service handles.
#[derive(Debug)]
pub enum Error {
    /// Underlying zbus/transport error.
    Dbus(zbus::Error),
    /// The requested D-Bus name is already owned by another connection.
    NameTaken(String),
    /// A D-Bus interface name constant was rejected.
    InvalidName(String),
    /// An operation was requested for a player or notification that is gone.
    NotFound(String),
    /// Invalid or unsupported argument.
    InvalidArgument(String),
    /// UPower's PowerProfiles service is not available.
    PowerProfilesUnavailable,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Dbus(err) => write!(f, "D-Bus error: {err}"),
            Error::NameTaken(name) => write!(f, "D-Bus name already owned: {name}"),
            Error::InvalidName(name) => write!(f, "invalid D-Bus name: {name}"),
            Error::NotFound(what) => write!(f, "not found: {what}"),
            Error::InvalidArgument(msg) => write!(f, "invalid argument: {msg}"),
            Error::PowerProfilesUnavailable => {
                write!(f, "PowerProfiles service is not available")
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Dbus(err) => Some(err),
            _ => None,
        }
    }
}

impl From<zbus::Error> for Error {
    fn from(err: zbus::Error) -> Self {
        Error::Dbus(err)
    }
}

impl From<zbus::fdo::Error> for Error {
    fn from(err: zbus::fdo::Error) -> Self {
        Error::Dbus(err.into())
    }
}

/// Result alias for this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// Connects to the session bus selected by the caller's environment.
///
/// This is the only function in the crate that consults the ambient session
/// environment; it is not called during construction of any service handle.
pub async fn connect_session() -> Result<zbus::Connection> {
    zbus::connection::Builder::session()?
        .build()
        .await
        .map_err(Error::from)
}

/// Connects to an explicit D-Bus address (for example an isolated
/// `dbus-daemon --session` started by a test or a private socket).
pub async fn connect_address(address: &str) -> Result<zbus::Connection> {
    let builder = zbus::connection::Builder::address(address)
        .map_err(|err| Error::InvalidArgument(format!("{address}: {err}")))?;
    builder.build().await.map_err(Error::from)
}

/// Blocking convenience wrapper around [`connect_session`].
pub fn connect_session_blocking() -> Result<zbus::Connection> {
    zbus::block_on(connect_session())
}

/// Blocking convenience wrapper around [`connect_address`].
pub fn connect_address_blocking(address: &str) -> Result<zbus::Connection> {
    zbus::block_on(connect_address(address))
}

/// Wall-clock milliseconds since the Unix epoch, used by service models.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
