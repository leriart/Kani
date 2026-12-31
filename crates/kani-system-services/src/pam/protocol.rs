// SPDX-License-Identifier: AGPL-3.0-only
//! Wire protocol spoken between Kani and the external PAM helper.
//!
//! PAM modules must never run inside the shell process: libpam is not
//! reentrant, modules may block on hardware (fingerprint readers, security
//! keys) and there is no way to cancel a blocked conversation. Kani therefore
//! spawns an external helper and exchanges length-prefixed JSON frames over
//! its stdin/stdout pipes.
//!
//! Host -> helper:
//! * `Start { version, user, service, config_dir }`
//! * `Response { value }`
//! * `Abort`
//!
//! Helper -> host:
//! * `Prompt { text, kind, is_error, response_required }`
//! * `Completed { result }`
//! * `Error { error }`
//!
//! The wire format intentionally carries no generic "exit status": helper
//! crashes and malformed frames are converted into
//! [`PamError::ConversationFailed`] by the transport/state machine.

use kani_shell::services::polkit_pam::PamError;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Protocol version advertised in [`HostMessage::Start`].
pub const PAM_PROTOCOL_VERSION: u32 = 1;

/// Kind of a PAM conversation message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptKind {
    /// `PAM_PROMPT_ECHO_ON` / informational text with visible response.
    Echo,
    /// `PAM_PROMPT_ECHO_OFF` or non-prompt informational message.
    EchoOff,
    /// Secret input (password, PIN); response must never be displayed.
    Secret,
}

impl PromptKind {
    /// Whether the response should be shown on screen.
    pub fn response_visible(self) -> bool {
        matches!(self, PromptKind::Echo)
    }

    /// Whether this kind is a prompt expecting input when `response_required`.
    pub fn is_prompt(self) -> bool {
        matches!(self, PromptKind::Echo | PromptKind::EchoOff | PromptKind::Secret)
    }
}

/// Result of a completed PAM authentication, matching Quickshell's
/// `PamResult::Enum`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PamResult {
    /// Authentication was successful.
    Success,
    /// Authentication failed (wrong credentials).
    Failed,
    /// An error occurred while authenticating.
    Error,
    /// The authentication method ran out of tries.
    MaxTries,
}

impl PamResult {
    pub fn is_success(self) -> bool {
        matches!(self, PamResult::Success)
    }

    /// String representation matching Quickshell's `PamResult.toString`.
    pub fn to_display_string(self) -> &'static str {
        match self {
            PamResult::Success => "Success",
            PamResult::Failed => "Failed",
            PamResult::Error => "Error occurred while authenticating",
            PamResult::MaxTries => "The authentication method has no more attempts available",
        }
    }
}

impl fmt::Display for PamResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.to_display_string())
    }
}

/// Errors that a helper can report over the protocol. Kept separate from
/// `kani_shell`'s `PamError` so the wire representation is stable and owned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PamWireError {
    StartFailed { message: String },
    AuthFailed { message: String },
    ConversationFailed { message: String },
    ServiceError { message: String },
    Aborted,
}

impl PamWireError {
    /// Maps the wire error into the kani-shell [`PamError`] contract.
    pub fn to_pam_error(&self) -> PamError {
        match self {
            PamWireError::StartFailed { message } => {
                PamError::ServiceError(format!("PAM start failed: {message}"))
            }
            PamWireError::AuthFailed { message } => PamError::AuthError(message.clone()),
            PamWireError::ConversationFailed { message } => {
                PamError::ConversationFailed(message.clone())
            }
            PamWireError::ServiceError { message } => PamError::ServiceError(message.clone()),
            PamWireError::Aborted => PamError::Aborted,
        }
    }

    /// Maps a kani-shell [`PamError`] to its closest wire error.
    pub fn from_pam_error(error: &PamError) -> Self {
        match error {
            PamError::ConversationFailed(message) => {
                PamWireError::ConversationFailed { message: message.clone() }
            }
            PamError::AuthError(message) => PamWireError::AuthFailed { message: message.clone() },
            PamError::ServiceError(message) => {
                PamWireError::ServiceError { message: message.clone() }
            }
            PamError::Aborted => PamWireError::Aborted,
        }
    }
}

