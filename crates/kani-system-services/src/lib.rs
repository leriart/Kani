// SPDX-License-Identifier: AGPL-3.0-only
//! Headless system service adapters for Kani.
//!
//! This crate fills the platform gaps left by the pure `kani-shell` models:
//!
//! * [`pam`] — safe external PAM helper protocol, length-prefixed JSON
//!   framing, pure state machine and subprocess transport (libpam is never
//!   linked or called in-process).
//! * [`polkit`] — `org.freedesktop.PolicyKit1.AuthenticationAgent` zbus 5
//!   object, authority registration, pure [`polkit::AuthFlow`] model and
//!   pluggable authentication backends (PAM helper or scripted).
//! * [`brightness`] — sysfs backlight, external ddcutil and mock backends plus
//!   [`brightness::BrightnessService`] change events and clamping/stepping.
//! * [`clipboard`] — text-selection bridge trait and in-memory backend on top
//!   of `kani_shell::services::clipboard::ClipboardModel`; compositor
//!   integration belongs to `kani-wayland`.
//! * [`codec`] — shared incremental length-prefixed JSON framing.
//!
//! No service connects to a session/system bus, spawns a helper, loads PAM or
//! touches backlight devices during construction. All live entry points are
//! explicit (`connect`, `spawn`, `refresh`, `set_*`), and all tests are
//! headless and isolated under the OS temporary directory.

#![forbid(unsafe_code)]

pub mod brightness;
pub mod clipboard;
pub mod codec;
pub mod greetd;
pub mod pam;
pub mod polkit;

#[cfg(test)]
mod test_util;

pub use brightness::{
    BrightnessBackend, BrightnessDevice, BrightnessError, BrightnessEvent, BrightnessKind,
    BrightnessService, MockBrightnessBackend,
};
pub use brightness::ddc::{DdcBackend, parse_ddcutil_detect, parse_ddcutil_getvcp_brightness};
pub use brightness::sysfs::SysfsBackend;
pub use clipboard::{
    BridgeBackend, ClipboardBridge, ClipboardError, ClipboardEvent, MemoryTextSelectionBridge,
    TextSelectionBridge,
};
pub use codec::{DEFAULT_MAX_FRAME_BYTES, FrameDecoder, FrameError, encode_frame};
pub use pam::{
    HelperMessage, HostMessage, MemoryPamTransport, PAM_PROTOCOL_VERSION, PamConversation,
    PamError, PamEvent, PamPhase, PamPrompt, PamResult, PamState, PamTransport, PamWireError,
    ProcessPamTransport, PromptKind,
};
pub use polkit::{
    AuthBackendEvent, AuthFlow, AuthFlowEvent, AuthFlowSnapshot, AuthRequest, AuthorityResponder,
    IdentityKind, PamPolkitBackendFactory, PolkitAgent, PolkitAgentConfig, PolkitAuthSession,
    PolkitBackendFactory, PolkitError, PolkitEvent, PolkitIdentity, PolkitResult, PolkitSubject,
    ScriptedPolkitBackend, ScriptedSessionScript, ScriptedState, ZbusAuthorityResponder,
};
