//! Live PAM helper subprocess and polkit D-Bus authentication agent.
//!
//! This module is the shell-side production bridge used by the runtime's
//! `PamContext`, `AuthFlow` and `PolkitAgent` QML types. It spawns an external
//! PAM helper speaking the same length-prefixed JSON protocol as
//! `kani-pam-helper` (libpam is never linked or called in-process) and serves
//! `org.freedesktop.PolicyKit1.AuthenticationAgent` on an explicit bus
//! address. Tests inject private bus addresses and scripted helper
//! executables; no live session/system bus is touched implicitly.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use std::future::Future;
use std::pin::Pin;

use zbus::zvariant::OwnedValue;

use crate::json::{self, JsonValue};

pub const PAM_PROTOCOL_VERSION: u32 = 1;
pub const POLKIT_SERVICE: &str = "org.freedesktop.PolicyKit1";
pub const POLKIT_AUTHORITY_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
pub const POLKIT_AUTHORITY_INTERFACE: &str = "org.freedesktop.PolicyKit1.Authority";
pub const POLKIT_AGENT_INTERFACE: &str = "org.freedesktop.PolicyKit1.AuthenticationAgent";
pub const DEFAULT_POLKIT_AGENT_PATH: &str = "/org/kani/PolicyKit1/AuthenticationAgent";

/// A message/event produced by a live PAM helper conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LivePamEvent {
    Prompt {
        text: String,
        kind: String,
        is_error: bool,
        response_required: bool,
        response_visible: bool,
    },
    Completed { result: u32 },
    Error(String),
}

/// Owned external PAM helper subprocess with a framed JSON reader thread.
/// Dropping or aborting kills the child and joins the reader thread. The
/// reader notifies `wake` whenever a frame (or channel close) arrives so the
/// owning worker can block instead of polling.
pub struct LivePamSession {
    child: Child,
    stdin: Option<ChildStdin>,
    frames: Receiver<Result<String, String>>,
    reader: Option<JoinHandle<()>>,
    aborted: bool,
    finished: bool,
}

impl LivePamSession {
    /// Spawns `program` with `args`, then sends the protocol `start` frame.
    /// `wake`, when supplied, receives a unit notification for every frame
    /// the reader thread delivers.
    pub fn start(
        program: &Path,
        args: &[String],
        user: &str,
        service: &str,
        config_dir: Option<String>,
    ) -> Result<Self, String> {
        Self::start_with_wake(program, args, user, service, config_dir, None)
    }

    /// Like [`Self::start`] but invokes `wake` on every helper frame.
    pub fn start_with_wake(
        program: &Path,
        args: &[String],
        user: &str,
        service: &str,
        config_dir: Option<String>,
        wake: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<Self, String> {
        let mut command = Command::new(program);
        command.args(args.iter().map(OsString::from));
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command
            .spawn()
            .map_err(|err| format!("failed to spawn PAM helper {}: {err}", program.display()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "PAM helper stdin unavailable".to_string())?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| "PAM helper stdout unavailable".to_string())?;
        let (tx, rx) = mpsc::channel::<Result<String, String>>();
        let wake_reader = wake.clone();
        let reader = thread::Builder::new()
            .name("kani-pam-helper-reader".into())
            .spawn(move || {
                let mut len_buf = [0u8; 4];
                loop {
                    if let Err(err) = stdout.read_exact(&mut len_buf) {
                        let _ = tx.send(Err(format!("PAM helper closed stdout: {err}")));
                        if let Some(wake) = &wake_reader {
                            wake();
                        }
                        return;
                    }
                    let len = u32::from_be_bytes(len_buf) as usize;
                    if len == 0 || len > 1024 * 1024 {
                        let _ = tx.send(Err(format!("invalid PAM helper frame length {len}")));
                        if let Some(wake) = &wake_reader {
                            wake();
                        }
                        return;
                    }
                    let mut payload = vec![0u8; len];
                    if let Err(err) = stdout.read_exact(&mut payload) {
                        let _ = tx.send(Err(format!("short PAM helper frame: {err}")));
                        if let Some(wake) = &wake_reader {
                            wake();
                        }
                        return;
                    }
                    let text = match String::from_utf8(payload) {
                        Ok(text) => text,
                        Err(_) => {
                            let _ = tx.send(Err("PAM helper frame is not UTF-8".into()));
                            if let Some(wake) = &wake_reader {
                                wake();
                            }
                            return;
                        }
                    };
                    if tx.send(Ok(text)).is_err() {
                        return;
                    }
                    if let Some(wake) = &wake_reader {
                        wake();
                    }
                }
            })
            .map_err(|err| {
                let _ = child.kill();
                let _ = child.wait();
                format!("failed to spawn PAM helper reader: {err}")
            })?;

        let start = json::object([
            ("type", JsonValue::String("start".into())),
            ("version", JsonValue::Number(PAM_PROTOCOL_VERSION as f64)),
            ("user", JsonValue::String(user.to_string())),
            ("service", JsonValue::String(service.to_string())),
            (
                "config_dir",
                config_dir
                    .map(JsonValue::String)
                    .unwrap_or(JsonValue::Null),
            ),
        ]);
        let mut session = Self {
            child,
            stdin: Some(stdin),
            frames: rx,
            reader: Some(reader),
            aborted: false,
            finished: false,
        };
        session
            .write_frame(&start.to_json_string())
            .map_err(|err| {
                session.abort();
                err
            })?;
        Ok(session)
    }

    fn write_frame(&mut self, text: &str) -> Result<(), String> {
        if self.aborted {
            return Err("PAM helper session aborted".into());
        }
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "PAM helper stdin closed".to_string())?;
        let bytes = text.as_bytes();
        let len = u32::try_from(bytes.len()).map_err(|_| "PAM frame too large".to_string())?;
        stdin
            .write_all(&len.to_be_bytes())
            .and_then(|_| stdin.write_all(bytes))
            .and_then(|_| stdin.flush())
            .map_err(|err| format!("failed to write PAM helper stdin: {err}"))
    }

