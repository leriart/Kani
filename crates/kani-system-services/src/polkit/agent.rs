// SPDX-License-Identifier: AGPL-3.0-only
//! zbus 5 polkit authentication agent.
//!
//! [`PolkitAgent::connect`] serves `org.freedesktop.PolicyKit1.AuthenticationAgent`
//! at an object path and explicitly registers it with
//! `org.freedesktop.PolicyKit1.Authority` (preferring
//! `RegisterAuthenticationAgentWithOptions`, falling back to
//! `RegisterAuthenticationAgent` on older authorities).
//!
//! Threading/executor model:
//! * No connection is opened at construction; callers pass an existing
//!   [`zbus::Connection`].
//! * The D-Bus interface is served on the connection's own executor. Incoming
//!   `BeginAuthentication` calls are forwarded to a dedicated
//!   `kani-polkit-agent` worker thread over a channel; the method future waits
//!   on an async oneshot until the flow succeeds, fails fatally or is
//!   cancelled, mirroring the polkit protocol.
//! * The worker owns the [`PolkitBackendFactory`] and drives the current
//!   authentication session with short polls. It reports success through an
//!   [`AuthorityResponder`] (by default `AuthenticationAgentResponse2`) before
//!   completing `BeginAuthentication`.
//! * Host-facing methods (`submit`, `cancel`, `select_identity`) and
//!   `next_event` are synchronous and safe to call from the shell thread.
//!
//! Limitation: real polkit only accepts `AuthenticationAgentResponse2` from a
//! privileged (root) helper. The default responder is useful with mocks,
//! custom authorities and development builds; production deployments should
//! supply a responder backed by a privileged helper (or route authentication
//! through `polkit-agent-helper-1`). See the crate README.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use async_channel as achannel;
use zbus::zvariant::{DynamicTuple, OwnedValue};

use super::backend::{AuthBackendEvent, PolkitAuthSession, PolkitBackendFactory};
use super::flow::{
    AuthFlow, AuthFlowSnapshot, AuthRequest, CompletionOutcome, PolkitIdentity,
};

pub const POLKIT_SERVICE: &str = "org.freedesktop.PolicyKit1";
pub const POLKIT_AUTHORITY_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
pub const POLKIT_AUTHORITY_INTERFACE: &str = "org.freedesktop.PolicyKit1.Authority";
pub const POLKIT_AGENT_INTERFACE: &str = "org.freedesktop.PolicyKit1.AuthenticationAgent";
pub const DEFAULT_AGENT_PATH: &str = "/org/kani/PolicyKit1/AuthenticationAgent";

/// Errors returned by the polkit agent, proxies and host API.
#[derive(Debug)]
pub enum PolkitError {
    Dbus(zbus::Error),
    InvalidArgument(String),
    InvalidState(String),
    NotFound(String),
    Cancelled(String),
    Backend(String),
    Registration(String),
}

impl fmt::Display for PolkitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PolkitError::Dbus(err) => write!(f, "D-Bus error: {err}"),
            PolkitError::InvalidArgument(message) => write!(f, "invalid argument: {message}"),
            PolkitError::InvalidState(message) => write!(f, "invalid state: {message}"),
            PolkitError::NotFound(message) => write!(f, "not found: {message}"),
            PolkitError::Cancelled(message) => write!(f, "cancelled: {message}"),
            PolkitError::Backend(message) => write!(f, "polkit backend error: {message}"),
            PolkitError::Registration(message) => write!(f, "polkit registration error: {message}"),
        }
    }
}

impl std::error::Error for PolkitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PolkitError::Dbus(err) => Some(err),
            _ => None,
        }
    }
}

impl From<zbus::Error> for PolkitError {
    fn from(err: zbus::Error) -> Self {
        PolkitError::Dbus(err)
    }
}

impl From<zbus::fdo::Error> for PolkitError {
    fn from(err: zbus::fdo::Error) -> Self {
        PolkitError::Dbus(err.into())
    }
}

pub type PolkitResult<T> = std::result::Result<T, PolkitError>;

/// D-Bus error returned by the `AuthenticationAgent` object.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Cancelled(String),
    Failed(String),
}

fn owned_string(value: &str) -> OwnedValue {
    OwnedValue::try_from(zbus::zvariant::Value::from(value.to_string()))
        .expect("a string is always representable as a D-Bus value")
}

/// Polkit subject passed to registration/unregistration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolkitSubject {
    UnixSession { session_id: String },
    UnixProcess { pid: u32, start_time: u64, uid: u32 },
    SystemBusName { name: String },
}

impl PolkitSubject {
    pub fn unix_session(session_id: impl Into<String>) -> Self {
        PolkitSubject::UnixSession {
            session_id: session_id.into(),
        }
    }

    pub fn system_bus_name(name: impl Into<String>) -> Self {
        PolkitSubject::SystemBusName { name: name.into() }
    }

    pub fn unix_process(pid: u32, start_time: u64, uid: u32) -> Self {
        PolkitSubject::UnixProcess {
            pid,
            start_time,
            uid,
        }
    }

    /// Subject describing the current process (pid, /proc start-time, uid).
    pub fn current_process() -> Self {
        PolkitSubject::UnixProcess {
            pid: std::process::id(),
            start_time: proc_start_time().unwrap_or(0),
            uid: current_uid(),
        }
    }

    /// Uses `XDG_SESSION_ID` when set, otherwise the current process.
    pub fn from_env_or_current() -> Self {
        if let Ok(session_id) = std::env::var("XDG_SESSION_ID") {
            if !session_id.is_empty() {
                return PolkitSubject::unix_session(session_id);
            }
        }
        Self::current_process()
    }

    pub fn kind(&self) -> &'static str {
        match self {
            PolkitSubject::UnixSession { .. } => "unix-session",
            PolkitSubject::UnixProcess { .. } => "unix-process",
            PolkitSubject::SystemBusName { .. } => "system-bus-name",
        }
    }

    /// Converts the subject into `(subject_kind, subject_details)`.
    pub fn to_dbus(&self) -> (String, HashMap<String, OwnedValue>) {
        let mut details = HashMap::new();
        match self {
            PolkitSubject::UnixSession { session_id } => {
                details.insert("session-id".to_string(), owned_string(session_id));
            }
            PolkitSubject::UnixProcess {
                pid,
                start_time,
                uid,
            } => {
                details.insert("pid".to_string(), OwnedValue::from(*pid));
                details.insert("start-time".to_string(), OwnedValue::from(*start_time));
                details.insert("uid".to_string(), OwnedValue::from(*uid));
            }
            PolkitSubject::SystemBusName { name } => {
                details.insert("name".to_string(), owned_string(name));
            }
        }
        (self.kind().to_string(), details)
    }
}

/// Returns the real uid of the current process without unsafe code.
pub fn current_uid() -> u32 {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                if let Some(uid) = rest.split_whitespace().next().and_then(|v| v.parse::<u32>().ok())
                {
                    return uid;
                }
            }
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(metadata) = std::fs::metadata("/proc/self") {
            return metadata.uid();
        }
    }
    0
}

