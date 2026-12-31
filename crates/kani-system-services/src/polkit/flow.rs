// SPDX-License-Identifier: AGPL-3.0-only
//! Pure polkit identity/request/authentication-flow model.
//!
//! Mirrors the properties and signals of Quickshell's
//! `Quickshell.Services.Polkit.AuthFlow` without any D-Bus or session
//! dependency. The D-Bus agent in [`super::agent`] drives this state machine;
//! tests can exercise retries, identity selection and cancellation directly.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use kani_shell::services::polkit_pam::{PolkitRequest, PolkitResponse};
use zbus::zvariant::OwnedValue;

/// Identity kind supported by the Kani polkit agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IdentityKind {
    UnixUser,
    UnixGroup,
}

/// A polkit identity (UNIX user or group) that may authenticate a request.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PolkitIdentity {
    pub kind: IdentityKind,
    /// UID or GID depending on `kind`.
    pub id: u32,
    /// Username or group name, or numeric fallback.
    pub name: String,
    /// Full name / GECOS when available; same as `name` otherwise.
    pub display_name: String,
}

impl PolkitIdentity {
    /// Creates a UNIX user identity.
    pub fn unix_user(uid: u32, name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            kind: IdentityKind::UnixUser,
            id: uid,
            display_name: name.clone(),
            name,
        }
    }

    /// Creates a UNIX group identity.
    pub fn unix_group(gid: u32, name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            kind: IdentityKind::UnixGroup,
            id: gid,
            display_name: name.clone(),
            name,
        }
    }

    /// Overrides the display name (e.g. from passwd GECOS).
    pub fn with_display_name(mut self, display_name: impl Into<String>) -> Self {
        self.display_name = display_name.into();
        self
    }

    pub fn is_group(&self) -> bool {
        self.kind == IdentityKind::UnixGroup
    }

    /// Creates a user identity with numeric fallback names for `uid`.
    pub fn unix_user_numeric(uid: u32) -> Self {
        Self::unix_user(uid, uid.to_string())
    }

    /// Converts a polkit D-Bus identity struct `(identity_kind, a{sv})`.
    ///
    /// Unsupported identity kinds (for example netgroups) return `None` and
    /// are filtered out by the agent, matching Quickshell.
    pub fn from_dbus(
        kind: &str,
        details: &HashMap<String, OwnedValue>,
    ) -> Option<Self> {
        match kind {
            "unix-user" => {
                let uid = details
                    .get("uid")
                    .and_then(|value| u32::try_from(value).ok())?;
                Some(Self::unix_user_numeric(uid))
            }
            "unix-group" => {
                let gid = details
                    .get("gid")
                    .and_then(|value| u32::try_from(value).ok())?;
                Some(Self::unix_group(gid, gid.to_string()))
            }
            _ => None,
        }
    }

    /// Converts the identity into its polkit D-Bus struct representation.
    pub fn to_dbus(&self) -> (String, HashMap<String, OwnedValue>) {
        let mut details = HashMap::new();
        let kind = match self.kind {
            IdentityKind::UnixUser => {
                details.insert("uid".to_string(), OwnedValue::from(self.id));
                "unix-user"
            }
            IdentityKind::UnixGroup => {
                details.insert("gid".to_string(), OwnedValue::from(self.id));
                "unix-group"
            }
        };
        (kind.to_string(), details)
    }
}

impl fmt::Display for PolkitIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{} ({})", match self.kind {
            IdentityKind::UnixUser => "user",
            IdentityKind::UnixGroup => "group",
        }, self.name, self.id)
    }
}

/// An incoming polkit authentication request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthRequest {
    pub action_id: String,
    pub message: String,
    pub icon_name: String,
    pub details: BTreeMap<String, String>,
    pub cookie: String,
    pub identities: Vec<PolkitIdentity>,
}

impl AuthRequest {
    /// Converts this request into the `kani-shell` simplified model.
    pub fn to_polkit_request(&self) -> PolkitRequest {
        PolkitRequest {
            action_id: self.action_id.clone(),
            message: self.message.clone(),
            details: self.details.clone(),
            cookie: self.cookie.clone(),
            user: self.identities.first().map(|identity| identity.name.clone()),
            process_id: None,
        }
    }
}