    /// Sends a response to the latest prompt. The secret is never logged or
    /// retained by this struct.
    pub fn respond(&mut self, value: &str) -> Result<(), String> {
        let message = json::object([
            ("type", JsonValue::String("response".into())),
            ("value", JsonValue::String(value.to_string())),
        ]);
        self.write_frame(&message.to_json_string())
    }

    /// Aborts the conversation (best effort abort frame, then kill/wait).
    pub fn abort(&mut self) {
        if self.aborted {
            return;
        }
        self.aborted = true;
        if self.stdin.is_some() {
            let message = json::object([("type", JsonValue::String("abort".into()))]);
            let _ = self.write_frame_allow_abort(&message.to_json_string());
        }
        self.stdin.take();
        if !self.finished {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        if let Some(join) = self.reader.take() {
            let _ = join.join();
        }
    }

    fn write_frame_allow_abort(&mut self, text: &str) -> Result<(), String> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Ok(());
        };
        let bytes = text.as_bytes();
        let len = bytes.len() as u32;
        let _ = stdin
            .write_all(&len.to_be_bytes())
            .and_then(|_| stdin.write_all(bytes))
            .and_then(|_| stdin.flush());
        Ok(())
    }

    pub fn is_finished(&self) -> bool {
        self.finished || self.aborted
    }

    /// Drains all helper frames available without blocking.
    pub fn poll(&mut self) -> Vec<LivePamEvent> {
        let mut events = Vec::new();
        if self.aborted || self.finished {
            return events;
        }
        loop {
            match self.frames.try_recv() {
                Ok(Ok(text)) => {
                    let Ok(value) = json::parse(&text) else {
                        events.push(LivePamEvent::Error("malformed PAM helper JSON".into()));
                        self.finished = true;
                        self.terminate();
                        break;
                    };
                    match value.get_str("type") {
                        Some("prompt") => {
                            let kind = value.get_str("kind").unwrap_or("secret").to_string();
                            let response_visible = kind == "echo";
                            let response_required =
                                value.get_bool("response_required").unwrap_or(false);
                            events.push(LivePamEvent::Prompt {
                                text: value.get_str("text").unwrap_or("").to_string(),
                                kind,
                                is_error: value.get_bool("is_error").unwrap_or(false),
                                response_required,
                                response_visible: response_visible && response_required,
                            });
                        }
                        Some("completed") => {
                            let result = match value.get_str("result") {
                                Some("success") => 0,
                                Some("failed") => 1,
                                Some("max_tries") => 3,
                                _ => 2,
                            };
                            self.finished = true;
                            self.terminate();
                            events.push(LivePamEvent::Completed { result });
                            break;
                        }
                        Some("error") => {
                            let message = value
                                .get("error")
                                .and_then(|err| {
                                    err.get_str("message")
                                        .or_else(|| err.get_str("kind"))
                                })
                                .unwrap_or("PAM helper error")
                                .to_string();
                            self.finished = true;
                            self.terminate();
                            events.push(LivePamEvent::Error(message));
                            break;
                        }
                        _ => {
                            self.finished = true;
                            self.terminate();
                            events.push(LivePamEvent::Error("unknown PAM helper frame".into()));
                            break;
                        }
                    }
                }
                Ok(Err(err)) => {
                    self.finished = true;
                    self.terminate();
                    events.push(LivePamEvent::Error(err));
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.finished = true;
                    self.terminate();
                    events.push(LivePamEvent::Error("PAM helper channel closed".into()));
                    break;
                }
            }
        }
        events
    }

    fn terminate(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(join) = self.reader.take() {
            let _ = join.join();
        }
    }
}

impl Drop for LivePamSession {
    fn drop(&mut self) {
        if !self.finished {
            self.abort();
        } else if let Some(join) = self.reader.take() {
            let _ = join.join();
        }
    }
}

/// Supported polkit identity exposed to QML (`unix-user` / `unix-group`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LivePolkitIdentity {
    pub kind: String,
    pub id: u32,
    pub name: String,
}

