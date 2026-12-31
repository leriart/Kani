// SPDX-License-Identifier: AGPL-3.0-only
//! Authentication backends for the polkit agent.
//!
//! The agent never calls PAM or prompts users itself. It drives a
//! [`PolkitAuthSession`] created by a [`PolkitBackendFactory`]:
//! * [`PamPolkitBackendFactory`] spawns the external PAM helper from the
//!   `pam` module (never libpam in-process).
//! * [`ScriptedPolkitBackend`] is a deterministic backend for pure/isolated
//!   tests and headless shells.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::pam::{
    DEFAULT_PAM_TIMEOUT, PamConversation, PamEvent, PamTransport, ProcessPamTransport,
};

use super::flow::{AuthRequest, PolkitIdentity};

/// Events a backend session emits to the agent worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthBackendEvent {
    /// Prompt the user for input; `echo == false` hides the response.
    Request { message: String, echo: bool },
    /// Display an error message in the supplementary area.
    ShowError(String),
    /// Display an informational message in the supplementary area.
    ShowInfo(String),
    /// Session finished; `true` means authorization was gained.
    Completed(bool),
}

/// One authentication attempt for a selected identity.
///
/// Implementations are driven from the agent worker thread. `poll` must not
/// block longer than `timeout`; returning `Ok(None)` means "nothing yet".
pub trait PolkitAuthSession: Send {
    /// Starts the backend conversation (spawns PAM session, etc.).
    fn initiate(&mut self) -> Result<(), String>;
    /// Sends a user response to the latest [`AuthBackendEvent::Request`].
    fn respond(&mut self, value: &str) -> Result<(), String>;
    /// Cancels the session and frees resources. Must be idempotent.
    fn cancel(&mut self);
    /// Waits up to `timeout` for the next event.
    fn poll(&mut self, timeout: Duration) -> Result<Option<AuthBackendEvent>, String>;
}

/// Factory creating one [`PolkitAuthSession`] per authentication attempt.
pub trait PolkitBackendFactory: Send {
    fn create_session(
        &mut self,
        request: &AuthRequest,
        identity: &PolkitIdentity,
    ) -> Result<Box<dyn PolkitAuthSession>, String>;
}

/// PAM-backed polkit authentication using the external helper subprocess.
///
/// The helper is spawned only when a polkit request starts; construction has
/// no side effects. `service` defaults to `polkit-1` and the helper path is
/// resolved from `KANI_PAM_HELPER` (or `kani-pam-helper` in `PATH`).
pub struct PamPolkitBackendFactory {
    helper: PathBuf,
    helper_args: Vec<OsString>,
    service: String,
    config_dir: Option<String>,
    timeout: Duration,
}

impl PamPolkitBackendFactory {
    pub fn new(helper: impl Into<PathBuf>) -> Self {
        Self {
            helper: helper.into(),
            helper_args: Vec::new(),
            service: "polkit-1".into(),
            config_dir: None,
            timeout: DEFAULT_PAM_TIMEOUT,
        }
    }

    /// Reads `KANI_PAM_HELPER`/`KANI_PAM_SERVICE` without spawning anything.
    pub fn from_env() -> Self {
        let helper = std::env::var_os("KANI_PAM_HELPER")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("kani-pam-helper"));
        let mut factory = Self::new(helper);
        if let Ok(service) = std::env::var("KANI_PAM_SERVICE") {
            if !service.is_empty() {
                factory.service = service;
            }
        }
        factory
    }

    pub fn with_args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.helper_args = args.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_service(mut self, service: impl Into<String>) -> Self {
        self.service = service.into();
        self
    }

    pub fn with_config_dir(mut self, config_dir: Option<String>) -> Self {
        self.config_dir = config_dir;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

/// A PAM conversation exposed as a polkit backend session.
pub struct PamPolkitSession {
    transport: Option<ProcessPamTransport>,
    user: String,
    service: String,
    config_dir: Option<String>,
    timeout: Duration,
    conversation: Option<PamConversation<ProcessPamTransport>>,
}

impl PolkitAuthSession for PamPolkitSession {
    fn initiate(&mut self) -> Result<(), String> {
        if self.conversation.is_some() {
            return Err("PAM session already initiated".into());
        }
        let transport = self
            .transport
            .take()
            .ok_or_else(|| "PAM transport unavailable".to_string())?;
        let mut conversation = PamConversation::with_timeout(transport, self.timeout);
        conversation
            .start(self.user.clone(), self.service.clone(), self.config_dir.clone())
            .map_err(|err| err.to_string())?;
        self.conversation = Some(conversation);
        Ok(())
    }

    fn respond(&mut self, value: &str) -> Result<(), String> {
        self.conversation
            .as_mut()
            .ok_or_else(|| "PAM session not initiated".to_string())?
            .respond(value.to_string())
            .map_err(|err| err.to_string())
    }

    fn cancel(&mut self) {
        if let Some(conversation) = self.conversation.as_mut() {
            conversation.abort();
        } else if let Some(transport) = self.transport.as_mut() {
            transport.abort();
        }
    }

    fn poll(&mut self, timeout: Duration) -> Result<Option<AuthBackendEvent>, String> {
        let conversation = self
            .conversation
            .as_mut()
            .ok_or_else(|| "PAM session not initiated".to_string())?;
        let deadline = Instant::now() + timeout;
        loop {
            match conversation.try_next_event() {
                Ok(Some(PamEvent::Message {
                    text,
                    response_required,
                    response_visible,
                    is_error,
                    ..
                })) => {
                    if response_required {
                        return Ok(Some(AuthBackendEvent::Request {
                            message: text,
                            echo: response_visible,
                        }));
                    }
                    return Ok(Some(if is_error {
                        AuthBackendEvent::ShowError(text)
                    } else {
                        AuthBackendEvent::ShowInfo(text)
                    }));
                }
                Ok(Some(PamEvent::Completed(result))) => {
                    return Ok(Some(AuthBackendEvent::Completed(result.is_success())));
                }
                Ok(Some(PamEvent::Error(error))) => return Err(error.to_string()),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        return Ok(None);
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(error) => return Err(error.to_string()),
            }
        }
    }
}

impl PolkitBackendFactory for PamPolkitBackendFactory {
    fn create_session(
        &mut self,
        _request: &AuthRequest,
        identity: &PolkitIdentity,
    ) -> Result<Box<dyn PolkitAuthSession>, String> {
        let mut command = std::process::Command::new(&self.helper);
        command.args(&self.helper_args);
        let transport = ProcessPamTransport::spawn_command(command).map_err(|err| err.to_string())?;
        Ok(Box::new(PamPolkitSession {
            transport: Some(transport),
            user: identity.name.clone(),
            service: self.service.clone(),
            config_dir: self.config_dir.clone(),
            timeout: self.timeout,
            conversation: None,
        }))
    }
}

/// Script for one [`ScriptedPolkitBackend`] session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptedSessionScript {
    pub initial: VecDeque<AuthBackendEvent>,
    pub responses: VecDeque<VecDeque<AuthBackendEvent>>,
}