/// Snapshot of all QML-visible `AuthFlow` properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthFlowSnapshot {
    pub message: String,
    pub icon_name: String,
    pub action_id: String,
    pub cookie: String,
    pub details: BTreeMap<String, String>,
    pub identities: Vec<PolkitIdentity>,
    pub selected_identity: Option<PolkitIdentity>,
    pub is_response_required: bool,
    pub input_prompt: String,
    pub response_visible: bool,
    pub supplementary_message: String,
    pub supplementary_is_error: bool,
    pub is_completed: bool,
    pub is_successful: bool,
    pub is_cancelled: bool,
    pub failed: bool,
}

/// Events produced by the pure flow state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthFlowEvent {
    Prompt { cookie: String, message: String, echo: bool },
    Supplementary {
        cookie: String,
        message: String,
        is_error: bool,
    },
    SelectedIdentityChanged {
        cookie: String,
        identity: Option<PolkitIdentity>,
    },
    ResponseSubmitted { cookie: String },
    AuthenticationFailed { cookie: String },
    AuthenticationSucceeded { cookie: String },
    AuthenticationCancelled { cookie: String, by_daemon: bool },
    FinishedWithError { cookie: String, message: String },
}

/// Outcome of feeding a backend `completed(gained_authorization)` event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionOutcome {
    Success,
    /// Failed attempt; Quickshell keeps the flow open, sets `failed` and
    /// restarts a fresh authentication session for the selected identity.
    Failed,
    Cancelled,
}

/// Pure `AuthFlow` state machine.
#[derive(Debug, Clone)]
pub struct AuthFlow {
    request: AuthRequest,
    selected_index: usize,
    is_response_required: bool,
    input_prompt: String,
    response_visible: bool,
    supplementary_message: String,
    supplementary_is_error: bool,
    is_completed: bool,
    is_successful: bool,
    is_cancelled: bool,
    failed: bool,
    events: Vec<AuthFlowEvent>,
    cancelled_by_daemon: Option<bool>,
}

impl AuthFlow {
    /// Creates a flow for a request with at least one supported identity.
    pub fn new(
        request: AuthRequest,
        identities: Vec<PolkitIdentity>,
    ) -> Result<Self, String> {
        if identities.is_empty() {
            return Err("no supported identities available for authentication request".into());
        }
        let mut request = request;
        request.identities = identities.clone();
        Ok(Self {
            request,
            selected_index: 0,
            is_response_required: false,
            input_prompt: String::new(),
            response_visible: false,
            supplementary_message: String::new(),
            supplementary_is_error: false,
            is_completed: false,
            is_successful: false,
            is_cancelled: false,
            failed: false,
            events: Vec::new(),
            cancelled_by_daemon: None,
        })
    }

    pub fn request(&self) -> &AuthRequest {
        &self.request
    }

    pub fn cookie(&self) -> &str {
        &self.request.cookie
    }

    pub fn identities(&self) -> &[PolkitIdentity] {
        &self.request.identities
    }

    pub fn selected_index(&self) -> usize {
        self.selected_index
    }

    pub fn selected_identity(&self) -> Option<&PolkitIdentity> {
        self.request.identities.get(self.selected_index)
    }

    pub fn is_response_required(&self) -> bool {
        self.is_response_required
    }

    pub fn is_completed(&self) -> bool {
        self.is_completed
    }

    pub fn is_successful(&self) -> bool {
        self.is_successful
    }