impl LivePolkitIdentity {
    pub fn unix_user(uid: u32, name: impl Into<String>) -> Self {
        Self {
            kind: "unix-user".into(),
            id: uid,
            name: name.into(),
        }
    }

    pub fn unix_group(gid: u32, name: impl Into<String>) -> Self {
        Self {
            kind: "unix-group".into(),
            id: gid,
            name: name.into(),
        }
    }

    fn to_dbus(&self) -> (String, HashMap<String, OwnedValue>) {
        let mut details = HashMap::new();
        match self.kind.as_str() {
            "unix-group" => {
                details.insert("gid".into(), OwnedValue::from(self.id));
            }
            _ => {
                details.insert("uid".into(), OwnedValue::from(self.id));
            }
        }
        (self.kind.clone(), details)
    }

    fn from_dbus(kind: &str, details: &HashMap<String, OwnedValue>) -> Option<Self> {
        match kind {
            "unix-user" => {
                let uid = details.get("uid").and_then(|v| u32::try_from(v).ok())?;
                Some(Self::unix_user(uid, uid.to_string()))
            }
            "unix-group" => {
                let gid = details.get("gid").and_then(|v| u32::try_from(v).ok())?;
                Some(Self::unix_group(gid, gid.to_string()))
            }
            _ => None,
        }
    }
}

/// Snapshot of a live polkit authentication flow.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LiveAuthFlowSnapshot {
    pub message: String,
    pub icon_name: String,
    pub action_id: String,
    pub cookie: String,
    pub details: BTreeMap<String, String>,
    pub identities: Vec<LivePolkitIdentity>,
    pub selected_identity: Option<LivePolkitIdentity>,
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

/// Events emitted by [`LivePolkitAgent`] to the runtime/QML layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LivePolkitEvent {
    RequestStarted { flow: LiveAuthFlowSnapshot },
    Prompt { cookie: String, message: String, echo: bool },
    Supplementary { cookie: String, message: String, is_error: bool },
    FlowChanged { flow: LiveAuthFlowSnapshot },
    AuthenticationFailed { flow: LiveAuthFlowSnapshot },
    AuthenticationSucceeded { flow: LiveAuthFlowSnapshot },
    AuthenticationCancelled { flow: LiveAuthFlowSnapshot, by_daemon: bool },
    AuthenticationError { flow: LiveAuthFlowSnapshot, message: String },
    RegistrationChanged { registered: bool },
}

/// Configuration for the live polkit agent.
#[derive(Debug, Clone)]
pub struct LivePolkitConfig {
    pub object_path: String,
    pub locale: String,
    pub session_id: Option<String>,
    pub uid: u32,
    pub fallback: bool,
}

impl Default for LivePolkitConfig {
    fn default() -> Self {
        Self {
            object_path: DEFAULT_POLKIT_AGENT_PATH.into(),
            locale: "C".into(),
            session_id: None,
            uid: current_uid(),
            fallback: false,
        }
    }
}

impl LivePolkitConfig {
    pub fn session(session_id: impl Into<String>) -> Self {
        Self {
            session_id: Some(session_id.into()),
            ..Self::default()
        }
    }

    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.object_path = path.into();
        self
    }

    pub fn with_uid(mut self, uid: u32) -> Self {
        self.uid = uid;
        self
    }

    pub fn with_fallback(mut self, fallback: bool) -> Self {
        self.fallback = fallback;
        self
    }
}

pub fn current_uid() -> u32 {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                if let Some(uid) = rest
                    .split_whitespace()
                    .next()
                    .and_then(|v| v.parse::<u32>().ok())
                {
                    return uid;
                }
            }
        }
    }
    0
}

#[derive(Debug)]
enum AgentCompletion {
    Success,
    Cancelled(String),
    Failed(String),
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Cancelled(String),
    Failed(String),
}

impl AgentCompletion {
    fn into_result(self) -> Result<(), AgentError> {
        match self {
            AgentCompletion::Success => Ok(()),
            AgentCompletion::Cancelled(message) => Err(AgentError::Cancelled(message)),
            AgentCompletion::Failed(message) => Err(AgentError::Failed(message)),
        }
    }
}

#[derive(Default)]
struct CompletionState {
    result: Option<AgentCompletion>,
    waker: Option<Waker>,
}

#[derive(Clone, Default)]
struct CompletionHandle(Arc<Mutex<CompletionState>>);