impl ScriptedSessionScript {
    pub fn new(initial: impl IntoIterator<Item = AuthBackendEvent>) -> Self {
        Self {
            initial: initial.into_iter().collect(),
            responses: VecDeque::new(),
        }
    }

    /// Adds the events produced after the next `respond` call.
    pub fn on_response(
        mut self,
        events: impl IntoIterator<Item = AuthBackendEvent>,
    ) -> Self {
        self.responses.push_back(events.into_iter().collect());
        self
    }
}

/// Observable state of the scripted backend.
#[derive(Debug, Default)]
pub struct ScriptedState {
    scripts: VecDeque<ScriptedSessionScript>,
    /// `(identity name, cookie)` for every session created.
    pub created: Vec<(String, String)>,
    /// Every response passed to a session.
    pub responses: Vec<String>,
    /// Number of sessions cancelled.
    pub cancelled: usize,
}

/// Deterministic scripted backend for unit and isolated-bus tests.
#[derive(Clone, Default)]
pub struct ScriptedPolkitBackend {
    state: Arc<Mutex<ScriptedState>>,
}

impl ScriptedPolkitBackend {
    pub fn new(scripts: impl IntoIterator<Item = ScriptedSessionScript>) -> Self {
        Self {
            state: Arc::new(Mutex::new(ScriptedState {
                scripts: scripts.into_iter().collect(),
                ..ScriptedState::default()
            })),
        }
    }

    pub fn state(&self) -> Arc<Mutex<ScriptedState>> {
        self.state.clone()
    }
}

struct ScriptedSession {
    pending: VecDeque<AuthBackendEvent>,
    responses: VecDeque<VecDeque<AuthBackendEvent>>,
    state: Arc<Mutex<ScriptedState>>,
}

impl PolkitAuthSession for ScriptedSession {
    fn initiate(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn respond(&mut self, value: &str) -> Result<(), String> {
        self.state
            .lock()
            .expect("scripted backend lock poisoned")
            .responses
            .push(value.to_string());
        if let Some(events) = self.responses.pop_front() {
            self.pending.extend(events);
        }
        Ok(())
    }

    fn cancel(&mut self) {
        self.state
            .lock()
            .expect("scripted backend lock poisoned")
            .cancelled += 1;
        self.pending.clear();
    }

    fn poll(&mut self, _timeout: Duration) -> Result<Option<AuthBackendEvent>, String> {
        Ok(self.pending.pop_front())
    }
}

impl PolkitBackendFactory for ScriptedPolkitBackend {
    fn create_session(
        &mut self,
        request: &AuthRequest,
        identity: &PolkitIdentity,
    ) -> Result<Box<dyn PolkitAuthSession>, String> {
        let script = {
            let mut state = self.state.lock().expect("scripted backend lock poisoned");
            state
                .created
                .push((identity.name.clone(), request.cookie.clone()));
            state.scripts.pop_front().unwrap_or_default()
        };
        Ok(Box::new(ScriptedSession {
            pending: script.initial,
            responses: script.responses,
            state: self.state.clone(),
        }))
    }
}