fn proc_start_time() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let close = stat.rfind(')')?;
    let rest = &stat[close + 1..];
    rest.split_whitespace().nth(19)?.parse::<u64>().ok()
}

/// Configuration for the polkit agent object and authority registration.
#[derive(Debug, Clone)]
pub struct PolkitAgentConfig {
    pub object_path: String,
    pub locale: String,
    pub subject: PolkitSubject,
    /// UID passed to `AuthenticationAgentResponse2`.
    pub uid: u32,
    /// Extra options for `RegisterAuthenticationAgentWithOptions`.
    pub options: HashMap<String, OwnedValue>,
}

impl Default for PolkitAgentConfig {
    fn default() -> Self {
        Self {
            object_path: DEFAULT_AGENT_PATH.to_string(),
            locale: "C".to_string(),
            subject: PolkitSubject::current_process(),
            uid: current_uid(),
            options: HashMap::new(),
        }
    }
}

impl PolkitAgentConfig {
    pub fn new(subject: PolkitSubject) -> Self {
        Self {
            subject,
            ..Self::default()
        }
    }

    /// Configures a session-scoped agent (`unix-session` subject).
    pub fn session(session_id: impl Into<String>) -> Self {
        Self::new(PolkitSubject::unix_session(session_id))
    }

    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.object_path = path.into();
        self
    }

    pub fn with_locale(mut self, locale: impl Into<String>) -> Self {
        self.locale = locale.into();
        self
    }

    pub fn with_uid(mut self, uid: u32) -> Self {
        self.uid = uid;
        self
    }

    /// Sets the `fallback` registration option used by polkit for fallback
    /// agents.
    pub fn with_fallback(mut self, fallback: bool) -> Self {
        self.options
            .insert("fallback".to_string(), OwnedValue::from(fallback));
        self
    }
}

/// Component that reports a successful authentication to the polkit daemon.
pub trait AuthorityResponder: Send {
    fn report_success(
        &mut self,
        uid: u32,
        cookie: &str,
        identity: &PolkitIdentity,
    ) -> Result<(), String>;
}

/// Default responder calling `AuthenticationAgentResponse2` on the authority.
pub struct ZbusAuthorityResponder {
    connection: zbus::Connection,
}

impl ZbusAuthorityResponder {
    pub fn new(connection: zbus::Connection) -> Self {
        Self { connection }
    }
}

impl AuthorityResponder for ZbusAuthorityResponder {
    fn report_success(
        &mut self,
        uid: u32,
        cookie: &str,
        identity: &PolkitIdentity,
    ) -> Result<(), String> {
        let connection = self.connection.clone();
        let cookie = cookie.to_string();
        let identity = identity.to_dbus();
        zbus::block_on(async move {
            connection
                .call_method(
                    Some(POLKIT_SERVICE),
                    POLKIT_AUTHORITY_PATH,
                    Some(POLKIT_AUTHORITY_INTERFACE),
                    "AuthenticationAgentResponse2",
                    &DynamicTuple((uid, cookie, identity)),
                )
                .await
                .map(|_| ())
                .map_err(|err| err.to_string())
        })
    }
}

/// Events delivered to the shell/QML side of [`PolkitAgent`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolkitEvent {
    RequestStarted { flow: AuthFlowSnapshot },
    Prompt { cookie: String, message: String, echo: bool },
    Supplementary { cookie: String, message: String, is_error: bool },
    FlowChanged { flow: AuthFlowSnapshot },
    AuthenticationFailed { flow: AuthFlowSnapshot },
    AuthenticationSucceeded { flow: AuthFlowSnapshot },
    AuthenticationCancelled { flow: AuthFlowSnapshot, by_daemon: bool },
    AuthenticationError { flow: AuthFlowSnapshot, message: String },
    QueueChanged { pending: usize },
    RegistrationChanged { registered: bool },
}

#[derive(Debug)]
enum AgentCompletion {
    Success,
    Cancelled(String),
    Failed(String),
}

impl AgentCompletion {
    fn into_result(self) -> Result<(), AgentError> {
        match self {
            AgentCompletion::Success => Ok(()),
            AgentCompletion::Cancelled(reason) => Err(AgentError::Cancelled(reason)),
            AgentCompletion::Failed(reason) => Err(AgentError::Failed(reason)),
        }
    }
}

enum WorkerCommand {
    Begin {
        request: AuthRequest,
        completion: achannel::Sender<AgentCompletion>,
    },
    Submit {
        cookie: Option<String>,
        value: String,
    },
    SelectIdentity {
        cookie: Option<String>,
        index: usize,
    },
    Cancel {
        by_daemon: bool,
        cookie: Option<String>,
    },
    Shutdown,
}

#[derive(Debug, Default)]
struct AgentView {
    registered: bool,
    flow: Option<AuthFlowSnapshot>,
    active_cookie: Option<String>,
    queued_cookies: Vec<String>,
}

struct AuthenticationAgentIface {
    command_tx: Mutex<Sender<WorkerCommand>>,
    view: Arc<Mutex<AgentView>>,
}

