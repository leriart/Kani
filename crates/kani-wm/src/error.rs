// SPDX-License-Identifier: AGPL-3.0-only
//! Error types shared by providers and the unified service.

use std::fmt;

/// Error returned by window manager providers, codecs and the service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WmError {
    /// No provider is attached or no provider could be detected.
    Unavailable(String),
    /// The provider or the current windowset does not support the request.
    Unsupported(String),
    /// A windowset, screen, projection or window was not found.
    NotFound(String),
    /// The request is invalid for the current provider state.
    InvalidState(String),
    /// The wire protocol or event payload could not be decoded.
    Protocol(String),
    /// An underlying transport/socket operation failed.
    Io(String),
    /// JSON serialization or deserialization failed.
    Json(String),
    /// The provider rejected a dispatched command.
    CommandFailed(String),
}

impl fmt::Display for WmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WmError::Unavailable(msg) => write!(f, "window manager unavailable: {msg}"),
            WmError::Unsupported(msg) => write!(f, "unsupported window manager operation: {msg}"),
            WmError::NotFound(msg) => write!(f, "not found: {msg}"),
            WmError::InvalidState(msg) => write!(f, "invalid window manager state: {msg}"),
            WmError::Protocol(msg) => write!(f, "window manager protocol error: {msg}"),
            WmError::Io(msg) => write!(f, "window manager I/O error: {msg}"),
            WmError::Json(msg) => write!(f, "window manager JSON error: {msg}"),
            WmError::CommandFailed(msg) => write!(f, "window manager command failed: {msg}"),
        }
    }
}

impl std::error::Error for WmError {}

impl From<std::io::Error> for WmError {
    fn from(err: std::io::Error) -> Self {
        WmError::Io(err.to_string())
    }
}

impl From<serde_json::Error> for WmError {
    fn from(err: serde_json::Error) -> Self {
        WmError::Json(err.to_string())
    }
}

/// Convenience result alias used throughout the crate.
pub type Result<T> = std::result::Result<T, WmError>;
