// SPDX-License-Identifier: AGPL-3.0-only
//! Injectable PAM transports and the external-helper subprocess driver.
//!
//! [`PamTransport`] is the only boundary the state machine uses for I/O.
//! Production code uses [`ProcessPamTransport`] to talk to an external helper
//! over stdin/stdout with length-prefixed JSON frames; tests use
//! [`MemoryPamTransport`] or the reference `kani-pam-helper` binary.
//!
//! Threading: `ProcessPamTransport` owns the child process and one reader
//! thread that decodes stdout frames into a channel. `recv(timeout)` blocks
//! the calling thread up to `timeout`; no shell/QML thread is spawned
//! implicitly and construction performs no I/O beyond the explicit spawn.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use kani_shell::services::polkit_pam::PamError;

use super::protocol::{HelperMessage, HostMessage, PamResult};
use super::state::{PamEvent, PamState};
use crate::codec::{FrameDecoder, encode_frame};

/// Default timeout for a helper response frame.
pub const DEFAULT_PAM_TIMEOUT: Duration = Duration::from_secs(30);

/// Transport boundary between the PAM state machine and the helper.
pub trait PamTransport {
    /// Sends one host message to the helper.
    fn send(&mut self, message: &HostMessage) -> Result<(), PamError>;

    /// Waits up to `timeout` for the next helper message.
    ///
    /// Returns `Ok(None)` when no message arrived before the timeout. A closed
    /// or malformed helper stream must return an error.
    fn recv(&mut self, timeout: Duration) -> Result<Option<HelperMessage>, PamError>;

    /// Terminates the helper and releases its resources. Must be idempotent.
    fn abort(&mut self);
}

/// Deterministic in-memory transport used by pure tests and headless shells.
#[derive(Debug, Default)]
pub struct MemoryPamTransport {
    outgoing: VecDeque<HelperMessage>,
    /// Every host message passed to [`Self::send`].
    pub sent: Vec<HostMessage>,
    /// If set, [`Self::send`] fails with this message.
    pub fail_send: Option<String>,
    /// If set, [`Self::recv`] fails with this message.
    pub fail_recv: Option<String>,
    /// When true an empty queue returns a closed-stream error instead of a
    /// timeout (`Ok(None)`).
    pub close_when_empty: bool,
    /// Set once [`Self::abort`] is called.
    pub aborted: bool,
}

impl MemoryPamTransport {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a transport preloaded with helper messages.
    pub fn with_messages(
        messages: impl IntoIterator<Item = HelperMessage>,
    ) -> Self {
        Self {
            outgoing: messages.into_iter().collect(),
            ..Self::default()
        }
    }

    /// Queues another helper message.
    pub fn push(&mut self, message: HelperMessage) {
        self.outgoing.push_back(message);
    }

    /// Number of queued helper messages not yet delivered.
    pub fn queued(&self) -> usize {
        self.outgoing.len()
    }
}

impl PamTransport for MemoryPamTransport {
    fn send(&mut self, message: &HostMessage) -> Result<(), PamError> {
        if self.aborted {
            return Err(PamError::Aborted);
        }
        if let Some(message) = &self.fail_send {
            return Err(PamError::ConversationFailed(message.clone()));
        }
        self.sent.push(message.clone());
        Ok(())
    }

    fn recv(&mut self, _timeout: Duration) -> Result<Option<HelperMessage>, PamError> {
        if let Some(message) = &self.fail_recv {
            return Err(PamError::ConversationFailed(message.clone()));
        }
        if let Some(message) = self.outgoing.pop_front() {
            return Ok(Some(message));
        }
        if self.close_when_empty {
            return Err(PamError::ConversationFailed(
                "PAM helper closed the connection".into(),
            ));
        }
        Ok(None)
    }

    fn abort(&mut self) {
        self.aborted = true;
    }
}