impl CompletionHandle {
    fn complete(&self, result: AgentCompletion) {
        let waker = {
            let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if state.result.is_some() {
                return;
            }
            state.result = Some(result);
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

struct CompletionFuture {
    handle: CompletionHandle,
}

impl Future for CompletionFuture {
    type Output = AgentCompletion;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self.handle.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(result) = state.result.take() {
            return Poll::Ready(result);
        }
        state.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

enum InterfaceMessage {
    Begin {
        action_id: String,
        message: String,
        icon_name: String,
        details: BTreeMap<String, String>,
        cookie: String,
        identities: Vec<LivePolkitIdentity>,
        completion: CompletionHandle,
    },
    CancelDaemon {
        cookie: String,
        done: mpsc::SyncSender<Result<(), String>>,
    },
}

struct AuthenticationAgentIface {
    tx: Mutex<Sender<WorkerMessage>>,
}

impl AuthenticationAgentIface {
    fn send(&self, message: WorkerMessage) -> Result<(), AgentError> {
        self.tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(message)
            .map_err(|_| AgentError::Failed("polkit agent worker stopped".into()))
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
            if let Some(identity) = LivePolkitIdentity::from_dbus(kind, identity_details) {
                if !supported.contains(&identity) {
                    supported.push(identity);
                }
            }
        }
        if supported.is_empty() {
            return Err(AgentError::Failed(
                "no supported identities available".into(),
            ));
        }
        let completion = CompletionHandle::default();
        let future_handle = completion.clone();
        self.tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(WorkerMessage::Interface(InterfaceMessage::Begin {
                action_id,
                message,
                icon_name,
                details: details.into_iter().collect(),
                cookie,
                identities: supported,
                completion,
            }))
            .map_err(|_| AgentError::Failed("polkit agent worker stopped".into()))?;
        CompletionFuture {
            handle: future_handle,
        }
        .await
        .into_result()
    }

    async fn cancel_authentication(&self, cookie: String) -> Result<(), AgentError> {
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        self.send(WorkerMessage::Interface(InterfaceMessage::CancelDaemon {
            cookie,
            done: done_tx,
        }))?;
        match done_rx.recv_timeout(Duration::from_millis(500)) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(message)) => Err(AgentError::Failed(message)),
            Err(_) => Err(AgentError::Failed("polkit agent did not respond".into())),
        }
    }
}

enum WorkerMessage {
    Interface(InterfaceMessage),
    Submit(String),
    CancelUser,
    /// A PAM helper frame arrived (reader thread wake); poll the session.
    PamWake,
    Shutdown,
}

struct ActiveFlow {
    cookie: String,
    action_id: String,
    message: String,
    icon_name: String,
    details: BTreeMap<String, String>,
    identities: Vec<LivePolkitIdentity>,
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
    completion: CompletionHandle,
    session: Option<LivePamSession>,
}

impl ActiveFlow {
    fn snapshot(&self) -> LiveAuthFlowSnapshot {
        LiveAuthFlowSnapshot {
            message: self.message.clone(),
            icon_name: self.icon_name.clone(),
            action_id: self.action_id.clone(),
            cookie: self.cookie.clone(),
            details: self.details.clone(),
            identities: self.identities.clone(),
            selected_identity: self.identities.get(self.selected_index).cloned(),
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

    fn reset_response(&mut self) {
        self.is_response_required = false;
        self.input_prompt.clear();
        self.response_visible = false;
    }
}

struct PendingRequest {
    action_id: String,
    message: String,
    icon_name: String,
    details: BTreeMap<String, String>,
    cookie: String,
    identities: Vec<LivePolkitIdentity>,
    completion: CompletionHandle,
}

struct AgentWorker {
    connection: zbus::Connection,
    config: LivePolkitConfig,
    helper: PathBuf,
    helper_args: Vec<String>,
    pam_service: String,
    events: Sender<LivePolkitEvent>,
    /// Sender for PAM reader wakeups, merged into the command channel.
    pam_wake: Sender<WorkerMessage>,
    active: Option<ActiveFlow>,
    queue: VecDeque<PendingRequest>,
    registered: bool,
}

impl AgentWorker {
    fn emit(&self, event: LivePolkitEvent) {
        let _ = self.events.send(event);
    }

    fn start_session(&mut self, flow: &mut ActiveFlow) -> Result<(), String> {
        if let Some(mut old) = flow.session.take() {
            old.abort();
        }
        let selected = flow
            .identities
            .get(flow.selected_index)
            .cloned()
            .ok_or_else(|| "no selected polkit identity".to_string())?;
        let pam_wake = self.pam_wake.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = pam_wake.send(WorkerMessage::PamWake);
        });
        let session = LivePamSession::start_with_wake(
            &self.helper,
            &self.helper_args,
            &selected.name,
            &self.pam_service,
            None,
            Some(wake),
        )?;
        flow.session = Some(session);
        Ok(())
    }

    fn start_next(&mut self) {
        loop {
            let Some(pending) = self.queue.pop_front() else {
                return;
            };
            let mut flow = ActiveFlow {
                cookie: pending.cookie.clone(),
                action_id: pending.action_id,
                message: pending.message,
                icon_name: pending.icon_name,
                details: pending.details,
                identities: pending.identities,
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
                completion: pending.completion,
                session: None,
            };
            match self.start_session(&mut flow) {
                Ok(()) => {
                    let snapshot = flow.snapshot();
                    self.active = Some(flow);
                    self.emit(LivePolkitEvent::RequestStarted { flow: snapshot.clone() });
                    self.emit(LivePolkitEvent::FlowChanged { flow: snapshot });
                    return;
                }
                Err(message) => {
                    flow.is_completed = true;
                    flow.failed = true;
                    flow.supplementary_is_error = true;
                    flow.supplementary_message = message.clone();
                    let snapshot = flow.snapshot();
                    self.emit(LivePolkitEvent::AuthenticationError {
                        flow: snapshot.clone(),
                        message: message.clone(),
                    });
                    self.emit(LivePolkitEvent::FlowChanged { flow: snapshot });
                    flow.completion.complete(AgentCompletion::Failed(message));
                }
            }
        }
    }

