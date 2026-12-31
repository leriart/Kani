// SPDX-License-Identifier: AGPL-3.0-only
//! Explicit D-Bus connection entry points and property helpers.
//!
//! Constructing any service in this crate never opens a bus connection.
//! Callers either pass an existing [`BusConnection`] or explicitly call
//! [`connect_session`], [`connect_system`] or [`connect_address`].

use std::collections::HashMap;

use zbus::zvariant::{OwnedValue, Value as ZValue};

use crate::error::{DbusExtraError, Result};
use crate::value::{PropMap, PropValue, from_owned, prop_map_from_hash_map};

/// Blocking connection type used by the adapters and proxies.
pub type BusConnection = zbus::blocking::Connection;

/// Connects to the user session bus (`DBUS_SESSION_BUS_ADDRESS`).
pub fn connect_session() -> Result<BusConnection> {
    Ok(BusConnection::session()?)
}

/// Connects to the system bus (`DBUS_SYSTEM_BUS_ADDRESS` or the default
/// system socket).
pub fn connect_system() -> Result<BusConnection> {
    Ok(BusConnection::system()?)
}

/// Connects to an explicit D-Bus address (for tests, isolated buses or
/// custom transports).
pub fn connect_address(address: &str) -> Result<BusConnection> {
    let builder = zbus::blocking::connection::Builder::address(address)?;
    Ok(builder.build()?)
}

/// Fetches all properties of `interface` on `path` via `Properties.GetAll`.
pub fn get_all_properties(
    conn: &BusConnection,
    service: &str,
    path: &str,
    interface: &str,
) -> Result<PropMap> {
    let reply = conn.call_method(
        Some(service),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "GetAll",
        &interface,
    )?;
    let values: HashMap<String, OwnedValue> = reply.body().deserialize()?;
    Ok(prop_map_from_hash_map(values))
}

/// Fetches one property via `Properties.Get`.
pub fn get_property(
    conn: &BusConnection,
    service: &str,
    path: &str,
    interface: &str,
    property: &str,
) -> Result<PropValue> {
    let reply = conn.call_method(
        Some(service),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &(interface, property),
    )?;
    let value: OwnedValue = reply.body().deserialize()?;
    Ok(from_owned(&value))
}

/// Sets one property via `Properties.Set`.
pub fn set_property<'a>(
    conn: &BusConnection,
    service: &str,
    path: &str,
    interface: &str,
    property: &str,
    value: impl Into<ZValue<'a>>,
) -> Result<()> {
    conn.call_method(
        Some(service),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "Set",
        &(interface, property, value.into()),
    )?;
    Ok(())
}

/// Calls a method on a service object with a pre-built argument tuple.
pub fn call_method<R>(
    conn: &BusConnection,
    service: &str,
    path: &str,
    interface: &str,
    method: &str,
    body: &(impl serde::Serialize + zvariant::DynamicType),
) -> Result<R>
where
    R: for<'d> zvariant::DynamicDeserialize<'d>,
{
    let reply = conn.call_method(Some(service), path, Some(interface), method, body)?;
    Ok(reply.body().deserialize()?)
}

/// Maps a `zbus::Error` that means "method/interface not available" so
/// optional extensions can degrade gracefully.
pub fn is_unknown_method(err: &DbusExtraError) -> bool {
    match err {
        DbusExtraError::Zbus(zbus::Error::MethodError(name, _, _)) => {
            name.as_str().ends_with("UnknownMethod")
                || name.as_str().ends_with("UnknownInterface")
                || name.as_str().ends_with("UnknownProperty")
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_address_to_missing_socket_fails_without_touching_session() {
        // Use an address under the OS temporary directory that cannot exist;
        // this never consults DBUS_SESSION_BUS_ADDRESS.
        let err = connect_address("unix:path=/tmp/kani-dbus-extra-does-not-exist.sock")
            .expect_err("missing socket must fail");
        assert!(matches!(err, DbusExtraError::Zbus(_)));
    }

    #[test]
    fn unknown_method_classification() {
        let err = DbusExtraError::Zbus(zbus::Error::Failure("connection closed".into()));
        assert!(!is_unknown_method(&err));
        let err = DbusExtraError::Unsupported("x".into());
        assert!(!is_unknown_method(&err));
    }
}
