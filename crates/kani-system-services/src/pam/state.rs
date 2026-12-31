// SPDX-License-Identifier: AGPL-3.0-only
//! Pure PAM conversation state machine.
//!
//! The state machine has no I/O, clock or subprocess dependency: it consumes
//! [`HelperMessage`] values (or timeout notifications) and produces
//! [`PamEvent`] values plus the next [`HostMessage`] to send. This mirrors
//! Quickshell's `PamContext` properties and signals and is fully unit-testable.

use kani_shell::services::polkit_pam::PamError;

use super::protocol::{HelperMessage, HostMessage, PamResult, PromptKind};

/// Lifecycle phase of a PAM conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PamPhase {
    Idle,
    Authenticating,
    AwaitingResponse,
    Completed,
    Failed,
}

/// Events emitted by the state machine, mirroring `PamContext` signals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PamEvent {
    /// A conversation message or prompt arrived.
    Message {
        text: String,
        kind: PromptKind,
        is_error: bool,
        response_required: bool,
        response_visible: bool,
    },
    /// Authentication completed (including [`PamResult::Error`] after an
    /// error event, matching Quickshell).
    Completed(PamResult),
    /// Fatal helper/transport error. Always followed by
    /// `Completed(PamResult::Error)`.
    Error(PamError),
}

/// Pure PAM conversation state.
#[derive(Debug, Clone)]
pub struct PamState {
    phase: PamPhase,
    active: bool,
    user: String,
    service: String,
    config_dir: Option<String>,
    message: String,
    message_is_error: bool,
    response_required: bool,
    response_visible: bool,
    result: Option<PamResult>,
    error: Option<PamError>,
}

impl Default for PamState {
    fn default() -> Self {
        Self::new()
    }
}

impl PamState {
    pub fn new() -> Self {
        Self {
            phase: PamPhase::Idle,
            active: false,
            user: String::new(),
            service: String::new(),
            config_dir: None,
            message: String::new(),
            message_is_error: false,
            response_required: false,
            response_visible: false,
            result: None,
            error: None,
        }
    }