    fn fail_active(&mut self, mut flow: ActiveFlow, message: String) {
        if let Some(mut session) = flow.session.take() {
            session.abort();
        }
        flow.is_completed = true;
        flow.failed = true;
        flow.is_successful = false;
        flow.is_cancelled = false;
        flow.reset_response();
        flow.supplementary_is_error = true;
        flow.supplementary_message = message.clone();
        let snapshot = flow.snapshot();
        self.emit(LivePolkitEvent::AuthenticationError {
            flow: snapshot.clone(),
            message: message.clone(),
        });
        self.emit(LivePolkitEvent::FlowChanged { flow: snapshot });
        flow.completion.complete(AgentCompletion::Failed(message));
        self.active = None;
        self.start_next();
    }

    fn poll_active(&mut self) {
        let events = self
            .active
            .as_mut()
            .and_then(|active| active.session.as_mut())
            .map(LivePamSession::poll)
            .unwrap_or_default();
        for event in events {
            match event {
                LivePamEvent::Prompt {
                    text,
                    is_error,
                    response_required,
                    response_visible,
                    ..
                } => {
                    if response_required {
                        let (cookie, snapshot) = {
                            let Some(active) = self.active.as_mut() else { return };
                            active.is_response_required = true;
                            active.input_prompt = text.clone();
                            active.response_visible = response_visible;
                            (active.cookie.clone(), active.snapshot())
                        };
                        self.emit(LivePolkitEvent::Prompt {
                            cookie,
                            message: text,
                            echo: response_visible,
                        });
                        self.emit(LivePolkitEvent::FlowChanged { flow: snapshot });
                    } else {
                        let (cookie, snapshot) = {
                            let Some(active) = self.active.as_mut() else { return };
                            active.supplementary_message = text.clone();
                            active.supplementary_is_error = is_error;
                            (active.cookie.clone(), active.snapshot())
                        };
                        self.emit(LivePolkitEvent::Supplementary {
                            cookie,
                            message: text,
                            is_error,
                        });
                        self.emit(LivePolkitEvent::FlowChanged { flow: snapshot });
                    }
                }
                LivePamEvent::Completed { result } => {
                    if result == 0 {
                        self.finish_success();
                        return;
                    }
                    if result == 2 {
                        if let Some(flow) = self.active.take() {
                            self.fail_active(
                                flow,
                                "PAM helper reported an authentication error".into(),
                            );
                        }
                        return;
                    }
                    let (snapshot, retry_result) = if let Some(mut active) = self.active.take() {
                        active.failed = true;
                        active.reset_response();
                        let snapshot = active.snapshot();
                        let retry = self.start_session(&mut active);
                        self.active = Some(active);
                        (snapshot, retry)
                    } else {
                        return;
                    };
                    self.emit(LivePolkitEvent::AuthenticationFailed {
                        flow: snapshot.clone(),
                    });
                    self.emit(LivePolkitEvent::FlowChanged { flow: snapshot });
                    if let Err(message) = retry_result {
                        if let Some(flow) = self.active.take() {
                            self.fail_active(flow, message);
                        }
                        return;
                    }
                }
                LivePamEvent::Error(message) => {
                    if let Some(flow) = self.active.take() {
                        self.fail_active(flow, message);
                    }
                    return;
                }
            }
        }
    }

    fn finish_success(&mut self) {
        let Some(mut active) = self.active.take() else {
            return;
        };
        active.reset_response();
        let identity = active.identities.get(active.selected_index).cloned();
        let response_result = match identity {
            Some(identity) => {
                let cookie = active.cookie.clone();
                let connection = self.connection.clone();
                let uid = self.config.uid;
                let details = identity.to_dbus();
                zbus::block_on(async move {
                    connection
                        .call_method(
                            Some(POLKIT_SERVICE),
                            POLKIT_AUTHORITY_PATH,
                            Some(POLKIT_AUTHORITY_INTERFACE),
                            "AuthenticationAgentResponse2",
                            &(uid, cookie.as_str(), details),
                        )
                        .await
                        .map(|_| ())
                        .map_err(|err| err.to_string())
                })
            }
            None => Err("no selected identity".into()),
        };
        match response_result {
            Ok(()) => {
                active.is_completed = true;
                active.is_successful = true;
                let snapshot = active.snapshot();
                self.emit(LivePolkitEvent::FlowChanged { flow: snapshot.clone() });
                self.emit(LivePolkitEvent::AuthenticationSucceeded { flow: snapshot });
                active.completion.complete(AgentCompletion::Success);
            }
            Err(message) => {
                let full = format!("failed to report authentication result: {message}");
                active.is_completed = true;
                active.failed = true;
                active.is_successful = false;
                active.supplementary_is_error = true;
                active.supplementary_message = full.clone();
                let snapshot = active.snapshot();
                self.emit(LivePolkitEvent::AuthenticationError {
                    flow: snapshot.clone(),
                    message: full.clone(),
                });
                self.emit(LivePolkitEvent::FlowChanged { flow: snapshot });
                active.completion.complete(AgentCompletion::Failed(full));
            }
        }
        self.start_next();
    }