impl AuthenticationAgentIface {
    fn lock_view(&self) -> std::sync::MutexGuard<'_, AgentView> {
        self.view.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[zbus::interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl AuthenticationAgentIface {
    #[allow(clippy::too_many_arguments)]
    async fn begin_authentication(
        &self,
        action_id: String,
        message: String,
        icon_name: String,
        details: HashMap<String, String>,
        cookie: String,
        identities: Vec<(String, HashMap<String, OwnedValue>)>,
    ) -> Result<(), AgentError> {
        let mut supported = Vec::new();
        for (kind, identity_details) in &identities {
            if let Some(identity) = PolkitIdentity::from_dbus(kind, identity_details) {
                if !supported.contains(&identity) {
                    supported.push(identity);
                }
            }
        }
        if supported.is_empty() {
            return Err(AgentError::Failed(
                "no supported identities available for authentication request".into(),
            ));
        }
        let request = AuthRequest {
            action_id,
            message,
            icon_name,
            details: details.into_iter().collect(),
            cookie,
            identities: supported,
        };
        let (completion_tx, completion_rx) = achannel::bounded(1);
        {
            let sender = self
                .command_tx
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if sender
                .send(WorkerCommand::Begin {
                    request,
                    completion: completion_tx,
                })
                .is_err()
            {
                return Err(AgentError::Failed("polkit agent worker stopped".into()));
            }
        }
        match completion_rx.recv().await {
            Ok(completion) => completion.into_result(),
            Err(_) => Err(AgentError::Failed(
                "polkit authentication request was dropped".into(),
            )),
        }
    }

    async fn cancel_authentication(&self, cookie: String) -> Result<(), AgentError> {
        let known = {
            let view = self.lock_view();
            view.active_cookie.as_deref() == Some(cookie.as_str())
                || view.queued_cookies.iter().any(|queued| queued == &cookie)
        };
        if !known {
            return Err(AgentError::Failed(format!(
                "No pending authentication request for cookie '{cookie}'"
            )));
        }
        let sender = self
            .command_tx
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        sender
            .send(WorkerCommand::Cancel {
                by_daemon: true,
                cookie: Some(cookie),
            })
            .map_err(|_| AgentError::Failed("polkit agent worker stopped".into()))
    }
}

struct PendingRequest {
    request: AuthRequest,
    completion: achannel::Sender<AgentCompletion>,
}

struct ActiveFlow {
    flow: AuthFlow,
    completion: achannel::Sender<AgentCompletion>,
    session: Option<Box<dyn PolkitAuthSession>>,
}

struct Worker {
    config: PolkitAgentConfig,
    factory: Box<dyn PolkitBackendFactory>,
    responder: Box<dyn AuthorityResponder>,
    commands: Receiver<WorkerCommand>,
    events: Sender<PolkitEvent>,
    view: Arc<Mutex<AgentView>>,
    queue: VecDeque<PendingRequest>,
    active: Option<ActiveFlow>,
}

impl Worker {
    #[allow(clippy::too_many_arguments)]
    fn new(
        config: PolkitAgentConfig,
        factory: Box<dyn PolkitBackendFactory>,
        responder: Box<dyn AuthorityResponder>,
        commands: Receiver<WorkerCommand>,
        events: Sender<PolkitEvent>,
        view: Arc<Mutex<AgentView>>,
    ) -> Self {
        Self {
            config,
            factory,
            responder,
            commands,
            events,
            view,
            queue: VecDeque::new(),
            active: None,
        }
    }

    fn emit(&self, event: PolkitEvent) {
        let _ = self.events.send(event);
    }

    fn emit_queue(&self) {
        self.emit(PolkitEvent::QueueChanged {
            pending: self.queue.len(),
        });
    }

    fn update_view(&self) {
        let flow = self.active.as_ref().map(|active| active.flow.snapshot());
        let active_cookie = self
            .active
            .as_ref()
            .map(|active| active.flow.cookie().to_string());
        let queued_cookies = self
            .queue
            .iter()
            .map(|pending| pending.request.cookie.clone())
            .collect();
        let mut view = self
            .view
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        view.flow = flow;
        view.active_cookie = active_cookie;
        view.queued_cookies = queued_cookies;
    }

    fn start_next(&mut self) {
        loop {
            let Some(pending) = self.queue.pop_front() else {
                self.update_view();
                self.emit_queue();
                return;
            };
            let identities = pending.request.identities.clone();
            let flow = match AuthFlow::new(pending.request, identities) {
                Ok(flow) => flow,
                Err(message) => {
                    let _ = pending
                        .completion
                        .try_send(AgentCompletion::Failed(message));
                    continue;
                }
            };
            let request = flow.request().clone();
            let selected = flow.selected_identity().cloned();
            let mut active = ActiveFlow {
                flow,
                completion: pending.completion,
                session: None,
            };
            let session_result = match selected {
                Some(identity) => self.factory.create_session(&request, &identity),
                None => Err("no supported identity selected".into()),
            };
            match session_result {
                Ok(mut session) => match session.initiate() {
                    Ok(()) => {
                        active.session = Some(session);
                        let snapshot = active.flow.snapshot();
                        self.active = Some(active);
                        self.update_view();
                        self.emit(PolkitEvent::RequestStarted {
                            flow: snapshot.clone(),
                        });
                        self.emit(PolkitEvent::FlowChanged { flow: snapshot });
                        self.emit_queue();
                        return;
                    }
                    Err(message) => {
                        active.flow.finish_with_error(message.clone());
                        let snapshot = active.flow.snapshot();
                        let _ = active
                            .completion
                            .try_send(AgentCompletion::Failed(message.clone()));
                        self.emit(PolkitEvent::AuthenticationError {
                            flow: snapshot.clone(),
                            message,
                        });
                        self.emit(PolkitEvent::FlowChanged { flow: snapshot });
                        continue;
                    }
                },
                Err(message) => {
                    active.flow.finish_with_error(message.clone());
                    let snapshot = active.flow.snapshot();
                    let _ = active
                        .completion
                        .try_send(AgentCompletion::Failed(message.clone()));
                    self.emit(PolkitEvent::AuthenticationError {
                        flow: snapshot.clone(),
                        message,
                    });
                    self.emit(PolkitEvent::FlowChanged { flow: snapshot });
                    continue;
                }
            }
        }
    }

    fn spawn_session_for(&mut self, active: &mut ActiveFlow) -> Result<(), String> {
        if let Some(mut old) = active.session.take() {
            old.cancel();
        }
        let request = active.flow.request().clone();
        let selected = active
            .flow
            .selected_identity()
            .cloned()
            .ok_or_else(|| "no supported identity selected".to_string())?;
        let mut session = self.factory.create_session(&request, &selected)?;
        session.initiate()?;
        active.session = Some(session);
        Ok(())
    }

    fn fail_active(&mut self, mut active: ActiveFlow, message: String) {
        active.flow.finish_with_error(message.clone());
        let snapshot = active.flow.snapshot();
        if let Some(mut session) = active.session.take() {
            session.cancel();
        }
        self.update_view();
        self.emit(PolkitEvent::AuthenticationError {
            flow: snapshot.clone(),
            message: message.clone(),
        });
        self.emit(PolkitEvent::FlowChanged { flow: snapshot });
        let _ = active
            .completion
            .try_send(AgentCompletion::Failed(message));
        self.start_next();
    }

    fn handle_backend_event(&mut self, event: AuthBackendEvent) {
        let Some(mut active) = self.active.take() else {
            return;
        };
        let cookie = active.flow.cookie().to_string();
        let mut events = Vec::new();
        let mut finish: Option<AgentCompletion> = None;
        let mut restart = false;

        match event {
            AuthBackendEvent::Request { message, echo } => {
                active.flow.on_request(message.clone(), echo);
                events.push(PolkitEvent::Prompt {
                    cookie: cookie.clone(),
                    message,
                    echo,
                });
                events.push(PolkitEvent::FlowChanged {
                    flow: active.flow.snapshot(),
                });
            }
            AuthBackendEvent::ShowError(message) => {
                active.flow.on_show_error(message.clone());
                events.push(PolkitEvent::Supplementary {
                    cookie: cookie.clone(),
                    message,
                    is_error: true,
                });
                events.push(PolkitEvent::FlowChanged {
                    flow: active.flow.snapshot(),
                });
            }
            AuthBackendEvent::ShowInfo(message) => {
                active.flow.on_show_info(message.clone());
                events.push(PolkitEvent::Supplementary {
                    cookie: cookie.clone(),
                    message,
                    is_error: false,
                });
                events.push(PolkitEvent::FlowChanged {
                    flow: active.flow.snapshot(),
                });
            }
            AuthBackendEvent::Completed(true) => {
                let identity = active.flow.selected_identity().cloned();
                let responder_result = match identity {
                    Some(identity) => self
                        .responder
                        .report_success(self.config.uid, &cookie, &identity),
                    None => Err("no selected identity".into()),
                };
                match responder_result {
                    Ok(()) => {
                        let _ = active.flow.on_completed(true);
                        let snapshot = active.flow.snapshot();
                        events.push(PolkitEvent::FlowChanged {
                            flow: snapshot.clone(),
                        });
                        events.push(PolkitEvent::AuthenticationSucceeded {
                            flow: snapshot,
                        });
                        finish = Some(AgentCompletion::Success);
                    }
                    Err(message) => {
                        let full = format!(
                            "failed to report authentication result to polkit: {message}"
                        );
                        active.flow.finish_with_error(full.clone());
                        let snapshot = active.flow.snapshot();
                        events.push(PolkitEvent::AuthenticationError {
                            flow: snapshot.clone(),
                            message: full.clone(),
                        });
                        events.push(PolkitEvent::FlowChanged { flow: snapshot });
                        finish = Some(AgentCompletion::Failed(full));
                    }
                }
            }
            AuthBackendEvent::Completed(false) => match active.flow.on_completed(false) {
                CompletionOutcome::Failed => {
                    let snapshot = active.flow.snapshot();
                    events.push(PolkitEvent::AuthenticationFailed {
                        flow: snapshot.clone(),
                    });
                    events.push(PolkitEvent::FlowChanged { flow: snapshot });
                    restart = true;
                }
                CompletionOutcome::Cancelled => {
                    let snapshot = active.flow.snapshot();
                    events.push(PolkitEvent::AuthenticationCancelled {
                        flow: snapshot,
                        by_daemon: false,
                    });
                    finish = Some(AgentCompletion::Cancelled(
                        "authentication cancelled".into(),
                    ));
                }
                CompletionOutcome::Success => {
                    let snapshot = active.flow.snapshot();
                    events.push(PolkitEvent::AuthenticationSucceeded {
                        flow: snapshot,
                    });
                    finish = Some(AgentCompletion::Success);
                }
            },
        }

        if restart {
            // The failed session already completed; drop it without an
            // additional cancel before starting a fresh attempt.
            active.session = None;
            if let Err(message) = self.spawn_session_for(&mut active) {
                active.flow.finish_with_error(message.clone());
                let snapshot = active.flow.snapshot();
                events.push(PolkitEvent::AuthenticationError {
                    flow: snapshot.clone(),
                    message: message.clone(),
                });
                events.push(PolkitEvent::FlowChanged { flow: snapshot });
                finish = Some(AgentCompletion::Failed(message));
            }
        }

        if let Some(completion) = finish {
            // The active flow is no longer present; update the shared view
            // before publishing terminal events so a host reacting to an
            // event never observes stale state.
            self.update_view();
            for event in events {
                self.emit(event);
            }
            let _ = active.completion.try_send(completion);
            self.start_next();
        } else {
            self.active = Some(active);
            self.update_view();
            for event in events {
                self.emit(event);
            }
        }
    }

    fn handle_fatal_error(&mut self, message: String) {
        if let Some(active) = self.active.take() {
            self.fail_active(active, message);
        }
    }

    fn submit(&mut self, cookie: Option<String>, value: String) {
        if let Some(cookie) = cookie.as_deref() {
            if self.active.as_ref().map(|active| active.flow.cookie()) != Some(cookie) {
                return;
            }
        }
        let Some(mut active) = self.active.take() else {
            return;
        };
        let mut fatal = None;
        let mut events = Vec::new();
        match active.flow.submit(value) {
            Ok(value) => {
                let result = active
                    .session
                    .as_mut()
                    .ok_or_else(|| "no active backend session".to_string())
                    .and_then(|session| session.respond(&value));
                if let Err(message) = result {
                    fatal = Some(message);
                } else {
                    events.push(PolkitEvent::FlowChanged {
                        flow: active.flow.snapshot(),
                    });
                }
            }
            Err(_) => {}
        }
        if let Some(message) = fatal {
            for event in events {
                self.emit(event);
            }
            self.fail_active(active, message);
        } else {
            self.active = Some(active);
            self.update_view();
            for event in events {
                self.emit(event);
            }
        }
    }

    fn select_identity(&mut self, cookie: Option<String>, index: usize) {
        if let Some(cookie) = cookie.as_deref() {
            if self.active.as_ref().map(|active| active.flow.cookie()) != Some(cookie) {
                return;
            }
        }
        let Some(mut active) = self.active.take() else {
            return;
        };
        match active.flow.select_identity_index(index) {
            Ok(true) => {
                let restart_result = self.spawn_session_for(&mut active);
                match restart_result {
                    Ok(()) => {
                        let snapshot = active.flow.snapshot();
                        self.active = Some(active);
                        self.update_view();
                        self.emit(PolkitEvent::FlowChanged { flow: snapshot });
                    }
                    Err(message) => {
                        self.fail_active(active, message);
                    }
                }
            }
            _ => {
                self.active = Some(active);
            }
        }
    }

    fn cancel(&mut self, by_daemon: bool, cookie: Option<String>) {
        let matches_active = self.active.as_ref().is_some_and(|active| {
            cookie
                .as_deref()
                .map_or(true, |cookie| cookie == active.flow.cookie())
        });
        if matches_active {
            let Some(mut active) = self.active.take() else {
                return;
            };
            active.flow.cancel(by_daemon);
            if let Some(mut session) = active.session.take() {
                session.cancel();
            }
            let snapshot = active.flow.snapshot();
            // Active flow was taken; update shared view before emitting.
            self.update_view();
            self.emit(PolkitEvent::FlowChanged {
                flow: snapshot.clone(),
            });
            self.emit(PolkitEvent::AuthenticationCancelled {
                flow: snapshot,
                by_daemon,
            });
            let reason = if by_daemon {
                "authentication request cancelled by polkit daemon"
            } else {
                "authentication request cancelled by user"
            };
            let _ = active
                .completion
                .try_send(AgentCompletion::Cancelled(reason.into()));
            self.start_next();
            return;
        }
        if let Some(cookie) = cookie {
            if let Some(position) = self
                .queue
                .iter()
                .position(|pending| pending.request.cookie == cookie)
            {
                if let Some(pending) = self.queue.remove(position) {
                    let _ = pending.completion.try_send(AgentCompletion::Cancelled(
                        "authentication request cancelled by polkit daemon".into(),
                    ));
                }
                self.update_view();
                self.emit_queue();
            }
        }
    }

    fn poll_active(&mut self) {
        let result = match self.active.as_mut() {
            Some(active) => match active.session.as_mut() {
                Some(session) => session
                    .poll(Duration::from_millis(5))
                    .map_err(|message| (message, active.flow.snapshot())),
                None => Ok(None),
            },
            None => Ok(None),
        };
        match result {
            Ok(Some(event)) => self.handle_backend_event(event),
            Ok(None) => {}
            Err((message, _snapshot)) => self.handle_fatal_error(message),
        }
    }

    fn shutdown(&mut self) {
        if let Some(mut active) = self.active.take() {
            if let Some(mut session) = active.session.take() {
                session.cancel();
            }
            let _ = active
                .completion
                .try_send(AgentCompletion::Cancelled("polkit agent shutting down".into()));
        }
        while let Some(pending) = self.queue.pop_front() {
            let _ = pending
                .completion
                .try_send(AgentCompletion::Cancelled("polkit agent shutting down".into()));
        }
        self.update_view();
    }

    fn handle_command(&mut self, command: WorkerCommand) -> bool {
        match command {
            WorkerCommand::Begin {
                request,
                completion,
            } => {
                self.queue.push_back(PendingRequest {
                    request,
                    completion,
                });
                self.update_view();
                self.emit_queue();
                if self.active.is_none() {
                    self.start_next();
                }
                true
            }
            WorkerCommand::Submit { cookie, value } => {
                self.submit(cookie, value);
                true
            }
            WorkerCommand::SelectIdentity { cookie, index } => {
                self.select_identity(cookie, index);
                true
            }
            WorkerCommand::Cancel { by_daemon, cookie } => {
                self.cancel(by_daemon, cookie);
                true
            }
            WorkerCommand::Shutdown => false,
        }
    }

    fn run(mut self) {
        loop {
            let timeout = if self.active.is_some() {
                Duration::from_millis(5)
            } else {
                Duration::from_millis(100)
            };
            match self.commands.recv_timeout(timeout) {
                Ok(command) => {
                    if !self.handle_command(command) {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.poll_active();
        }
        self.shutdown();
    }
}

fn is_unknown_method(error: &zbus::Error) -> bool {
    matches!(error, zbus::Error::MethodError(name, _, _) if name.to_string().ends_with("UnknownMethod"))
}

async fn register_with_authority(
    connection: &zbus::Connection,
    config: &PolkitAgentConfig,
) -> Result<(), PolkitError> {
    let subject = config.subject.to_dbus();
    let locale = config.locale.clone();
    let path = config.object_path.clone();
    let options = config.options.clone();
    let result = connection
        .call_method(
            Some(POLKIT_SERVICE),
            POLKIT_AUTHORITY_PATH,
            Some(POLKIT_AUTHORITY_INTERFACE),
            "RegisterAuthenticationAgentWithOptions",
            &DynamicTuple((subject.clone(), locale.clone(), path.clone(), options)),
        )
        .await;
    match result {
        Ok(_) => Ok(()),
        Err(error) if is_unknown_method(&error) => connection
            .call_method(
                Some(POLKIT_SERVICE),
                POLKIT_AUTHORITY_PATH,
                Some(POLKIT_AUTHORITY_INTERFACE),
                "RegisterAuthenticationAgent",
                &DynamicTuple((subject, locale, path)),
            )
            .await
            .map(|_| ())
            .map_err(|error| {
                PolkitError::Registration(format!(
                    "polkit authority registration failed: {error}"
                ))
            }),
        Err(error) => Err(PolkitError::Registration(format!(
            "polkit authority registration failed: {error}"
        ))),
    }
}

async fn unregister_with_authority(
    connection: &zbus::Connection,
    config: &PolkitAgentConfig,
) -> Result<(), PolkitError> {
    connection
        .call_method(
            Some(POLKIT_SERVICE),
            POLKIT_AUTHORITY_PATH,
            Some(POLKIT_AUTHORITY_INTERFACE),
            "UnregisterAuthenticationAgent",
            &DynamicTuple((config.subject.to_dbus(), config.object_path.clone())),
        )
        .await
        .map(|_| ())
        .map_err(|error| {
            PolkitError::Registration(format!(
                "polkit authority unregistration failed: {error}"
            ))
        })
}

/// Handle to a registered polkit authentication agent.
pub struct PolkitAgent {
    connection: zbus::Connection,
    config: PolkitAgentConfig,
    view: Arc<Mutex<AgentView>>,
    command_tx: Mutex<Sender<WorkerCommand>>,
    event_rx: Mutex<Receiver<PolkitEvent>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl PolkitAgent {
    /// Connects to the polkit authority using default configuration and the
    /// PAM helper factory from the environment.
    ///
    /// This performs an explicit bus registration; no bus connection is opened
    /// implicitly (callers pass `connection`).
    pub async fn connect(connection: zbus::Connection) -> PolkitResult<Self> {
        Self::connect_with(
            connection,
            PolkitAgentConfig::default(),
            super::backend::PamPolkitBackendFactory::from_env(),
        )
        .await
    }

    /// Blocking convenience wrapper around [`Self::connect`].
    pub fn connect_blocking(connection: zbus::Connection) -> PolkitResult<Self> {
        zbus::block_on(Self::connect(connection))
    }

    /// Wires a configured agent with an injectable authentication backend.
    pub async fn connect_with<F>(
        connection: zbus::Connection,
        config: PolkitAgentConfig,
        factory: F,
    ) -> PolkitResult<Self>
    where
        F: PolkitBackendFactory + 'static,
    {
        let responder = Box::new(ZbusAuthorityResponder::new(connection.clone()));
        Self::connect_internal(connection, config, Box::new(factory), responder).await
    }

    /// Blocking convenience wrapper around [`Self::connect_with`].
    pub fn connect_with_blocking<F>(
        connection: zbus::Connection,
        config: PolkitAgentConfig,
        factory: F,
    ) -> PolkitResult<Self>
    where
        F: PolkitBackendFactory + 'static,
    {
        zbus::block_on(Self::connect_with(connection, config, factory))
    }

    /// Like [`Self::connect_with`] with an explicit [`AuthorityResponder`].
    pub async fn connect_with_responder<F, R>(
        connection: zbus::Connection,
        config: PolkitAgentConfig,
        factory: F,
        responder: R,
    ) -> PolkitResult<Self>
    where
        F: PolkitBackendFactory + 'static,
        R: AuthorityResponder + 'static,
    {
        Self::connect_internal(
            connection,
            config,
            Box::new(factory),
            Box::new(responder),
        )
        .await
    }

    async fn connect_internal(
        connection: zbus::Connection,
        config: PolkitAgentConfig,
        factory: Box<dyn PolkitBackendFactory>,
        responder: Box<dyn AuthorityResponder>,
    ) -> PolkitResult<Self> {
        let view = Arc::new(Mutex::new(AgentView::default()));
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let interface = AuthenticationAgentIface {
            command_tx: Mutex::new(command_tx.clone()),
            view: view.clone(),
        };
        connection
            .object_server()
            .at(config.object_path.as_str(), interface)
            .await
            .map_err(|error| {
                PolkitError::Registration(format!(
                    "failed to serve agent at {}: {error}",
                    config.object_path
                ))
            })?;

        if let Err(error) = register_with_authority(&connection, &config).await {
            let _ = connection
                .object_server()
                .remove::<AuthenticationAgentIface, _>(config.object_path.as_str())
                .await;
            return Err(error);
        }
        {
            let mut guard = view
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.registered = true;
        }

        let worker_view = view.clone();
        let worker_config = config.clone();
        let worker_events = event_tx.clone();
        let worker = Worker::new(
            worker_config,
            factory,
            responder,
            command_rx,
            worker_events,
            worker_view,
        );
        let join = match thread::Builder::new()
            .name("kani-polkit-agent".into())
            .spawn(move || worker.run())
        {
            Ok(join) => join,
            Err(error) => {
                let _ = unregister_with_authority(&connection, &config).await;
                let _ = connection
                    .object_server()
                    .remove::<AuthenticationAgentIface, _>(config.object_path.as_str())
                    .await;
                let mut guard = view
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.registered = false;
                return Err(PolkitError::Backend(format!(
                    "failed to spawn polkit worker thread: {error}"
                )));
            }
        };
        Ok(Self {
            connection,
            config,
            view,
            command_tx: Mutex::new(command_tx),
            event_rx: Mutex::new(event_rx),
            worker: Mutex::new(Some(join)),
        })
    }

    pub fn connection(&self) -> &zbus::Connection {
        &self.connection
    }

    pub fn config(&self) -> &PolkitAgentConfig {
        &self.config
    }

    pub fn path(&self) -> &str {
        &self.config.object_path
    }

    pub fn is_registered(&self) -> bool {
        self.view
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .registered
    }

    /// True while an authentication request is active.
    pub fn is_active(&self) -> bool {
        self.flow().is_some()
    }

    /// Snapshot of the current `AuthFlow`, if any.
    pub fn flow(&self) -> Option<AuthFlowSnapshot> {
        self.view
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .flow
            .clone()
    }

    pub fn pending_count(&self) -> usize {
        self.view
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .queued_cookies
            .len()
    }

    fn send_command(&self, command: WorkerCommand) -> PolkitResult<()> {
        let sender = self
            .command_tx
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        sender
            .send(command)
            .map_err(|_| PolkitError::InvalidState("polkit agent worker stopped".into()))
    }

    /// Submits a user response to the active flow prompt.
    pub fn submit(&self, value: impl Into<String>) -> PolkitResult<()> {
        let flow = self
            .flow()
            .ok_or_else(|| PolkitError::InvalidState("no active authentication flow".into()))?;
        if !flow.is_response_required {
            return Err(PolkitError::InvalidState(
                "authentication flow does not require a response".into(),
            ));
        }
        self.send_command(WorkerCommand::Submit {
            cookie: Some(flow.cookie),
            value: value.into(),
        })
    }

    /// Cancels the active authentication flow on behalf of the user.
    pub fn cancel(&self) -> PolkitResult<()> {
        let flow = self
            .flow()
            .ok_or_else(|| PolkitError::InvalidState("no active authentication flow".into()))?;
        self.send_command(WorkerCommand::Cancel {
            by_daemon: false,
            cookie: Some(flow.cookie),
        })
    }

    /// Selects an identity by index, restarting the authentication session.
    pub fn select_identity(&self, index: usize) -> PolkitResult<()> {
        let flow = self
            .flow()
            .ok_or_else(|| PolkitError::InvalidState("no active authentication flow".into()))?;
        if index >= flow.identities.len() {
            return Err(PolkitError::InvalidArgument(format!(
                "identity index {index} out of range ({} identities)",
                flow.identities.len()
            )));
        }
        self.send_command(WorkerCommand::SelectIdentity {
            cookie: Some(flow.cookie),
            index,
        })
    }

    /// Selects an identity by value.
    pub fn select_identity_by_value(&self, identity: &PolkitIdentity) -> PolkitResult<()> {
        let flow = self
            .flow()
            .ok_or_else(|| PolkitError::InvalidState("no active authentication flow".into()))?;
        let index = flow
            .identities
            .iter()
            .position(|candidate| candidate == identity)
            .ok_or_else(|| {
                PolkitError::InvalidArgument(
                    "identity is not part of the authentication flow".into(),
                )
            })?;
        self.select_identity(index)
    }

    /// Waits up to `timeout` for the next event from the worker.
    pub fn next_event(&self, timeout: Duration) -> Option<PolkitEvent> {
        let receiver = self
            .event_rx
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match receiver.recv_timeout(timeout) {
            Ok(event) => Some(event),
            Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => None,
        }
    }

    /// Non-blocking event poll.
    pub fn try_next_event(&self) -> Option<PolkitEvent> {
        let receiver = self
            .event_rx
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        receiver.try_recv().ok()
    }

    /// Drains all currently queued events.
    pub fn drain_events(&self) -> Vec<PolkitEvent> {
        let receiver = self
            .event_rx
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut events = Vec::new();
        while let Ok(event) = receiver.try_recv() {
            events.push(event);
        }
        events
    }

    /// Unregisters the agent from the authority, removes the D-Bus object and
    /// stops the worker thread.
    pub async fn unregister(&self) -> PolkitResult<()> {
        let registered = self.is_registered();
        if registered {
            unregister_with_authority(&self.connection, &self.config).await?;
        }
        let _ = self
            .connection
            .object_server()
            .remove::<AuthenticationAgentIface, _>(self.config.object_path.as_str())
            .await;
        {
            let mut view = self
                .view
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            view.registered = false;
            view.flow = None;
            view.active_cookie = None;
            view.queued_cookies.clear();
        }
        let _ = self.send_command(WorkerCommand::Shutdown);
        let handle = {
            let mut guard = self
                .worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.take()
        };
        if let Some(handle) = handle {
            let _ = handle.join();
        }
        Ok(())
    }

    /// Blocking convenience wrapper around [`Self::unregister`].
    pub fn unregister_blocking(&self) -> PolkitResult<()> {
        zbus::block_on(self.unregister())
    }
}

impl Drop for PolkitAgent {
    fn drop(&mut self) {
        if let Ok(sender) = self.command_tx.lock() {
            let _ = sender.send(WorkerCommand::Shutdown);
        }
        let handle = self
            .worker
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        if let Some(handle) = handle {
            let deadline = Instant::now() + Duration::from_millis(200);
            while !handle.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(2));
            }
            if handle.is_finished() {
                let _ = handle.join();
            }
            // Otherwise detach: the worker owns no borrowed data and will exit
            // after its current short poll.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    #[test]
    fn subject_serialization_and_config_builders() {
        let session = PolkitSubject::unix_session("c2");
        let (kind, details) = session.to_dbus();
        assert_eq!(kind, "unix-session");
        let value = &details["session-id"];
        assert_eq!(<&str>::try_from(value).unwrap(), "c2");

        let process = PolkitSubject::unix_process(1234, 98765, 1000);
        let (kind, details) = process.to_dbus();
        assert_eq!(kind, "unix-process");
        assert_eq!(u32::try_from(&details["pid"]).unwrap(), 1234);
        assert_eq!(u64::try_from(&details["start-time"]).unwrap(), 98765);
        assert_eq!(u32::try_from(&details["uid"]).unwrap(), 1000);

        let bus = PolkitSubject::system_bus_name(":1.42");
        let (kind, details) = bus.to_dbus();
        assert_eq!(kind, "system-bus-name");
        assert_eq!(<&str>::try_from(&details["name"]).unwrap(), ":1.42");

        let current = PolkitSubject::current_process();
        assert_eq!(current.kind(), "unix-process");
        let config = PolkitAgentConfig::session("s1")
            .with_path("/org/example/Agent")
            .with_locale("es_ES.UTF-8")
            .with_uid(1000)
            .with_fallback(true);
        assert_eq!(config.object_path, "/org/example/Agent");
        assert_eq!(config.locale, "es_ES.UTF-8");
        assert_eq!(config.uid, 1000);
        assert_eq!(
            bool::try_from(&config.options["fallback"]).unwrap(),
            true
        );
        assert_eq!(config.subject.kind(), "unix-session");
    }

    #[test]
    fn identity_owned_string_and_value_roundtrip() {
        let owned = owned_string("hello");
        assert_eq!(String::try_from(owned).unwrap(), "hello");
        let value: Value<'_> = Value::from("x");
        assert_eq!(String::try_from(value).unwrap(), "x");
    }

    use super::super::backend::{
        AuthBackendEvent, ScriptedPolkitBackend, ScriptedSessionScript,
    };

    struct WorkerHarness {
        worker: Worker,
        events: Receiver<PolkitEvent>,
        responder_calls: Arc<Mutex<Vec<(u32, String, PolkitIdentity)>>>,
    }

    fn request(cookie: &str, identities: Vec<PolkitIdentity>) -> AuthRequest {
        let mut details = std::collections::BTreeMap::new();
        details.insert("polkit.caller-pid".into(), "42".into());
        AuthRequest {
            action_id: "org.example.action".into(),
            message: "Authentication is required".into(),
            icon_name: "dialog-password".into(),
            details,
            cookie: cookie.into(),
            identities,
        }
    }

    fn harness(scripts: Vec<ScriptedSessionScript>, fail_responder: bool) -> WorkerHarness {
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let view = Arc::new(Mutex::new(AgentView::default()));
        let config = PolkitAgentConfig::session("test-session").with_uid(1000);
        let factory = ScriptedPolkitBackend::new(scripts);
        let state = factory.state();
        struct SharedResponder {
            fail: bool,
            calls: Arc<Mutex<Vec<(u32, String, PolkitIdentity)>>>,
        }
        impl AuthorityResponder for SharedResponder {
            fn report_success(
                &mut self,
                uid: u32,
                cookie: &str,
                identity: &PolkitIdentity,
            ) -> Result<(), String> {
                self.calls
                    .lock()
                    .unwrap()
                    .push((uid, cookie.to_string(), identity.clone()));
                if self.fail {
                    Err("authority rejected response".into())
                } else {
                    Ok(())
                }
            }
        }
        let calls = Arc::new(Mutex::new(Vec::new()));
        let responder = Box::new(SharedResponder {
            fail: fail_responder,
            calls: calls.clone(),
        });
        let worker = Worker::new(
            config,
            Box::new(factory),
            responder,
            command_rx,
            event_tx,
            view,
        );
        drop(command_tx);
        drop(state);
        WorkerHarness {
            worker,
            events: event_rx,
            responder_calls: calls,
        }
    }

    fn drain(events: &Receiver<PolkitEvent>) -> Vec<PolkitEvent> {
        let mut out = Vec::new();
        while let Ok(event) = events.try_recv() {
            out.push(event);
        }
        out
    }

    fn prompt_script() -> ScriptedSessionScript {
        ScriptedSessionScript::new([AuthBackendEvent::Request {
            message: "Password: ".into(),
            echo: false,
        }])
    }

    #[test]
    fn worker_retries_on_failed_authentication_then_succeeds() {
        let mut h = harness(
            vec![
                prompt_script().on_response([AuthBackendEvent::Completed(false)]),
                prompt_script().on_response([AuthBackendEvent::Completed(true)]),
            ],
            false,
        );
        let identity = PolkitIdentity::unix_user_numeric(1000);
        let (done_tx, done_rx) = achannel::bounded(1);
        h.worker.handle_command(WorkerCommand::Begin {
            request: request("c1", vec![identity.clone()]),
            completion: done_tx,
        });
        let events = drain(&h.events);
        assert!(events.iter().any(|event| matches!(
            event,
            PolkitEvent::RequestStarted { flow } if flow.cookie == "c1" && flow.action_id == "org.example.action"
        )));

        h.worker.poll_active();
        let events = drain(&h.events);
        assert!(events.iter().any(|event| matches!(
            event,
            PolkitEvent::Prompt { cookie, message, echo: false } if cookie == "c1" && message == "Password: "
        )));

        h.worker.handle_command(WorkerCommand::Submit {
            cookie: Some("c1".into()),
            value: "wrong".into(),
        });
        h.worker.poll_active(); // Completed(false) -> failed + restart
        let events = drain(&h.events);
        assert!(events.iter().any(|event| matches!(
            event,
            PolkitEvent::AuthenticationFailed { flow } if flow.failed && !flow.is_completed
        )));
        assert!(done_rx.try_recv().is_err());

        h.worker.poll_active(); // new session prompts again
        let events = drain(&h.events);
        assert!(events.iter().any(|event| matches!(event, PolkitEvent::Prompt { .. })));

        h.worker.handle_command(WorkerCommand::Submit {
            cookie: Some("c1".into()),
            value: "secret".into(),
        });
        h.worker.poll_active(); // Completed(true)
        let events = drain(&h.events);
        assert!(events.iter().any(|event| matches!(
            event,
            PolkitEvent::AuthenticationSucceeded { flow } if flow.cookie == "c1" && flow.is_successful
        )));
        match done_rx.recv_blocking().unwrap() {
            AgentCompletion::Success => {}
            other => panic!("unexpected completion: {other:?}"),
        }
        let calls = h.responder_calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, 1000);
        assert_eq!(calls[0].1, "c1");
        assert_eq!(calls[0].2, identity);
        drop(calls);
        assert!(h.worker.active.is_none());
    }

    #[test]
    fn worker_queues_serializes_and_cancels_requests() {
        let mut h = harness(
            vec![
                prompt_script().on_response([AuthBackendEvent::Completed(true)]),
                prompt_script().on_response([AuthBackendEvent::Completed(true)]),
            ],
            false,
        );
        let identity = PolkitIdentity::unix_user_numeric(1000);
        let (done_a, rx_a) = achannel::bounded(1);
        let (done_b, rx_b) = achannel::bounded(1);
        h.worker.handle_command(WorkerCommand::Begin {
            request: request("a", vec![identity.clone()]),
            completion: done_a,
        });
        h.worker.handle_command(WorkerCommand::Begin {
            request: request("b", vec![identity.clone()]),
            completion: done_b,
        });
        let events = drain(&h.events);
        // b is queued while a is active; only a started.
        assert!(events.iter().any(|event| matches!(
            event,
            PolkitEvent::RequestStarted { flow } if flow.cookie == "a"
        )));
        assert!(!events.iter().any(|event| matches!(
            event,
            PolkitEvent::RequestStarted { flow } if flow.cookie == "b"
        )));
        assert!(matches!(h.worker.view.lock().unwrap().queued_cookies.as_slice(), [c] if c == "b"));

        // User cancels active a; b starts next.
        h.worker.handle_command(WorkerCommand::Cancel {
            by_daemon: false,
            cookie: None,
        });
        let events = drain(&h.events);
        assert!(events.iter().any(|event| matches!(
            event,
            PolkitEvent::AuthenticationCancelled { flow, by_daemon: false } if flow.cookie == "a"
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            PolkitEvent::RequestStarted { flow } if flow.cookie == "b"
        )));
        match rx_a.try_recv().unwrap() {
            AgentCompletion::Cancelled(_) => {}
            other => panic!("unexpected a completion: {other:?}"),
        }
        h.worker.poll_active();
        let events = drain(&h.events);
        assert!(events.iter().any(|event| matches!(
            event,
            PolkitEvent::Prompt { cookie, .. } if cookie == "b"
        )));
        h.worker.handle_command(WorkerCommand::Submit {
            cookie: Some("b".into()),
            value: "secret".into(),
        });
        h.worker.poll_active();
        match rx_b.try_recv().unwrap() {
            AgentCompletion::Success => {}
            other => panic!("unexpected b completion: {other:?}"),
        }
    }

    #[test]
    fn worker_daemon_cancel_queued_and_active_and_invalid_index() {
        let mut h = harness(
            vec![
                prompt_script().on_response([AuthBackendEvent::Completed(true)]),
                prompt_script(),
            ],
            false,
        );
        let identity = PolkitIdentity::unix_user_numeric(1000);
        let (done_a, rx_a) = achannel::bounded(1);
        let (done_b, rx_b) = achannel::bounded(1);
        h.worker.handle_command(WorkerCommand::Begin {
            request: request("a", vec![identity.clone()]),
            completion: done_a,
        });
        h.worker.handle_command(WorkerCommand::Begin {
            request: request("b", vec![identity.clone()]),
            completion: done_b,
        });
        drain(&h.events);

        // Daemon cancels queued b only; a stays active.
        h.worker.handle_command(WorkerCommand::Cancel {
            by_daemon: true,
            cookie: Some("b".into()),
        });
        match rx_b.try_recv().unwrap() {
            AgentCompletion::Cancelled(_) => {}
            other => panic!("unexpected b completion: {other:?}"),
        }
        assert!(rx_a.try_recv().is_err());
        assert_eq!(h.worker.active.as_ref().unwrap().flow.cookie(), "a");

        // Daemon cancels active a.
        h.worker.handle_command(WorkerCommand::Cancel {
            by_daemon: true,
            cookie: Some("a".into()),
        });
        let events = drain(&h.events);
        assert!(events.iter().any(|event| matches!(
            event,
            PolkitEvent::AuthenticationCancelled { flow, by_daemon: true } if flow.cookie == "a"
        )));
        match rx_a.try_recv().unwrap() {
            AgentCompletion::Cancelled(_) => {}
            other => panic!("unexpected a completion: {other:?}"),
        }
        assert!(h.worker.active.is_none());

        // Invalid identity selection is ignored.
        let (done_c, _rx_c) = achannel::bounded(1);
        h.worker.handle_command(WorkerCommand::Begin {
            request: request("c", vec![identity]),
            completion: done_c,
        });
        drain(&h.events);
        h.worker.handle_command(WorkerCommand::SelectIdentity {
            cookie: Some("c".into()),
            index: 99,
        });
        assert_eq!(h.worker.active.as_ref().unwrap().flow.cookie(), "c");
        assert_eq!(h.worker.active.as_ref().unwrap().flow.selected_index(), 0);
    }

    #[test]
    fn worker_select_identity_restarts_session_with_new_identity() {
        let mut h = harness(
            vec![
                prompt_script().on_response([AuthBackendEvent::Completed(true)]),
                prompt_script().on_response([AuthBackendEvent::Completed(true)]),
            ],
            false,
        );
        let alice = PolkitIdentity::unix_user_numeric(1000);
        let root = PolkitIdentity::unix_user_numeric(0);
        let (done, done_rx) = achannel::bounded(1);
        h.worker.handle_command(WorkerCommand::Begin {
            request: request("sel", vec![alice, root.clone()]),
            completion: done,
        });
        h.worker.poll_active();
        drain(&h.events);
        h.worker.handle_command(WorkerCommand::SelectIdentity {
            cookie: Some("sel".into()),
            index: 1,
        });
        let events = drain(&h.events);
        assert!(events.iter().any(|event| matches!(
            event,
            PolkitEvent::FlowChanged { flow }
                if flow.selected_identity.as_ref().is_some_and(|identity| identity.id == 0)
        )));
        h.worker.poll_active();
        let events = drain(&h.events);
        assert!(events.iter().any(|event| matches!(event, PolkitEvent::Prompt { .. })));
        h.worker.handle_command(WorkerCommand::Submit {
            cookie: Some("sel".into()),
            value: "root-password".into(),
        });
        h.worker.poll_active();
        match done_rx.try_recv().unwrap() {
            AgentCompletion::Success => {}
            other => panic!("unexpected completion: {other:?}"),
        }
        let calls = h.responder_calls.lock().unwrap();
        assert_eq!(calls.last().unwrap().2, root);
    }

    #[test]
    fn worker_responder_failure_is_reported_as_authentication_error() {
        let mut h = harness(
            vec![prompt_script().on_response([AuthBackendEvent::Completed(true)])],
            true,
        );
        let (done, done_rx) = achannel::bounded(1);
        h.worker.handle_command(WorkerCommand::Begin {
            request: request("f", vec![PolkitIdentity::unix_user_numeric(1000)]),
            completion: done,
        });
        h.worker.poll_active();
        drain(&h.events);
        h.worker.handle_command(WorkerCommand::Submit {
            cookie: Some("f".into()),
            value: "pw".into(),
        });
        h.worker.poll_active();
        let events = drain(&h.events);
        assert!(events.iter().any(|event| matches!(
            event,
            PolkitEvent::AuthenticationError { flow, message }
                if flow.is_completed && !flow.is_successful && message.contains("authority rejected")
        )));
        match done_rx.try_recv().unwrap() {
            AgentCompletion::Failed(message) => assert!(message.contains("authority rejected")),
            other => panic!("unexpected completion: {other:?}"),
        }
    }
}