/// Subprocess transport speaking length-prefixed JSON to an external helper.
///
/// A real PAM helper is expected to be supplied by the distribution (it is
/// the only process that links libpam). The reference helper shipped in this
/// crate (`kani-pam-helper`) speaks the same protocol without loading PAM and
/// exists for integration tests and protocol development.
pub struct ProcessPamTransport {
    child: Child,
    stdin: Option<ChildStdin>,
    receiver: Receiver<Result<HelperMessage, PamError>>,
    aborted: bool,
}

impl ProcessPamTransport {
    /// Spawns `program` with no arguments using the current environment.
    pub fn spawn(program: impl AsRef<OsStr>) -> Result<Self, PamError> {
        Self::spawn_command(Command::new(program))
    }

    /// Spawns `program` with explicit arguments.
    pub fn spawn_with_args<I, S>(
        program: impl AsRef<OsStr>,
        args: I,
    ) -> Result<Self, PamError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut command = Command::new(program);
        command.args(args);
        Self::spawn_command(command)
    }

    /// Spawns a fully configured [`Command`], wiring its stdin/stdout to the
    /// framing protocol. `stderr` is inherited unless the caller changed it;
    /// stdout and stdin are always replaced with pipes.
    pub fn spawn_command(mut command: Command) -> Result<Self, PamError> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn().map_err(|err| {
            PamError::ServiceError(format!("failed to spawn PAM helper: {err}"))
        })?;
        let stdin = child.stdin.take().ok_or_else(|| {
            let _ = child.kill();
            let _ = child.wait();
            PamError::ServiceError("PAM helper stdin pipe unavailable".into())
        })?;
        let mut stdout = child.stdout.take().ok_or_else(|| {
            let _ = child.kill();
            let _ = child.wait();
            PamError::ServiceError("PAM helper stdout pipe unavailable".into())
        })?;
        let (tx, rx): (
            Sender<Result<HelperMessage, PamError>>,
            Receiver<Result<HelperMessage, PamError>>,
        ) = mpsc::channel();
        thread::Builder::new()
            .name("kani-pam-reader".into())
            .spawn(move || {
                let mut decoder = FrameDecoder::default();
                let mut chunk = [0u8; 4096];
                let mut terminal = false;
                loop {
                    match stdout.read(&mut chunk) {
                        Ok(0) => {
                            if !terminal {
                                let _ = tx.send(Err(PamError::ConversationFailed(
                                    "PAM helper closed stdout without a result".into(),
                                )));
                            }
                            break;
                        }
                        Ok(count) => {
                            decoder.push(&chunk[..count]);
                            loop {
                                match decoder.next_json::<HelperMessage>() {
                                    Ok(Some(message)) => {
                                        terminal = matches!(
                                            message,
                                            HelperMessage::Completed { .. }
                                                | HelperMessage::Error { .. }
                                        );
                                        if tx.send(Ok(message)).is_err() {
                                            return;
                                        }
                                        if terminal {
                                            return;
                                        }
                                    }
                                    Ok(None) => break,
                                    Err(err) => {
                                        let _ = tx.send(Err(PamError::ConversationFailed(
                                            format!("malformed PAM helper frame: {err}"),
                                        )));
                                        return;
                                    }
                                }
                            }
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(err) => {
                            let _ = tx.send(Err(PamError::ConversationFailed(format!(
                                "failed to read PAM helper stdout: {err}"
                            ))));
                            break;
                        }
                    }
                }
            })
            .map_err(|err| {
                PamError::ServiceError(format!("failed to spawn PAM reader thread: {err}"))
            })?;
        Ok(Self {
            child,
            stdin: Some(stdin),
            receiver: rx,
            aborted: false,
        })
    }

    /// Whether [`Self::abort`] has terminated the helper.
    pub fn is_aborted(&self) -> bool {
        self.aborted
    }
}