    fn handle_message(&mut self, message: WorkerMessage) -> bool {
        match message {
            WorkerMessage::Interface(InterfaceMessage::Begin {
                action_id,
                message,
                icon_name,
                details,
                cookie,
                identities,
                completion,
            }) => {
                self.queue.push_back(PendingRequest {
                    action_id,
                    message,
                    icon_name,
                    details,
                    cookie,
                    identities,
                    completion,
                });
                if self.active.is_none() {
                    self.start_next();
                }
                true
            }
            WorkerMessage::Interface(InterfaceMessage::CancelDaemon { cookie, done }) => {
                let result = self.cancel_cookie(&cookie, true);
                let _ = done.try_send(result);
                true
            }
            WorkerMessage::Submit(value) => {
                let Some(active) = self.active.as_mut() else {
                    return true;
                };
                if !active.is_response_required {
                    return true;
                }
                let result = active
                    .session
                    .as_mut()
                    .ok_or_else(|| "no active PAM session".to_string())
                    .and_then(|session| session.respond(&value));
                match result {
                    Ok(()) => {
                        active.reset_response();
                        let snapshot = active.snapshot();
                        self.emit(LivePolkitEvent::FlowChanged { flow: snapshot });
                    }
                    Err(message) => {
                        let Some(flow) = self.active.take() else { return true };
                        self.fail_active(flow, message);
                    }
                }
                true
            }
            WorkerMessage::PamWake => {
                self.poll_active();
                true
            }
            WorkerMessage::CancelUser => {
                if let Some(cookie) = self.active.as_ref().map(|flow| flow.cookie.clone()) {
                    let _ = self.cancel_cookie(&cookie, false);
                }
                true
            }
            WorkerMessage::Shutdown => false,
        }
    }

    fn cancel_cookie(&mut self, cookie: &str, by_daemon: bool) -> Result<(), String> {
        if let Some(position) = self
            .queue
            .iter()
            .position(|pending| pending.cookie == cookie)
        {
            if let Some(pending) = self.queue.remove(position) {
                pending.completion.complete(AgentCompletion::Cancelled(
                    "authentication cancelled".into(),
                ));
            }
            return Ok(());
        }
        let matches_active = self
            .active
            .as_ref()
            .is_some_and(|active| active.cookie == cookie);
        if !matches_active {
            return Err(format!(
                "No pending authentication request for cookie '{cookie}'"
            ));
        }
        let Some(mut active) = self.active.take() else {
            return Ok(());
        };
        if let Some(mut session) = active.session.take() {
            session.abort();
        }
        active.reset_response();
        active.is_cancelled = true;
        active.is_completed = true;
        active.is_successful = false;
        let snapshot = active.snapshot();
        self.emit(LivePolkitEvent::FlowChanged { flow: snapshot.clone() });
        self.emit(LivePolkitEvent::AuthenticationCancelled {
            flow: snapshot,
            by_daemon,
        });
        active.completion.complete(AgentCompletion::Cancelled(
            if by_daemon {
                "authentication request cancelled by polkit daemon".into()
            } else {
                "authentication request cancelled by user".into()
            },
        ));
        self.start_next();
        Ok(())
    }
}

/// Handle to a live polkit authentication agent registered on a bus.
pub struct LivePolkitAgent {
    path: String,
    command_tx: Sender<WorkerMessage>,
    events: Receiver<LivePolkitEvent>,
    worker: Option<JoinHandle<()>>,
    registered: Arc<AtomicBool>,
}

impl LivePolkitAgent {
    /// Connects to `address` (`session`, `system`, or an explicit address
    /// such as a private `unix:path=...` test bus), serves the agent object at
    /// `config.object_path` and registers with the polkit authority. Returns
    /// synchronously once registration succeeds or fails.
    pub fn start(
        address: &str,
        config: LivePolkitConfig,
        helper: impl Into<PathBuf>,
        helper_args: Vec<String>,
        pam_service: impl Into<String>,
    ) -> Result<Self, String> {
        let helper = helper.into();
        let pam_service = pam_service.into();
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let path = config.object_path.clone();
        let registered = Arc::new(AtomicBool::new(false));
        let registered_thread = registered.clone();
        let address = address.to_string();
        let thread_command_tx = command_tx.clone();
        let worker = thread::Builder::new()
            .name("kani-polkit-agent".into())
            .spawn(move || {
                agent_worker_main(
                    address,
                    config,
                    helper,
                    helper_args,
                    pam_service,
                    thread_command_tx,
                    command_rx,
                    event_tx,
                    ready_tx,
                    registered_thread,
                )
            })
            .map_err(|err| format!("failed to spawn polkit agent thread: {err}"))?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Self {
                path,
                command_tx,
                events: event_rx,
                worker: Some(worker),
                registered,
            }),
            Ok(Err(err)) => {
                let _ = worker.join();
                Err(err)
            }
            Err(_) => Err("timed out starting polkit agent".into()),
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn is_registered(&self) -> bool {
        self.registered.load(Ordering::Acquire)
    }

