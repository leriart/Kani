// SPDX-License-Identifier: AGPL-3.0-only
//! PAM authentication through an external helper subprocess.
//!
//! libpam is never linked into Kani or called in-process. The parent speaks a
//! length-prefixed JSON protocol to an external helper; [`PamConversation`]
//! combines the pure [`PamState`] machine with a [`PamTransport`]
//! ([`ProcessPamTransport`] for real helpers, [`MemoryPamTransport`] for
//! tests).
//!
//! The crate also ships `kani-pam-helper`, a protocol-compatible reference
//! helper that never loads PAM and is used by the headless integration tests.
//! Production deployments should point `ProcessPamTransport` at their PAM
//! helper; see the crate README.

pub mod protocol;
pub mod state;
pub mod transport;

pub use kani_shell::services::polkit_pam::{PamError, PamPrompt};
pub use protocol::{
    HelperMessage, HostMessage, PAM_PROTOCOL_VERSION, PamResult, PamWireError, PromptKind,
};
pub use state::{PamEvent, PamPhase, PamState};
pub use transport::{
    DEFAULT_PAM_TIMEOUT, MemoryPamTransport, PamConversation, PamTransport, ProcessPamTransport,
};