/// Messages sent by the host (Kani) to the PAM helper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostMessage {
    /// Begin an authentication conversation.
    Start {
        version: u32,
        user: String,
        service: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        config_dir: Option<String>,
    },
    /// Answer the most recent prompt.
    Response { value: String },
    /// Abort the conversation; the helper should exit promptly.
    Abort,
}

impl HostMessage {
    pub fn start(
        user: impl Into<String>,
        service: impl Into<String>,
        config_dir: Option<String>,
    ) -> Self {
        HostMessage::Start {
            version: PAM_PROTOCOL_VERSION,
            user: user.into(),
            service: service.into(),
            config_dir,
        }
    }
}

/// Messages sent by the PAM helper to the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HelperMessage {
    /// Conversation message or prompt.
    Prompt {
        text: String,
        kind: PromptKind,
        #[serde(default)]
        is_error: bool,
        #[serde(default)]
        response_required: bool,
    },
    /// Authentication finished with a result.
    Completed { result: PamResult },
    /// Helper-side error; the session is over.
    Error { error: PamWireError },
}

impl HelperMessage {
    pub fn prompt(
        text: impl Into<String>,
        kind: PromptKind,
        is_error: bool,
        response_required: bool,
    ) -> Self {
        HelperMessage::Prompt {
            text: text.into(),
            kind,
            is_error,
            response_required,
        }
    }
}

/// Security-sensitive debug output omits response values.
impl fmt::Debug for RedactedHostMessage<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            HostMessage::Start {
                version,
                user,
                service,
                config_dir,
            } => f
                .debug_struct("Start")
                .field("version", version)
                .field("user", user)
                .field("service", service)
                .field("config_dir", config_dir)
                .finish(),
            HostMessage::Response { .. } => f.write_str("Response(<redacted>)"),
            HostMessage::Abort => f.write_str("Abort"),
        }
    }
}

/// Wrapper that prints a [`HostMessage`] without revealing secret responses.
pub struct RedactedHostMessage<'a>(pub &'a HostMessage);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_roundtrip_and_error_mapping() {
        let start = HostMessage::start("alice", "kani", Some("/tmp/pam.d".into()));
        let json = serde_json::to_string(&start).unwrap();
        assert_eq!(serde_json::from_str::<HostMessage>(&json).unwrap(), start);
        assert_eq!(
            serde_json::to_string(&HostMessage::Abort).unwrap(),
            r#"{"type":"abort"}"#
        );

        let prompt = HelperMessage::prompt("Password: ", PromptKind::Secret, false, true);
        let json = serde_json::to_string(&prompt).unwrap();
        assert_eq!(serde_json::from_str::<HelperMessage>(&json).unwrap(), prompt);

        let cases = [
            (
                PamWireError::StartFailed { message: "nope".into() },
                "PAM start failed: nope",
            ),
            (PamWireError::AuthFailed { message: "bad".into() }, "bad"),
            (
                PamWireError::ConversationFailed { message: "io".into() },
                "io",
            ),
            (PamWireError::ServiceError { message: "svc".into() }, "svc"),
            (PamWireError::Aborted, "aborted"),
        ];
        for (wire, expected) in cases {
            let mapped = wire.to_pam_error();
            let text = mapped.to_string();
            assert!(text.contains(expected), "{text:?} should contain {expected:?}");
            assert_eq!(
                PamWireError::from_pam_error(&mapped)
                    .to_pam_error()
                    .to_string(),
                text
            );
        }
    }

    #[test]
    fn result_display_strings() {
        assert_eq!(PamResult::Success.to_string(), "Success");
        assert!(PamResult::Success.is_success());
        assert!(!PamResult::Failed.is_success());
        assert_eq!(PamResult::MaxTries.to_string().contains("attempts"), true);
        assert!(!PromptKind::Secret.response_visible());
        assert!(PromptKind::Echo.response_visible());
        assert!(!PromptKind::EchoOff.response_visible());
    }

    #[test]
    fn redacted_debug_hides_response() {
        let message = HostMessage::Response { value: "hunter2".into() };
        let debug = format!("{:?}", RedactedHostMessage(&message));
        assert!(!debug.contains("hunter2"));
        assert!(debug.contains("redacted"));
    }
}
