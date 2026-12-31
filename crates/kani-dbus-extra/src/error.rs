// SPDX-License-Identifier: AGPL-3.0-only
//! Error type shared by all D-Bus adapters.

use std::fmt;

/// Errors returned by the D-Bus adapters.
#[derive(Debug)]
pub enum DbusExtraError {
    /// A zbus/D-Bus operation failed.
    Zbus(zbus::Error),
    /// A property value could not be converted to the expected type.
    InvalidProperty(String),
    /// A model or adapter invariant was violated.
    InvalidState(String),
    /// A requested object is not known to the local model.
    NotFound(String),
    /// The requested feature is intentionally not implemented or needs a
    /// compositor-side backend.
    Unsupported(String),
    /// A background pump or injected backend reported an error.
    Backend(String),
}

impl fmt::Display for DbusExtraError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DbusExtraError::Zbus(err) => write!(f, "D-Bus error: {err}"),
            DbusExtraError::InvalidProperty(msg) => write!(f, "invalid D-Bus property: {msg}"),
            DbusExtraError::InvalidState(msg) => write!(f, "invalid adapter state: {msg}"),
            DbusExtraError::NotFound(msg) => write!(f, "not found: {msg}"),
            DbusExtraError::Unsupported(msg) => write!(f, "unsupported: {msg}"),
            DbusExtraError::Backend(msg) => write!(f, "backend error: {msg}"),
        }
    }
}

impl std::error::Error for DbusExtraError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            DbusExtraError::Zbus(err) => Some(err),
            _ => None,
        }
    }
}

impl From<zbus::Error> for DbusExtraError {
    fn from(value: zbus::Error) -> Self {
        DbusExtraError::Zbus(value)
    }
}

impl From<zvariant::Error> for DbusExtraError {
    fn from(value: zvariant::Error) -> Self {
        DbusExtraError::InvalidProperty(value.to_string())
    }
}

/// Convenience result alias used across the crate.
pub type Result<T> = std::result::Result<T, DbusExtraError>;
