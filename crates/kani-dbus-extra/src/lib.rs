// SPDX-License-Identifier: AGPL-3.0-only
//! Real D-Bus adapters on top of `kani-shell` desktop service models.
//!
//! Modules:
//! * [`tray`] — StatusNotifierWatcher/Item and `com.canonical.dbusmenu`.
//! * [`network`] — NetworkManager devices/APs/active connections/settings.
//! * [`bluetooth`] — BlueZ ObjectManager/Adapter1/Device1/AgentManager1.
//! * [`clipboard`] — clipboard service + compositor bridge contract.
//!
//! # Connections and threading
//!
//! No service opens a bus at construction. Callers either pass an existing
//! [`BusConnection`] to `Service::new`, or use the explicit
//! [`connect_session`], [`connect_system`] or [`connect_address`] helpers
//! (and each service's `connect_*` convenience constructors).
//!
//! Every service owns one named background pump thread running an
//! `async-io` executor over `zbus::MessageStream` match-rule subscriptions.
//! The pump decodes bus signals into owned events sent over an
//! `mpsc` channel; model mutation stays on the caller's thread via `tick()`.
//! Dropping a service raises the pump stop flag and joins the thread. Explicit
//! methods (`activate`, `connect_with_psk`, `pair`, ...) are blocking zbus
//! calls on the caller's thread and return [`Result`].

#![forbid(unsafe_code)]

pub mod bluetooth;
pub mod bus;
pub mod clipboard;
pub mod error;
pub mod network;
pub mod pump;
pub mod tray;
pub mod value;

pub use bluetooth::{BluetoothService, BluetoothServiceEvent};
pub use bus::{
    BusConnection, call_method, connect_address, connect_session, connect_system,
    get_all_properties, get_property, is_unknown_method, set_property,
};
pub use clipboard::{ClipboardCommand, ClipboardService, CompositorClipboard};
pub use error::{DbusExtraError, Result};
pub use network::{NetworkService, NetworkServiceEvent};
pub use tray::{TrayService, TrayServiceEvent};
pub use kani_shell::services::qsmenu::{
    QsMenuBridge, QsMenuButtonType, QsMenuEntryData, QsMenuModel,
};
pub use value::{PropMap, PropValue};