    /// Submits a user response to the active flow; the secret is forwarded to
    /// the helper process and never logged.
    pub fn submit(&self, value: impl Into<String>) -> Result<(), String> {
        self.command_tx
            .send(WorkerMessage::Submit(value.into()))
            .map_err(|_| "polkit agent worker stopped".into())
    }

    pub fn cancel(&self) -> Result<(), String> {
        self.command_tx
            .send(WorkerMessage::CancelUser)
            .map_err(|_| "polkit agent worker stopped".into())
    }

    pub fn try_next_event(&self) -> Option<LivePolkitEvent> {
        self.events.try_recv().ok()
    }

    pub fn drain_events(&self) -> Vec<LivePolkitEvent> {
        self.events.try_iter().collect()
    }

    pub fn shutdown(&mut self) {
        let _ = self.command_tx.send(WorkerMessage::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for LivePolkitAgent {
    fn drop(&mut self) {
        let _ = self.command_tx.send(WorkerMessage::Shutdown);
        if let Some(worker) = self.worker.take() {
            let deadline = std::time::Instant::now() + Duration::from_millis(500);
            while !worker.is_finished() && std::time::Instant::now() < deadline {
                thread::sleep(Duration::from_millis(2));
            }
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn agent_worker_main(
    address: String,
    config: LivePolkitConfig,
    helper: PathBuf,
    helper_args: Vec<String>,
    pam_service: String,
    command_tx: Sender<WorkerMessage>,
    command_rx: Receiver<WorkerMessage>,
    event_tx: Sender<LivePolkitEvent>,
    ready_tx: mpsc::SyncSender<Result<(), String>>,
    registered: Arc<AtomicBool>,
) {
    let connection = match connect_async(&address) {
        Ok(connection) => connection,
        Err(err) => {
            let _ = ready_tx.send(Err(err));
            return;
        }
    };
    let interface = AuthenticationAgentIface {
        tx: Mutex::new(command_tx.clone()),
    };
    if let Err(err) = zbus::block_on(async {
        connection
            .object_server()
            .at(config.object_path.as_str(), interface)
            .await
            .map_err(|err| format!("failed to serve polkit agent at {}: {err}", config.object_path))
    }) {
        let _ = ready_tx.send(Err(err));
        return;
    }
    if let Err(err) = register_authority(&connection, &config) {
        let _ = zbus::block_on(async {
            let _ = connection
                .object_server()
                .remove::<AuthenticationAgentIface, _>(config.object_path.as_str())
                .await;
        });
        let _ = ready_tx.send(Err(err));
        return;
    }
    registered.store(true, Ordering::Release);
    let _ = event_tx.send(LivePolkitEvent::RegistrationChanged { registered: true });
    let _ = ready_tx.send(Ok(()));

    let mut worker = AgentWorker {
        connection: connection.clone(),
        config: config.clone(),
        helper,
        helper_args,
        pam_service,
        events: event_tx.clone(),
        pam_wake: command_tx.clone(),
        active: None,
        queue: VecDeque::new(),
        registered: true,
    };

    loop {
        // Block indefinitely when idle: interface calls, submits and PAM
        // reader wakeups all arrive on the same channel. A slow 1s safety
        // poll runs only while a PAM session is active (missed-wake guard),
        // replacing the previous constant 20ms poll.
        let timeout = if worker.active.is_some() {
            Duration::from_secs(1)
        } else {
            Duration::from_secs(3600)
        };
        match command_rx.recv_timeout(timeout) {
            Ok(message) => {
                if !worker.handle_message(message) {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                worker.poll_active();
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if worker.active.is_some() {
            worker.poll_active();
        }
    }

    if let Some(mut active) = worker.active.take() {
        if let Some(mut session) = active.session.take() {
            session.abort();
        }
        active.completion.complete(AgentCompletion::Cancelled(
            "polkit agent shutting down".into(),
        ));
    }
    while let Some(pending) = worker.queue.pop_front() {
        pending.completion.complete(AgentCompletion::Cancelled(
            "polkit agent shutting down".into(),
        ));
    }
    if worker.registered {
        let _ = unregister_authority(&connection, &config);
        worker.registered = false;
        registered.store(false, Ordering::Release);
        let _ = event_tx.send(LivePolkitEvent::RegistrationChanged { registered: false });
    }
    let _ = zbus::block_on(async {
        let _ = connection
            .object_server()
            .remove::<AuthenticationAgentIface, _>(config.object_path.as_str())
            .await;
    });
    let _ = zbus::block_on(connection.close());
}

fn connect_async(address: &str) -> Result<zbus::Connection, String> {
    zbus::block_on(async {
        let builder = match address {
            "session" => zbus::connection::Builder::session(),
            "system" => zbus::connection::Builder::system(),
            other => zbus::connection::Builder::address(other),
        }
        .map_err(|err| format!("invalid bus address '{address}': {err}"))?;
        builder
            .build()
            .await
            .map_err(|err| format!("failed to connect {address}: {err}"))
    })
}

fn polkit_subject(config: &LivePolkitConfig) -> (String, HashMap<String, OwnedValue>) {
    let mut details = HashMap::new();
    if let Some(session_id) = &config.session_id {
        details.insert(
            "session-id".into(),
            OwnedValue::try_from(zbus::zvariant::Value::from(session_id.clone()))
                .expect("string is a D-Bus value"),
        );
        ("unix-session".into(), details)
    } else {
        details.insert("pid".into(), OwnedValue::from(std::process::id()));
        let start_time = std::fs::read_to_string("/proc/self/stat")
            .ok()
            .and_then(|stat| {
                let close = stat.rfind(')')?;
                stat[close + 1..]
                    .split_whitespace()
                    .nth(19)?
                    .parse::<u64>()
                    .ok()
            })
            .unwrap_or(0);
        details.insert("start-time".into(), OwnedValue::from(start_time));
        details.insert("uid".into(), OwnedValue::from(config.uid));
        ("unix-process".into(), details)
    }
}

fn is_unknown_method(error: &zbus::Error) -> bool {
    matches!(error, zbus::Error::MethodError(name, _, _) if name.to_string().ends_with("UnknownMethod"))
}

fn register_authority(
    connection: &zbus::Connection,
    config: &LivePolkitConfig,
) -> Result<(), String> {
    let subject = polkit_subject(config);
    let locale = config.locale.clone();
    let path = config.object_path.clone();
    let options = if config.fallback {
        let mut map = HashMap::new();
        map.insert("fallback".to_string(), OwnedValue::from(true));
        map
    } else {
        HashMap::new()
    };
    let result = zbus::block_on(connection.call_method(
        Some(POLKIT_SERVICE),
        POLKIT_AUTHORITY_PATH,
        Some(POLKIT_AUTHORITY_INTERFACE),
        "RegisterAuthenticationAgentWithOptions",
        &(subject.clone(), locale.clone(), path.clone(), options),
    ));
    match result {
        Ok(_) => Ok(()),
        Err(err) if is_unknown_method(&err) => {
            let subject = polkit_subject(config);
            zbus::block_on(async {
                connection
                    .call_method(
                        Some(POLKIT_SERVICE),
                        POLKIT_AUTHORITY_PATH,
                        Some(POLKIT_AUTHORITY_INTERFACE),
                        "RegisterAuthenticationAgent",
                        &(subject, locale, path),
                    )
                    .await
                    .map(|_| ())
                    .map_err(|err| format!("polkit agent registration failed: {err}"))
            })
        }
        Err(err) => Err(format!("polkit agent registration failed: {err}")),
    }
}

fn unregister_authority(
    connection: &zbus::Connection,
    config: &LivePolkitConfig,
) -> Result<(), String> {
    let subject = polkit_subject(config);
    let path = config.object_path.clone();
    zbus::block_on(async {
        connection
            .call_method(
                Some(POLKIT_SERVICE),
                POLKIT_AUTHORITY_PATH,
                Some(POLKIT_AUTHORITY_INTERFACE),
                "UnregisterAuthenticationAgent",
                &(subject, path),
            )
            .await
            .map(|_| ())
            .map_err(|err| format!("polkit agent unregistration failed: {err}"))
    })
}

/// Returns the default external PAM helper path if available: explicit
/// `KANI_PAM_HELPER`, a sibling `kani-pam-helper` next to the current
/// executable, or `kani-pam-helper` in `PATH`.
pub fn resolve_pam_helper() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("KANI_PAM_HELPER") {
        let path = PathBuf::from(&value);
        if !path.as_os_str().is_empty() {
            if path.is_file() {
                return Some(path);
            }
            if path.components().count() == 1 {
                if let Some(path_var) = std::env::var_os("PATH") {
                    for dir in std::env::split_paths(&path_var) {
                        let candidate = dir.join(&path);
                        if candidate.is_file() {
                            return Some(candidate);
                        }
                    }
                }
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("kani-pam-helper");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("kani-pam-helper");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Reads `KANI_PAM_HELPER_ARGS` as whitespace-separated helper arguments.
pub fn pam_helper_args_from_env() -> Vec<String> {
    std::env::var("KANI_PAM_HELPER_ARGS")
        .ok()
        .map(|value| {
            value
                .split_whitespace()
                .filter(|arg| !arg.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

impl std::fmt::Debug for LivePamSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LivePamSession")
            .field("aborted", &self.aborted)
            .field("finished", &self.finished)
            .finish()
    }
}