    pub fn is_cancelled(&self) -> bool {
        self.is_cancelled
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    pub fn snapshot(&self) -> AuthFlowSnapshot {
        AuthFlowSnapshot {
            message: self.request.message.clone(),
            icon_name: self.request.icon_name.clone(),
            action_id: self.request.action_id.clone(),
            cookie: self.request.cookie.clone(),
            details: self.request.details.clone(),
            identities: self.request.identities.clone(),
            selected_identity: self.selected_identity().cloned(),
            is_response_required: self.is_response_required,
            input_prompt: self.input_prompt.clone(),
            response_visible: self.response_visible,
            supplementary_message: self.supplementary_message.clone(),
            supplementary_is_error: self.supplementary_is_error,
            is_completed: self.is_completed,
            is_successful: self.is_successful,
            is_cancelled: self.is_cancelled,
            failed: self.failed,
        }
    }

    /// Selects an identity by index. Returns `Ok(true)` if the selection
    /// changed (the caller must abort the current session and start a new one).
    pub fn select_identity_index(&mut self, index: usize) -> Result<bool, String> {
        if index >= self.request.identities.len() {
            return Err(format!(
                "identity index {index} out of range ({} identities)",
                self.request.identities.len()
            ));
        }
        if index == self.selected_index {
            return Ok(false);
        }
        self.selected_index = index;
        self.reset_response_state();
        self.events.push(AuthFlowEvent::SelectedIdentityChanged {
            cookie: self.request.cookie.clone(),
            identity: self.selected_identity().cloned(),
        });
        Ok(true)
    }

    /// Selects an identity by value.
    pub fn select_identity(&mut self, identity: &PolkitIdentity) -> Result<bool, String> {
        let index = self
            .request
            .identities
            .iter()
            .position(|candidate| candidate == identity)
            .ok_or_else(|| "identity is not part of this authentication request".to_string())?;
        self.select_identity_index(index)
    }

    fn reset_response_state(&mut self) {
        self.is_response_required = false;
        self.input_prompt.clear();
        self.response_visible = false;
    }

    /// Backend asks for user input. `echo == false` means hidden input.
    pub fn on_request(&mut self, message: impl Into<String>, echo: bool) {
        if self.is_completed {
            return;
        }
        let message = message.into();
        self.is_response_required = true;
        self.input_prompt = message.clone();
        self.response_visible = echo;
        self.events.push(AuthFlowEvent::Prompt {
            cookie: self.request.cookie.clone(),
            message,
            echo,
        });
    }

    /// Backend reports an error message (`show-error`).
    pub fn on_show_error(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.supplementary_message = message.clone();
        self.supplementary_is_error = true;
        self.events.push(AuthFlowEvent::Supplementary {
            cookie: self.request.cookie.clone(),
            message,
            is_error: true,
        });
    }

    /// Backend reports an informational message (`show-info`).
    pub fn on_show_info(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.supplementary_message = message.clone();
        self.supplementary_is_error = false;
        self.events.push(AuthFlowEvent::Supplementary {
            cookie: self.request.cookie.clone(),
            message,
            is_error: false,
        });
    }

    /// Accepts a response when input is required, clearing the prompt state.
    pub fn submit(&mut self, value: impl Into<String>) -> Result<String, String> {
        if self.is_completed {
            return Err("authentication flow is already completed".into());
        }
        if !self.is_response_required {
            return Err("authentication flow does not require a response".into());
        }
        self.reset_response_state();
        self.events.push(AuthFlowEvent::ResponseSubmitted {
            cookie: self.request.cookie.clone(),
        });
        Ok(value.into())
    }

    /// Feeds `completed(gained_authorization)` from the backend.
    pub fn on_completed(&mut self, gained_authorization: bool) -> CompletionOutcome {
        if gained_authorization {
            self.is_completed = true;
            self.is_successful = true;
            self.is_cancelled = false;
            self.reset_response_state();
            self.events.push(AuthFlowEvent::AuthenticationSucceeded {
                cookie: self.request.cookie.clone(),
            });
            CompletionOutcome::Success
        } else if self.is_cancelled {
            self.is_completed = true;
            self.is_successful = false;
            self.reset_response_state();
            CompletionOutcome::Cancelled
        } else {
            self.failed = true;
            self.reset_response_state();
            self.events.push(AuthFlowEvent::AuthenticationFailed {
                cookie: self.request.cookie.clone(),
            });
            CompletionOutcome::Failed
        }
    }

    /// User or agent dismisses the request.
    pub fn cancel(&mut self, by_daemon: bool) {
        if self.is_completed {
            return;
        }
        self.is_cancelled = true;
        self.is_completed = true;
        self.is_successful = false;
        self.cancelled_by_daemon = Some(by_daemon);
        self.reset_response_state();
        self.events.push(AuthFlowEvent::AuthenticationCancelled {
            cookie: self.request.cookie.clone(),
            by_daemon,
        });
    }

    /// Fatal backend/authority error; the flow completes unsuccessfully.
    pub fn finish_with_error(&mut self, message: impl Into<String>) {
        if self.is_completed {
            return;
        }
        let message = message.into();
        self.failed = true;
        self.is_completed = true;
        self.is_successful = false;
        self.is_cancelled = false;
        self.supplementary_message = message.clone();
        self.supplementary_is_error = true;
        self.reset_response_state();
        self.events.push(AuthFlowEvent::FinishedWithError {
            cookie: self.request.cookie.clone(),
            message,
        });
    }

    pub fn cancelled_by_daemon(&self) -> Option<bool> {
        self.cancelled_by_daemon
    }

    /// Drains pending events in order.
    pub fn drain_events(&mut self) -> Vec<AuthFlowEvent> {
        std::mem::take(&mut self.events)
    }

    /// Maps the flow to the simplified `kani-shell` response model once
    /// completed.
    pub fn to_polkit_response(&self) -> Option<PolkitResponse> {
        if !self.is_completed {
            None
        } else if self.is_successful {
            Some(PolkitResponse::Authorized)
        } else if self.is_cancelled {
            Some(PolkitResponse::Dismissed)
        } else {
            Some(PolkitResponse::NotAuthorized)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> AuthRequest {
        let mut details = BTreeMap::new();
        details.insert("polkit.caller-pid".into(), "42".into());
        AuthRequest {
            action_id: "org.example.install".into(),
            message: "Authentication is required".into(),
            icon_name: "dialog-password".into(),
            details,
            cookie: "cookie-1".into(),
            identities: vec![
                PolkitIdentity::unix_user(1000, "alice"),
                PolkitIdentity::unix_user(0, "root"),
            ],
        }
    }

    #[test]
    fn identity_dbus_roundtrip_and_unsupported_kinds() {
        let user = PolkitIdentity::unix_user(1000, "alice");
        let (kind, details) = user.to_dbus();
        assert_eq!(kind, "unix-user");
        assert_eq!(details.get("uid").and_then(|v| u32::try_from(v).ok()), Some(1000));
        assert_eq!(PolkitIdentity::from_dbus(&kind, &details), Some(PolkitIdentity::unix_user_numeric(1000)));

        let group = PolkitIdentity::unix_group(27, "video");
        let (kind, details) = group.to_dbus();
        assert_eq!(kind, "unix-group");
        assert!(group.is_group());
        assert_eq!(
            PolkitIdentity::from_dbus(&kind, &details),
            Some(PolkitIdentity::unix_group(27, "27"))
        );

        let empty = HashMap::new();
        assert!(PolkitIdentity::from_dbus("netgroup", &empty).is_none());
        assert!(PolkitIdentity::from_dbus("unix-user", &empty).is_none());
    }

    #[test]
    fn flow_prompt_submit_failure_retry_and_success() {
        let mut flow = AuthFlow::new(request(), request().identities).unwrap();
        assert_eq!(flow.selected_identity().unwrap().name, "alice");
        assert_eq!(flow.snapshot().action_id, "org.example.install");

        flow.on_show_info("Please authenticate");
        let snap = flow.snapshot();
        assert_eq!(snap.supplementary_message, "Please authenticate");
        assert!(!snap.supplementary_is_error);

        flow.on_request("Password: ", false);
        let snap = flow.snapshot();
        assert!(snap.is_response_required);
        assert_eq!(snap.input_prompt, "Password: ");
        assert!(!snap.response_visible);

        // Wrong response: flow stays active, failed becomes true, prompt cleared.
        assert_eq!(flow.submit("wrong").unwrap(), "wrong");
        assert!(!flow.is_response_required());
        assert_eq!(flow.on_completed(false), CompletionOutcome::Failed);
        assert!(flow.failed());
        assert!(!flow.is_completed());
        assert!(!flow.is_successful());
        assert!(flow.to_polkit_response().is_none());

        // Retry succeeds.
        flow.on_request("Password: ", false);
        flow.submit("correct").unwrap();
        assert_eq!(flow.on_completed(true), CompletionOutcome::Success);
        let snap = flow.snapshot();
        assert!(snap.is_completed);
        assert!(snap.is_successful);
        assert!(snap.failed, "failed stays true after a previous failure");
        assert_eq!(flow.to_polkit_response(), Some(PolkitResponse::Authorized));

        let events = flow.drain_events();
        assert!(events.iter().any(|event| matches!(event, AuthFlowEvent::Prompt { .. })));
        assert!(events
            .iter()
            .any(|event| matches!(event, AuthFlowEvent::AuthenticationFailed { .. })));
        assert!(events
            .iter()
            .any(|event| matches!(event, AuthFlowEvent::AuthenticationSucceeded { .. })));
    }

    #[test]
    fn select_identity_resets_prompt_and_requires_restart() {
        let mut flow = AuthFlow::new(request(), request().identities).unwrap();
        flow.on_request("Password: ", false);
        assert!(!flow.select_identity_index(0).unwrap());
        assert!(flow.select_identity_index(2).is_err());
        flow.on_show_error("denied");
        assert!(flow.select_identity_index(1).unwrap());
        assert_eq!(flow.selected_identity().unwrap().name, "root");
        assert!(!flow.is_response_required());
        assert!(flow.input_prompt.is_empty()); // private but accessible in module test
        assert_eq!(flow.snapshot().supplementary_message, "denied");
        let events = flow.drain_events();
        assert!(events.iter().any(|event| matches!(
            event,
            AuthFlowEvent::SelectedIdentityChanged { identity: Some(identity), .. } if identity.name == "root"
        )));

        let selected = PolkitIdentity::unix_user(1000, "alice");
        assert!(flow.select_identity(&selected).unwrap());
        assert_eq!(flow.selected_identity().unwrap().name, "alice");
        assert!(flow.select_identity(&PolkitIdentity::unix_user(1, "other")).is_err());
    }

    #[test]
    fn cancel_error_and_invalid_transitions() {
        let mut flow = AuthFlow::new(request(), request().identities).unwrap();
        assert!(flow.submit("thing").is_err());

        flow.cancel(true);
        assert!(flow.is_completed());
        assert!(flow.is_cancelled());
        assert!(!flow.is_successful());
        assert_eq!(flow.cancelled_by_daemon(), Some(true));
        assert_eq!(flow.to_polkit_response(), Some(PolkitResponse::Dismissed));
        assert_eq!(flow.on_completed(false), CompletionOutcome::Cancelled);
        assert!(flow.drain_events().iter().any(|event| matches!(
            event,
            AuthFlowEvent::AuthenticationCancelled { by_daemon: true, .. }
        )));

        let mut flow = AuthFlow::new(request(), request().identities).unwrap();
        flow.on_request("Password: ", false);
        flow.finish_with_error("backend exploded");
        let snap = flow.snapshot();
        assert!(snap.is_completed);
        assert!(!snap.is_successful);
        assert!(!snap.is_cancelled);
        assert!(snap.failed);
        assert!(snap.supplementary_is_error);
        assert_eq!(
            snap.supplementary_message,
            "backend exploded"
        );
        assert_eq!(flow.to_polkit_response(), Some(PolkitResponse::NotAuthorized));

        // No identity -> rejected flow.
        assert!(AuthFlow::new(request(), Vec::new()).is_err());
    }

    #[test]
    fn request_converts_to_kani_shell_model() {
        let flow = AuthFlow::new(request(), request().identities).unwrap();
        let mapped = flow.request().to_polkit_request();
        assert_eq!(mapped.action_id, "org.example.install");
        assert_eq!(mapped.message, "Authentication is required");
        assert_eq!(mapped.cookie, "cookie-1");
        assert_eq!(mapped.user.as_deref(), Some("alice"));
        assert_eq!(mapped.details.get("polkit.caller-pid").map(String::as_str), Some("42"));
    }
}
