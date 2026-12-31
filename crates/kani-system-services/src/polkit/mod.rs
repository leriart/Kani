// SPDX-License-Identifier: AGPL-3.0-only
//! Polkit authentication agent protocol and pure flow model.

pub mod agent;
pub mod backend;
pub mod flow;

pub use agent::{
    AuthorityResponder, DEFAULT_AGENT_PATH, POLKIT_AGENT_INTERFACE, POLKIT_AUTHORITY_INTERFACE,
    POLKIT_AUTHORITY_PATH, POLKIT_SERVICE, PolkitAgent, PolkitAgentConfig, PolkitError, PolkitEvent,
    PolkitResult, PolkitSubject, ZbusAuthorityResponder, current_uid,
};
pub use backend::{
    AuthBackendEvent, PamPolkitBackendFactory, PolkitAuthSession, PolkitBackendFactory,
    ScriptedPolkitBackend, ScriptedSessionScript, ScriptedState,
};
pub use flow::{
    AuthFlow, AuthFlowEvent, AuthFlowSnapshot, AuthRequest, CompletionOutcome, IdentityKind,
    PolkitIdentity,
};
