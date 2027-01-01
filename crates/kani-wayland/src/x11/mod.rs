//! Pure-Rust X11 protocol client, session state machine and EWMH tracker.
//!
//! Nothing in this module opens a display connection unless
//! [`X11Client::connect`] or [`X11Session::connect`] is called explicitly.
//! All protocol encoding/decoding and state transitions are deterministic and
//! can be driven headlessly or against an injected [`Transport`] (for example
//! a private `UnixStream` mock server in tests).

use std::fmt;
use std::io;

pub mod client;
pub mod extensions;
pub mod protocol;
pub mod state;
pub mod transport;

pub use client::{ClientConfig, X11Client};
pub use extensions::{
    ExtensionInfo, RandrCrtcInfo, RandrCrtcTransform, RandrMode, RandrOutputInfo,
    RandrOutputProperty, RandrScreenResources, RandrVersion, XiEventInfo, X11ExtensionStatus,
    EXTENSION_COMPOSITE, EXTENSION_RANDR, EXTENSION_XINPUT, EXTENSION_XRENDER,
    OP_QUERY_EXTENSION,
};
pub use protocol::*;
pub use state::{
    AtomCache, ConnectionPhase, EwmhAtoms, WindowType, X11Action, X11Geometry, X11InputEvent,
    X11InputState, X11KeyEvent, X11KeyboardMap, X11Output, X11PointerEvent, X11Session,
    X11SessionEvent, X11State, X11Window, X11WindowSpec,
};
pub use transport::{DisplayHost, DisplayTarget, Transport, UnixStreamTransport};

/// Error returned by the X11 wire client, session and parsers.
#[derive(Debug)]
pub enum X11Error {
    Io(io::Error),
    Timeout,
    ConnectionClosed,
    InvalidDisplay(String),
    InvalidProtocol(String),
    SetupFailed(String),
    Auth(String),
    ServerError(X11ErrorPacket),
    UnexpectedReply { expected: u16, got: u16 },
    UnexpectedPacket(u8),
    NoScreen(usize),
    ResourceExhausted,
}

impl fmt::Display for X11Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            X11Error::Io(err) => write!(f, "X11 I/O error: {err}"),
            X11Error::Timeout => write!(f, "X11 connection timed out"),
            X11Error::ConnectionClosed => write!(f, "X11 connection closed"),
            X11Error::InvalidDisplay(value) => write!(f, "invalid DISPLAY value: {value}"),
            X11Error::InvalidProtocol(message) => write!(f, "invalid X11 protocol data: {message}"),
            X11Error::SetupFailed(reason) => write!(f, "X11 setup failed: {reason}"),
            X11Error::Auth(message) => write!(f, "X11 authority error: {message}"),
            X11Error::ServerError(error) => write!(f, "X11 server error: {error}"),
            X11Error::UnexpectedReply { expected, got } => {
                write!(
                    f,
                    "unexpected X11 reply sequence {got} (expected {expected})"
                )
            }
            X11Error::UnexpectedPacket(kind) => {
                write!(f, "unexpected X11 packet type {kind}")
            }
            X11Error::NoScreen(index) => write!(f, "X11 setup has no screen {index}"),
            X11Error::ResourceExhausted => write!(f, "X11 resource id mask exhausted"),
        }
    }
}

impl std::error::Error for X11Error {}

impl From<io::Error> for X11Error {
    fn from(value: io::Error) -> Self {
        X11Error::Io(value)
    }
}

impl From<X11ErrorPacket> for X11Error {
    fn from(value: X11ErrorPacket) -> Self {
        X11Error::ServerError(value)
    }
}