impl PamTransport for ProcessPamTransport {
    fn send(&mut self, message: &HostMessage) -> Result<(), PamError> {
        if self.aborted {
            return Err(PamError::Aborted);
        }
        let frame = encode_frame(message).map_err(|err| {
            PamError::ConversationFailed(format!("failed to encode PAM frame: {err}"))
        })?;
        let stdin = self.stdin.as_mut().ok_or(PamError::Aborted)?;
        stdin.write_all(&frame).map_err(|err| {
            PamError::ConversationFailed(format!("failed to write PAM helper stdin: {err}"))
        })?;
        stdin.flush().map_err(|err| {
            PamError::ConversationFailed(format!("failed to flush PAM helper stdin: {err}"))
        })
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<HelperMessage>, PamError> {
        if self.aborted {
            return Err(PamError::Aborted);
        }
        match self.receiver.recv_timeout(timeout) {
            Ok(Ok(message)) => Ok(Some(message)),
            Ok(Err(err)) => Err(err),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(PamError::ConversationFailed(
                "PAM helper channel disconnected".into(),
            )),
        }
    }

    fn abort(&mut self) {
        if self.aborted {
            return;
        }
        self.aborted = true;
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for ProcessPamTransport {
    fn drop(&mut self) {
        self.abort();
    }
}

/// High-level PAM conversation driver: state machine + transport + timeout.
pub struct PamConversation<T: PamTransport = ProcessPamTransport> {
    transport: T,
    state: PamState,
    pending: VecDeque<PamEvent>,
    timeout: Duration,
}

impl<T: PamTransport> PamConversation<T> {
    /// Creates a conversation with the default 30 s response timeout.
    pub fn new(transport: T) -> Self {
        Self::with_timeout(transport, DEFAULT_PAM_TIMEOUT)
    }

    pub fn with_timeout(transport: T, timeout: Duration) -> Self {
        Self {
            transport,
            state: PamState::new(),
            pending: VecDeque::new(),
            timeout,
        }
    }

    pub fn state(&self) -> &PamState {
        &self.state
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    /// Starts authentication and sends [`HostMessage::Start`].
    pub fn start(
        &mut self,
        user: impl Into<String>,
        service: impl Into<String>,
        config_dir: Option<String>,
    ) -> Result<(), PamError> {
        if self.state.is_active() {
            return Err(PamError::ConversationFailed(
                "PAM conversation already active".into(),
            ));
        }
        self.pending.clear();
        let start = self.state.start(user, service, config_dir)?;
        if let Err(err) = self.transport.send(&start) {
            self.pending.extend(self.state.timeout(format!(
                "failed to send PAM start request: {err}"
            )));
            return Err(err);
        }
        Ok(())
    }

    /// Sends a response to the current prompt.
    pub fn respond(&mut self, value: impl Into<String>) -> Result<(), PamError> {
        let response = self.state.respond(value)?;
        if let Err(err) = self.transport.send(&response) {
            self.pending.extend(self.state.timeout(format!(
                "failed to send PAM response: {err}"
            )));
            return Err(err);
        }
        Ok(())
    }

    /// Aborts an active conversation (idempotent). Sends a best-effort abort
    /// and always terminates the helper.
    pub fn abort(&mut self) {
        if self.state.is_active() {
            let _ = self.transport.send(&HostMessage::Abort);
            let _ = self.state.abort();
        }
        self.transport.abort();
        self.pending.clear();
    }

    /// Returns the next event, waiting up to `timeout()` for helper output.
    ///
    /// Returns `Ok(None)` when the conversation is idle/terminal and no
    /// queued events remain. A timeout terminates the helper and yields the
    /// error + `Completed(Error)` event pair (each returned one per call).
    pub fn next_event(&mut self) -> Result<Option<PamEvent>, PamError> {
        if let Some(event) = self.pending.pop_front() {
            return Ok(Some(event));
        }
        if !self.state.is_active() {
            return Ok(None);
        }
        match self.transport.recv(self.timeout) {
            Ok(Some(message)) => {
                let events = self.state.feed(message);
                self.pending.extend(events);
                Ok(self.pending.pop_front())
            }
            Ok(None) => {
                let events = self.state.timeout(format!(
                    "timed out after {:?} waiting for PAM helper",
                    self.timeout
                ));
                self.pending.extend(events);
                self.transport.abort();
                Ok(self.pending.pop_front())
            }
            Err(PamError::Aborted) => {
                let events = self.state.timeout("PAM helper aborted");
                self.pending.extend(events);
                Ok(self.pending.pop_front())
            }
            Err(err) => {
                let events = self.state.timeout(format!("PAM helper transport error: {err}"));
                self.pending.extend(events);
                self.transport.abort();
                Ok(self.pending.pop_front())
            }
        }
    }

    /// Non-blocking variant of [`Self::next_event`] that polls the transport
    /// with a zero timeout.
    pub fn try_next_event(&mut self) -> Result<Option<PamEvent>, PamError> {
        if let Some(event) = self.pending.pop_front() {
            return Ok(Some(event));
        }
        if !self.state.is_active() {
            return Ok(None);
        }
        match self.transport.recv(Duration::ZERO) {
            Ok(Some(message)) => {
                let events = self.state.feed(message);
                self.pending.extend(events);
                Ok(self.pending.pop_front())
            }
            Ok(None) => Ok(None),
            Err(err) => {
                let events = self.state.timeout(format!("PAM helper transport error: {err}"));
                self.pending.extend(events);
                self.transport.abort();
                Ok(self.pending.pop_front())
            }
        }
    }

    /// Convenience helper: drives the conversation until `Completed` is seen,
    /// returning all events in order. If the scripted answers run out the
    /// conversation is aborted and an error + `Completed(Error)` pair is
    /// appended.
    pub fn collect_until_complete(
        &mut self,
        answers: impl IntoIterator<Item = String>,
    ) -> Vec<PamEvent> {
        let mut answers = answers.into_iter();
        let mut events = Vec::new();
        loop {
            match self.next_event() {
                Ok(Some(event)) => {
                    let is_response = matches!(
                        event,
                        PamEvent::Message {
                            response_required: true,
                            ..
                        }
                    );
                    let terminal = matches!(event, PamEvent::Completed(_));
                    events.push(event);
                    if is_response {
                        if let Some(answer) = answers.next() {
                            let _ = self.respond(answer);
                        } else {
                            self.abort();
                            events.push(PamEvent::Error(PamError::Aborted));
                            events.push(PamEvent::Completed(PamResult::Error));
                            break;
                        }
                    }
                    if terminal {
                        break;
                    }
                }
                Ok(None) => break,
                Err(err) => {
                    events.push(PamEvent::Error(err));
                    events.push(PamEvent::Completed(PamResult::Error));
                    break;
                }
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pam::protocol::{PamResult, PromptKind};

    fn prompt() -> HelperMessage {
        HelperMessage::prompt("Password: ", PromptKind::Secret, false, true)
    }

    #[test]
    fn memory_transport_drives_conversation_to_success() {
        let transport = MemoryPamTransport::with_messages([
            prompt(),
            HelperMessage::Completed { result: PamResult::Success },
        ]);
        let mut conversation = PamConversation::new(transport);
        conversation.start("alice", "login", None).unwrap();
        assert_eq!(conversation.state().phase(), crate::pam::PamPhase::Authenticating);

        let first = conversation.next_event().unwrap().unwrap();
        assert!(matches!(
            first,
            PamEvent::Message {
                response_required: true,
                response_visible: false,
                kind: PromptKind::Secret,
                ..
            }
        ));
        conversation.respond("secret").unwrap();
        let completed = conversation.next_event().unwrap().unwrap();
        assert_eq!(completed, PamEvent::Completed(PamResult::Success));
        assert!(conversation.next_event().unwrap().is_none());

        let sent = &conversation.transport().sent;
        assert_eq!(sent.len(), 2);
        assert!(matches!(sent[0], HostMessage::Start { .. }));
        assert_eq!(sent[1], HostMessage::Response { value: "secret".into() });
    }

    #[test]
    fn timeout_and_transport_errors_emit_error_and_completed() {
        let transport = MemoryPamTransport::new();
        let mut conversation = PamConversation::with_timeout(transport, Duration::from_millis(1));
        conversation.start("alice", "login", None).unwrap();
        let first = conversation.next_event().unwrap().unwrap();
        assert!(matches!(first, PamEvent::Error(PamError::ConversationFailed(_))));
        let second = conversation.next_event().unwrap().unwrap();
        assert_eq!(second, PamEvent::Completed(PamResult::Error));
        assert!(conversation.transport().aborted);
        assert!(conversation.next_event().unwrap().is_none());

        let mut failing = MemoryPamTransport::new();
        failing.fail_recv = Some("connection reset".into());
        let mut conversation = PamConversation::new(failing);
        conversation.start("alice", "login", None).unwrap();
        let first = conversation.next_event().unwrap().unwrap();
        assert!(matches!(first, PamEvent::Error(PamError::ConversationFailed(_))));
        assert_eq!(
            conversation.next_event().unwrap().unwrap(),
            PamEvent::Completed(PamResult::Error)
        );
        assert!(conversation.transport().aborted);
    }

    #[test]
    fn send_failure_aborts_and_close_after_message_is_error() {
        let mut transport = MemoryPamTransport::new();
        transport.fail_send = Some("broken pipe".into());
        let mut conversation = PamConversation::new(transport);
        assert!(conversation.start("alice", "login", None).is_err());
        let first = conversation.next_event().unwrap().unwrap();
        assert!(matches!(first, PamEvent::Error(_)));
        assert_eq!(
            conversation.next_event().unwrap().unwrap(),
            PamEvent::Completed(PamResult::Error)
        );

        let mut transport = MemoryPamTransport::with_messages([prompt()]);
        transport.close_when_empty = true;
        let mut conversation = PamConversation::new(transport);
        conversation.start("alice", "login", None).unwrap();
        assert!(matches!(conversation.next_event().unwrap().unwrap(), PamEvent::Message { .. }));
        conversation.respond("pw").unwrap();
        assert!(matches!(conversation.next_event().unwrap().unwrap(), PamEvent::Error(_)));
        assert_eq!(
            conversation.next_event().unwrap().unwrap(),
            PamEvent::Completed(PamResult::Error)
        );
    }

    #[test]
    fn abort_is_idempotent_and_respond_rejected_without_prompt() {
        let mut conversation = PamConversation::new(MemoryPamTransport::new());
        conversation.abort();
        assert!(conversation.transport().aborted);
        // A conversation whose transport was aborted cannot be restarted.
        assert!(conversation.start("alice", "login", None).is_err());

        let mut conversation = PamConversation::new(MemoryPamTransport::new());
        conversation.start("alice", "login", None).unwrap();
        assert!(conversation.respond("pw").is_err());
        conversation.abort();
        assert!(conversation.next_event().unwrap().is_none());
        assert!(conversation
            .transport()
            .sent
            .iter()
            .any(|msg| matches!(msg, HostMessage::Abort)));
    }

    #[test]
    fn collect_helper_answers_prompts_until_complete() {
        let transport = MemoryPamTransport::with_messages([
            HelperMessage::prompt("User: ", PromptKind::Echo, false, true),
            HelperMessage::prompt("Password: ", PromptKind::Secret, false, true),
            HelperMessage::Completed { result: PamResult::Failed },
        ]);
        let mut conversation = PamConversation::new(transport);
        conversation.start("alice", "login", None).unwrap();
        let events = conversation.collect_until_complete(vec!["alice".into(), "bad".into()]);
        assert_eq!(events.len(), 3);
        assert_eq!(events[2], PamEvent::Completed(PamResult::Failed));
        let sent = &conversation.transport().sent;
        assert_eq!(sent.len(), 3);
        assert_eq!(sent[1], HostMessage::Response { value: "alice".into() });
        assert_eq!(sent[2], HostMessage::Response { value: "bad".into() });
    }
}