    pub fn phase(&self) -> PamPhase {
        self.phase
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    pub fn service(&self) -> &str {
        &self.service
    }

    pub fn config_dir(&self) -> Option<&str> {
        self.config_dir.as_deref()
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn message_is_error(&self) -> bool {
        self.message_is_error
    }

    pub fn response_required(&self) -> bool {
        self.response_required
    }

    pub fn response_visible(&self) -> bool {
        self.response_visible
    }

    pub fn result(&self) -> Option<PamResult> {
        self.result
    }

    pub fn error(&self) -> Option<&PamError> {
        self.error.as_ref()
    }

    /// Prepares a [`HostMessage::Start`] and enters the authenticating phase.
    ///
    /// Fails with [`PamError::ConversationFailed`] if a conversation is still
    /// active so a second `start()` cannot leak the previous helper.
    pub fn start(
        &mut self,
        user: impl Into<String>,
        service: impl Into<String>,
        config_dir: Option<String>,
    ) -> Result<HostMessage, PamError> {
        if self.active {
            return Err(PamError::ConversationFailed(
                "PAM conversation already active".into(),
            ));
        }
        self.user = user.into();
        self.service = service.into();
        self.config_dir = config_dir;
        self.message.clear();
        self.message_is_error = false;
        self.response_required = false;
        self.response_visible = false;
        self.result = None;
        self.error = None;
        self.active = true;
        self.phase = PamPhase::Authenticating;
        Ok(HostMessage::start(
            self.user.clone(),
            self.service.clone(),
            self.config_dir.clone(),
        ))
    }

    /// Consumes one helper message and returns the events it produced.
    ///
    /// Protocols errors (message outside an active conversation) are reported
    /// as an error + `Completed(Error)` pair rather than panicking.
    pub fn feed(&mut self, message: HelperMessage) -> Vec<PamEvent> {
        if !self.active {
            return self.fail(PamError::ConversationFailed(format!(
                "unexpected helper message in phase {:?}",
                self.phase
            )));
        }
        match message {
            HelperMessage::Prompt {
                text,
                kind,
                is_error,
                response_required,
            } => {
                self.message = text.clone();
                self.message_is_error = is_error;
                self.response_required = response_required;
                self.response_visible = kind.response_visible() && response_required;
                self.phase = if response_required {
                    PamPhase::AwaitingResponse
                } else {
                    PamPhase::Authenticating
                };
                vec![PamEvent::Message {
                    text,
                    kind,
                    is_error,
                    response_required,
                    response_visible: self.response_visible,
                }]
            }
            HelperMessage::Completed { result } => {
                self.active = false;
                self.phase = PamPhase::Completed;
                self.response_required = false;
                self.response_visible = false;
                self.result = Some(result);
                let mut events = vec![PamEvent::Completed(result)];
                if result == PamResult::Error {
                    events.insert(
                        0,
                        PamEvent::Error(PamError::ServiceError(
                            "PAM helper reported a generic authentication error".into(),
                        )),
                    );
                }
                events
            }
            HelperMessage::Error { error } => {
                let pam_error = error.to_pam_error();
                self.fail(pam_error)
            }
        }
    }

    /// Produces the response message for a pending prompt.
    ///
    /// Secret values are never stored in state; they are only moved into the
    /// returned [`HostMessage::Response`].
    pub fn respond(&mut self, value: impl Into<String>) -> Result<HostMessage, PamError> {
        if !self.active || self.phase != PamPhase::AwaitingResponse {
            return Err(PamError::ConversationFailed(
                "no PAM response is currently required".into(),
            ));
        }
        self.response_required = false;
        self.response_visible = false;
        self.phase = PamPhase::Authenticating;
        Ok(HostMessage::Response {
            value: value.into(),
        })
    }

    /// Aborts an active conversation, clearing prompt state like Quickshell's
    /// `PamContext.abort()`.
    pub fn abort(&mut self) -> Result<(), PamError> {
        if !self.active {
            return Err(PamError::Aborted);
        }
        self.active = false;
        self.phase = PamPhase::Failed;
        self.error = Some(PamError::Aborted);
        self.message.clear();
        self.message_is_error = false;
        self.response_required = false;
        self.response_visible = false;
        Ok(())
    }

    /// Reports a timeout or transport failure; emits `Error` + `Completed(Error)`
    /// and leaves the conversation inactive.
    pub fn timeout(&mut self, message: impl Into<String>) -> Vec<PamEvent> {
        if !self.active {
            return Vec::new();
        }
        self.fail(PamError::ConversationFailed(message.into()))
    }

    fn fail(&mut self, error: PamError) -> Vec<PamEvent> {
        self.active = false;
        self.phase = PamPhase::Failed;
        self.error = Some(error.clone());
        self.result = Some(PamResult::Error);
        self.response_required = false;
        self.response_visible = false;
        vec![PamEvent::Error(error), PamEvent::Completed(PamResult::Error)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pam::protocol::{PamWireError, PromptKind};

    fn prompt(text: &str, kind: PromptKind, response_required: bool) -> HelperMessage {
        HelperMessage::prompt(text, kind, false, response_required)
    }

    #[test]
    fn successful_conversation_transitions() {
        let mut state = PamState::new();
        let start = state.start("alice", "login", Some("/etc/pam.d".into())).unwrap();
        assert!(matches!(start, HostMessage::Start { ref user, ref service, .. } if user == "alice" && service == "login"));
        assert!(state.is_active());
        assert_eq!(state.phase(), PamPhase::Authenticating);

        let events = state.feed(prompt("Password: ", PromptKind::Secret, true));
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], PamEvent::Message { response_required: true, response_visible: false, .. }));
        assert_eq!(state.phase(), PamPhase::AwaitingResponse);
        assert!(state.response_required());
        assert!(!state.response_visible());

        let response = state.respond("s3cret").unwrap();
        assert_eq!(response, HostMessage::Response { value: "s3cret".into() });
        assert!(!state.response_required());
        assert_eq!(state.phase(), PamPhase::Authenticating);

        let info = state.feed(HelperMessage::prompt("Welcome", PromptKind::Echo, false, false));
        assert!(matches!(info[0], PamEvent::Message { response_required: false, .. }));
        assert_eq!(state.phase(), PamPhase::Authenticating);

        let events = state.feed(HelperMessage::Completed { result: PamResult::Success });
        assert_eq!(events, vec![PamEvent::Completed(PamResult::Success)]);
        assert!(!state.is_active());
        assert_eq!(state.phase(), PamPhase::Completed);
        assert_eq!(state.result(), Some(PamResult::Success));
        assert_eq!(state.message(), "Welcome");
    }

    #[test]
    fn failure_and_error_mappings() {
        let mut state = PamState::new();
        state.start("bob", "login", None).unwrap();
        state.feed(prompt("Password: ", PromptKind::Secret, true));
        state.respond("wrong").unwrap();
        let events = state.feed(HelperMessage::Completed { result: PamResult::Failed });
        assert_eq!(events, vec![PamEvent::Completed(PamResult::Failed)]);
        assert_eq!(state.result(), Some(PamResult::Failed));

        state.start("bob", "login", None).unwrap();
        let events = state.feed(HelperMessage::Error {
            error: PamWireError::StartFailed { message: "no service".into() },
        });
        assert_eq!(events.len(), 2);
        assert!(matches!(events[0], PamEvent::Error(PamError::ServiceError(_))));
        assert_eq!(events[1], PamEvent::Completed(PamResult::Error));
        assert_eq!(state.result(), Some(PamResult::Error));
        assert!(!state.is_active());

        state.start("bob", "login", None).unwrap();
        let events = state.feed(HelperMessage::Completed { result: PamResult::Error });
        assert_eq!(events.len(), 2);
        assert!(matches!(events[0], PamEvent::Error(PamError::ServiceError(_))));
        assert_eq!(events[1], PamEvent::Completed(PamResult::Error));
    }

    #[test]
    fn cancel_abort_timeout_and_invalid_transitions() {
        let mut state = PamState::new();
        // Cannot respond or abort when idle.
        assert!(matches!(state.respond("x"), Err(PamError::ConversationFailed(_))));
        assert_eq!(state.abort(), Err(PamError::Aborted));

        state.start("alice", "login", None).unwrap();
        // Cannot start twice while active.
        assert!(matches!(state.start("alice", "login", None), Err(PamError::ConversationFailed(_))));
        // Cannot respond without a prompt.
        assert!(matches!(state.respond("x"), Err(PamError::ConversationFailed(_))));

        state.feed(prompt("Password: ", PromptKind::EchoOff, true));
        assert!(state.response_required());
        assert!(!state.response_visible());
        state.abort().unwrap();
        assert!(!state.is_active());
        assert_eq!(state.phase(), PamPhase::Failed);
        assert_eq!(state.error(), Some(&PamError::Aborted));
        assert!(!state.response_required());
        assert!(state.message().is_empty());

        // Timeout yields error + completed(Error) and ends the conversation.
        state.start("alice", "login", None).unwrap();
        let events = state.timeout("timed out");
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[0],
            PamEvent::Error(PamError::ConversationFailed("timed out".into()))
        );
        assert_eq!(events[1], PamEvent::Completed(PamResult::Error));
        assert!(state.timeout("again").is_empty());
    }

    #[test]
    fn unexpected_message_outside_active_conversation_is_reported() {
        let mut state = PamState::new();
        let events = state.feed(HelperMessage::Completed { result: PamResult::Success });
        assert_eq!(events.len(), 2);
        assert!(matches!(events[0], PamEvent::Error(PamError::ConversationFailed(_))));
        assert_eq!(events[1], PamEvent::Completed(PamResult::Error));
        assert_eq!(state.phase(), PamPhase::Failed);

        // A second start is allowed after a terminal state.
        state.start("alice", "login", None).unwrap();
        state.feed(HelperMessage::Completed { result: PamResult::Success });
        state.start("alice", "login", None).unwrap();
        assert!(state.is_active());
    }

    #[test]
    fn echo_prompt_marks_response_visible() {
        let mut state = PamState::new();
        state.start("alice", "login", None).unwrap();
        let events = state.feed(prompt("Username: ", PromptKind::Echo, true));
        match &events[0] {
            PamEvent::Message {
                response_required,
                response_visible,
                kind,
                ..
            } => {
                assert!(*response_required);
                assert!(*response_visible);
                assert_eq!(*kind, PromptKind::Echo);
            }
            other => panic!("unexpected event {other:?}"),
        }
        assert!(state.response_visible());
    }
}
