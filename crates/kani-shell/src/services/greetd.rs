//! Greetd IPC client and state machine (`Quickshell.Services.Greetd`).
//!
//! Greetd speaks newline-delimited JSON over a Unix stream socket (normally
//! `$GREETD_SOCK`). The protocol is injectable through [`GreetdTransport`] so
//! tests can drive the whole session flow without starting greetd; the real
//! client is [`UnixGreetdClient`] using [`std::os::unix::net::UnixStream`].

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::json::{self, JsonValue};

/// Greetd lifecycle state, matching `Quickshell.Services.Greetd.GreetdState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GreetdState {
    #[default]
    Inactive,
    Authenticating,
    ReadyToLaunch,
    Launching,
    Launched,
}

impl GreetdState {
    pub fn as_str(self) -> &'static str {
        match self {
            GreetdState::Inactive => "Inactive",
            GreetdState::Authenticating => "Authenticating",
            GreetdState::ReadyToLaunch => "ReadyToLaunch",
            GreetdState::Launching => "Launching",
            GreetdState::Launched => "Launched",
        }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            GreetdState::Inactive => 0,
            GreetdState::Authenticating => 1,
            GreetdState::ReadyToLaunch => 2,
            GreetdState::Launching => 3,
            GreetdState::Launched => 4,
        }
    }
}

impl std::fmt::Display for GreetdState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Request sent to greetd.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GreetdRequest {
    CreateSession { username: String },
    PostAuthMessageResponse { response: Option<String> },
    CancelSession,
    StartSession { cmd: Vec<String>, env: Vec<String> },
}

impl GreetdRequest {
    pub fn to_json(&self) -> String {
        let value = match self {
            GreetdRequest::CreateSession { username } => json::object([
                ("type", JsonValue::String("create_session".into())),
                ("username", JsonValue::String(username.clone())),
            ]),
            GreetdRequest::PostAuthMessageResponse { response } => json::object([
                (
                    "type",
                    JsonValue::String("post_auth_message_response".into()),
                ),
                (
                    "response",
                    response
                        .clone()
                        .map(JsonValue::String)
                        .unwrap_or(JsonValue::Null),
                ),
            ]),
            GreetdRequest::CancelSession => json::object([(
                "type",
                JsonValue::String("cancel_session".into()),
            )]),
            GreetdRequest::StartSession { cmd, env } => json::object([
                ("type", JsonValue::String("start_session".into())),
                (
                    "cmd",
                    JsonValue::Array(cmd.iter().cloned().map(JsonValue::String).collect()),
                ),
                (
                    "env",
                    JsonValue::Array(env.iter().cloned().map(JsonValue::String).collect()),
                ),
            ]),
        };
        value.to_json_string()
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let value = json::parse(text)?;
        match value.get_str("type") {
            Some("create_session") => Ok(GreetdRequest::CreateSession {
                username: value
                    .get_str("username")
                    .ok_or_else(|| "missing username".to_string())?
                    .to_string(),
            }),
            Some("post_auth_message_response") => {
                let response = match value.get("response") {
                    Some(JsonValue::Null) | None => None,
                    Some(JsonValue::String(text)) => Some(text.clone()),
                    Some(_) => return Err("response must be a string or null".into()),
                };
                Ok(GreetdRequest::PostAuthMessageResponse { response })
            }
            Some("cancel_session") => Ok(GreetdRequest::CancelSession),
            Some("start_session") => {
                let cmd = value
                    .get_array("cmd")
                    .ok_or_else(|| "missing cmd".to_string())?
                    .iter()
                    .map(|item| {
                        item.as_str()
                            .map(str::to_string)
                            .ok_or_else(|| "cmd entries must be strings".to_string())
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let env = value
                    .get_array("env")
                    .unwrap_or(&[])
                    .iter()
                    .map(|item| {
                        item.as_str()
                            .map(str::to_string)
                            .ok_or_else(|| "env entries must be strings".to_string())
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(GreetdRequest::StartSession { cmd, env })
            }
            other => Err(format!("unknown greetd request type: {other:?}")),
        }
    }
}

/// Response sent by greetd.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GreetdResponse {
    AuthMessage {
        auth_message_type: String,
        auth_message: String,
    },
    Success,
    Error {
        error_type: String,
        description: String,
    },
}

impl GreetdResponse {
    pub fn parse(text: &str) -> Result<Self, String> {
        let value = json::parse(text)?;
        match value.get_str("type") {
            Some("auth_message") => Ok(GreetdResponse::AuthMessage {
                auth_message_type: value
                    .get_str("auth_message_type")
                    .unwrap_or("info")
                    .to_string(),
                auth_message: value
                    .get_str("auth_message")
                    .unwrap_or("")
                    .to_string(),
            }),
            Some("success") => Ok(GreetdResponse::Success),
            Some("error") => Ok(GreetdResponse::Error {
                error_type: value.get_str("error_type").unwrap_or("error").to_string(),
                description: value
                    .get_str("description")
                    .unwrap_or("")
                    .to_string(),
            }),
            other => Err(format!("unknown greetd response type: {other:?}")),
        }
    }

    pub fn to_json(&self) -> String {
        match self {
            GreetdResponse::AuthMessage {
                auth_message_type,
                auth_message,
            } => json::object([
                ("type", JsonValue::String("auth_message".into())),
                (
                    "auth_message_type",
                    JsonValue::String(auth_message_type.clone()),
                ),
                ("auth_message", JsonValue::String(auth_message.clone())),
            ])
            .to_json_string(),
            GreetdResponse::Success => {
                json::object([("type", JsonValue::String("success".into()))]).to_json_string()
            }
            GreetdResponse::Error {
                error_type,
                description,
            } => json::object([
                ("type", JsonValue::String("error".into())),
                ("error_type", JsonValue::String(error_type.clone())),
                ("description", JsonValue::String(description.clone())),
            ])
            .to_json_string(),
        }
    }
}

/// Events emitted by [`GreetdSession`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GreetdEvent {
    /// Authentication message; `error` is true for error-type messages,
    /// `response_required` is true for visible/secret prompts.
    AuthMessage {
        message: String,
        error: bool,
        response_required: bool,
        echo_response: bool,
    },
    AuthFailure { message: String },
    ReadyToLaunch,
    Launched,
    Error { error: String },
    StateChanged(GreetdState),
    UserChanged(String),
}

/// Injectable greetd transport.
pub trait GreetdTransport {
    fn send_request(&mut self, request: &GreetdRequest) -> Result<(), String>;
    fn read_response(&mut self) -> Result<GreetdResponse, String>;
}

/// Scripted in-memory transport for tests.
#[derive(Debug, Default)]
pub struct MemoryGreetdTransport {
    responses: VecDeque<GreetdResponse>,
    pub requests: Vec<GreetdRequest>,
    pub fail_send: Option<String>,
}

impl MemoryGreetdTransport {
    pub fn new(responses: impl IntoIterator<Item = GreetdResponse>) -> Self {
        Self {
            responses: responses.into_iter().collect(),
            requests: Vec::new(),
            fail_send: None,
        }
    }

    pub fn push(&mut self, response: GreetdResponse) {
        self.responses.push_back(response);
    }
}

impl GreetdTransport for MemoryGreetdTransport {
    fn send_request(&mut self, request: &GreetdRequest) -> Result<(), String> {
        if let Some(message) = &self.fail_send {
            return Err(message.clone());
        }
        self.requests.push(request.clone());
        Ok(())
    }

    fn read_response(&mut self) -> Result<GreetdResponse, String> {
        self.responses
            .pop_front()
            .ok_or_else(|| "no scripted greetd response".into())
    }
}

/// Real greetd transport over a Unix stream socket.
pub struct UnixGreetdClient {
    stream: std::os::unix::net::UnixStream,
    buffer: Vec<u8>,
}

impl UnixGreetdClient {
    pub fn connect(path: impl AsRef<Path>) -> Result<Self, String> {
        let stream = std::os::unix::net::UnixStream::connect(path.as_ref()).map_err(|err| {
            format!(
                "failed to connect to greetd socket {}: {err}",
                path.as_ref().display()
            )
        })?;
        Ok(Self {
            stream,
            buffer: Vec::new(),
        })
    }

    /// Connects using `$GREETD_SOCK` or the conventional socket path.
    pub fn from_env() -> Result<Self, String> {
        let path = greetd_socket_path().ok_or_else(|| "GREETD_SOCK is not set".to_string())?;
        Self::connect(path)
    }

    pub fn with_timeout(self, timeout: Duration) -> Result<Self, String> {
        self.stream
            .set_read_timeout(Some(timeout))
            .map_err(|err| format!("failed to set greetd read timeout: {err}"))?;
        self.stream
            .set_write_timeout(Some(timeout))
            .map_err(|err| format!("failed to set greetd write timeout: {err}"))?;
        Ok(self)
    }

    pub fn set_timeout(&mut self, timeout: Option<Duration>) -> Result<(), String> {
        self.stream
            .set_read_timeout(timeout)
            .map_err(|err| format!("failed to set greetd read timeout: {err}"))?;
        self.stream
            .set_write_timeout(timeout)
            .map_err(|err| format!("failed to set greetd write timeout: {err}"))
    }
}

/// Returns the configured greetd socket path.
pub fn greetd_socket_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("GREETD_SOCK") {
        if !path.is_empty() {
            return Some(PathBuf::from(path));
        }
    }
    let default = PathBuf::from("/run/greetd-0/socket");
    default.exists().then_some(default)
}

impl GreetdTransport for UnixGreetdClient {
    fn send_request(&mut self, request: &GreetdRequest) -> Result<(), String> {
        let mut line = request.to_json();
        line.push('\n');
        self.stream
            .write_all(line.as_bytes())
            .map_err(|err| format!("failed to write greetd request: {err}"))?;
        self.stream
            .flush()
            .map_err(|err| format!("failed to flush greetd request: {err}"))
    }

    fn read_response(&mut self) -> Result<GreetdResponse, String> {
        loop {
            if let Some(newline) = self.buffer.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.buffer.drain(..=newline).collect();
                let text = String::from_utf8_lossy(&line);
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                return GreetdResponse::parse(trimmed);
            }
            // Some greetd implementations stream JSON objects without trailing
            // newlines; parse as soon as one balanced object is buffered.
            if let Some(end) = complete_json_object_len(&self.buffer) {
                let line: Vec<u8> = self.buffer.drain(..end).collect();
                let trimmed = String::from_utf8_lossy(&line).trim().to_string();
                if !trimmed.is_empty() {
                    return GreetdResponse::parse(&trimmed);
                }
                continue;
            }
            if self.buffer.len() > 1024 * 1024 {
                return Err("greetd response exceeded 1 MiB".into());
            }
            let mut chunk = [0u8; 4096];
            let read = self
                .stream
                .read(&mut chunk)
                .map_err(|err| format!("failed to read greetd response: {err}"))?;
            if read == 0 {
                if self.buffer.is_empty() {
                    return Err("greetd closed the connection".into());
                }
                let text = String::from_utf8_lossy(&self.buffer).trim().to_string();
                self.buffer.clear();
                if text.is_empty() {
                    return Err("greetd closed the connection".into());
                }
                return GreetdResponse::parse(&text);
            }
            self.buffer.extend_from_slice(&chunk[..read]);
        }
    }
}

fn complete_json_object_len(bytes: &[u8]) -> Option<usize> {
    let mut start = 0;
    while start < bytes.len() && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    if start >= bytes.len() || bytes[start] != b'{' {
        return None;
    }
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (offset, byte) in bytes[start..].iter().enumerate() {
        if in_string {
            if escaped {
                escaped = false;
            } else if *byte == b'\\' {
                escaped = true;
            } else if *byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(start + offset + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// High-level greetd client/state machine.
pub struct GreetdSession<T: GreetdTransport = UnixGreetdClient> {
    transport: T,
    state: GreetdState,
    user: String,
    pending_events: VecDeque<GreetdEvent>,
    last_error: Option<String>,
}

impl<T: GreetdTransport> GreetdSession<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            state: GreetdState::Inactive,
            user: String::new(),
            pending_events: VecDeque::new(),
            last_error: None,
        }
    }

    pub fn state(&self) -> GreetdState {
        self.state
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    pub fn is_available(&self) -> bool {
        true
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn drain_events(&mut self) -> Vec<GreetdEvent> {
        self.pending_events.drain(..).collect()
    }

    fn set_state(&mut self, state: GreetdState) {
        if self.state != state {
            self.state = state;
            self.pending_events.push_back(GreetdEvent::StateChanged(state));
        }
    }

    fn fail(&mut self, message: impl Into<String>) -> Result<(), String> {
        let message = message.into();
        self.last_error = Some(message.clone());
        self.pending_events
            .push_back(GreetdEvent::Error { error: message.clone() });
        Err(message)
    }

    /// Starts authentication for `username` (`create_session`).
    pub fn create_session(&mut self, username: impl Into<String>) -> Result<(), String> {
        let username = username.into();
        if username.is_empty() {
            return self.fail("greetd username must not be empty");
        }
        self.user = username.clone();
        self.pending_events
            .push_back(GreetdEvent::UserChanged(username.clone()));
        self.set_state(GreetdState::Authenticating);
        if let Err(err) = self
            .transport
            .send_request(&GreetdRequest::CreateSession { username })
        {
            self.set_state(GreetdState::Inactive);
            return self.fail(err);
        }
        self.next_response()
    }

    /// Sends a response to the current prompt (`post_auth_message_response`).
    pub fn respond(&mut self, response: impl Into<String>) -> Result<(), String> {
        if self.state != GreetdState::Authenticating {
            return self.fail("no greetd authentication in progress");
        }
        let response = response.into();
        let request = GreetdRequest::PostAuthMessageResponse {
            response: Some(response),
        };
        if let Err(err) = self.transport.send_request(&request) {
            self.set_state(GreetdState::Inactive);
            return self.fail(err);
        }
        self.next_response()
    }

    /// Sends an empty/null response (used for informational prompts).
    pub fn respond_none(&mut self) -> Result<(), String> {
        if self.state != GreetdState::Authenticating {
            return self.fail("no greetd authentication in progress");
        }
        let request = GreetdRequest::PostAuthMessageResponse { response: None };
        if let Err(err) = self.transport.send_request(&request) {
            self.set_state(GreetdState::Inactive);
            return self.fail(err);
        }
        self.next_response()
    }

    /// Cancels the active authentication/session (`cancel_session`).
    pub fn cancel_session(&mut self) -> Result<(), String> {
        let active = self.state != GreetdState::Inactive && self.state != GreetdState::Launched;
        if active {
            let _ = self.transport.send_request(&GreetdRequest::CancelSession);
        }
        self.set_state(GreetdState::Inactive);
        Ok(())
    }

    /// Starts the session once authentication succeeded.
    pub fn launch(
        &mut self,
        command: Vec<String>,
        environment: Vec<String>,
        quit: bool,
    ) -> Result<(), String> {
        if self.state != GreetdState::ReadyToLaunch {
            return self.fail("greetd session is not ready to launch");
        }
        if command.is_empty() {
            return self.fail("greetd launch command must not be empty");
        }
        self.set_state(GreetdState::Launching);
        let request = GreetdRequest::StartSession {
            cmd: command,
            env: environment,
        };
        if let Err(err) = self.transport.send_request(&request) {
            self.set_state(GreetdState::Inactive);
            return self.fail(err);
        }
        if quit {
            // Greetd reports success for `start_session` and exits; the client
            // reports Launched once the response arrives.
        }
        self.next_response()
    }

    /// Reads and applies the next response from the transport.
    pub fn next_response(&mut self) -> Result<(), String> {
        let response = match self.transport.read_response() {
            Ok(response) => response,
            Err(err) => {
                self.set_state(GreetdState::Inactive);
                return self.fail(err);
            }
        };
        match response {
            GreetdResponse::AuthMessage {
                auth_message_type,
                auth_message,
            } => {
                let (error, response_required, echo_response) = match auth_message_type.as_str() {
                    "error" => (true, false, false),
                    "info" => (false, false, false),
                    "visible" => (false, true, true),
                    "secret" => (false, true, false),
                    _ => (false, true, false),
                };
                if error {
                    self.pending_events.push_back(GreetdEvent::AuthFailure {
                        message: auth_message.clone(),
                    });
                }
                self.pending_events.push_back(GreetdEvent::AuthMessage {
                    message: auth_message,
                    error,
                    response_required,
                    echo_response,
                });
                Ok(())
            }
            GreetdResponse::Success => {
                match self.state {
                    GreetdState::Authenticating => {
                        self.set_state(GreetdState::ReadyToLaunch);
                        self.pending_events.push_back(GreetdEvent::ReadyToLaunch);
                    }
                    GreetdState::Launching => {
                        self.set_state(GreetdState::Launched);
                        self.pending_events.push_back(GreetdEvent::Launched);
                    }
                    _ => {}
                }
                Ok(())
            }
            GreetdResponse::Error {
                error_type,
                description,
            } => {
                let message = if description.is_empty() {
                    error_type
                } else {
                    format!("{error_type}: {description}")
                };
                self.set_state(GreetdState::Inactive);
                self.pending_events
                    .push_back(GreetdEvent::AuthFailure { message: message.clone() });
                self.fail(message)
            }
        }
    }
}

impl GreetdSession<UnixGreetdClient> {
    pub fn connect(path: impl AsRef<Path>) -> Result<Self, String> {
        Ok(Self::new(UnixGreetdClient::connect(path)?))
    }

    pub fn connect_env() -> Result<Self, String> {
        Ok(Self::new(UnixGreetdClient::from_env()?))
    }
}

/// Convenience alias used by adapters/tests.
pub type GreetdClient<T = UnixGreetdClient> = GreetdSession<T>;

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(kind: &str, text: &str) -> GreetdResponse {
        GreetdResponse::AuthMessage {
            auth_message_type: kind.into(),
            auth_message: text.into(),
        }
    }

    #[test]
    fn request_response_roundtrip() {
        let requests = [
            GreetdRequest::CreateSession {
                username: "alice".into(),
            },
            GreetdRequest::PostAuthMessageResponse {
                response: Some("secret".into()),
            },
            GreetdRequest::PostAuthMessageResponse { response: None },
            GreetdRequest::CancelSession,
            GreetdRequest::StartSession {
                cmd: vec!["sway".into()],
                env: vec!["HOME=/home/alice".into()],
            },
        ];
        for request in requests {
            assert_eq!(GreetdRequest::parse(&request.to_json()).unwrap(), request);
        }
        for response in [
            msg("secret", "Password:"),
            GreetdResponse::Success,
            GreetdResponse::Error {
                error_type: "auth_error".into(),
                description: "denied".into(),
            },
        ] {
            assert_eq!(
                GreetdResponse::parse(&response.to_json()).unwrap(),
                response
            );
        }
    }

    #[test]
    fn session_authenticates_prompt_error_retry_and_launches() {
        let transport = MemoryGreetdTransport::new([
            msg("info", "Welcome"),
            msg("secret", "Password:"),
            msg("error", "Wrong password"),
            msg("secret", "Password:"),
            GreetdResponse::Success,
            GreetdResponse::Success,
        ]);
        let mut session = GreetdSession::new(transport);
        assert_eq!(session.state(), GreetdState::Inactive);
        session.create_session("alice").unwrap();
        assert_eq!(session.state(), GreetdState::Authenticating);
        let events = session.drain_events();
        assert!(events.contains(&GreetdEvent::UserChanged("alice".into())));
        assert!(events.iter().any(|e| matches!(
            e,
            GreetdEvent::AuthMessage {
                response_required: false,
                ..
            }
        )));
        // move to next prompt
        session.next_response().unwrap();
        let events = session.drain_events();
        assert!(events.iter().any(|e| matches!(
            e,
            GreetdEvent::AuthMessage {
                response_required: true,
                echo_response: false,
                ..
            }
        )));
        session.respond("bad").unwrap();
        let events = session.drain_events();
        assert!(events.contains(&GreetdEvent::AuthFailure {
            message: "Wrong password".into()
        }));
        session.next_response().unwrap();
        session.drain_events();
        session.respond("good").unwrap();
        assert_eq!(session.state(), GreetdState::ReadyToLaunch);
        assert!(session.drain_events().contains(&GreetdEvent::ReadyToLaunch));
        session
            .launch(vec!["sway".into()], vec!["HOME=/home/alice".into()], false)
            .unwrap();
        assert_eq!(session.state(), GreetdState::Launched);
        assert!(session.drain_events().contains(&GreetdEvent::Launched));

        let sent: Vec<GreetdRequest> = session.transport().requests.clone();
        assert_eq!(
            sent[0],
            GreetdRequest::CreateSession {
                username: "alice".into()
            }
        );
        assert_eq!(
            sent.last().unwrap(),
            &GreetdRequest::StartSession {
                cmd: vec!["sway".into()],
                env: vec!["HOME=/home/alice".into()]
            }
        );
    }

    #[test]
    fn cancel_and_error_paths() {
        let mut transport = MemoryGreetdTransport::new([msg("secret", "Password:")]);
        let mut session = GreetdSession::new(transport);
        session.create_session("bob").unwrap();
        session.cancel_session().unwrap();
        assert_eq!(session.state(), GreetdState::Inactive);
        assert!(session.transport().requests.contains(&GreetdRequest::CancelSession));
        // launch before ready is rejected
        assert!(session.launch(vec!["x".into()], vec![], false).is_err());
        assert!(session.last_error().is_some());

        transport = MemoryGreetdTransport::new([GreetdResponse::Error {
            error_type: "auth_error".into(),
            description: "bad".into(),
        }]);
        let mut session = GreetdSession::new(transport);
        assert!(session.create_session("bob").is_err());
        assert_eq!(session.state(), GreetdState::Inactive);
        assert!(session
            .drain_events()
            .iter()
            .any(|e| matches!(e, GreetdEvent::AuthFailure { .. })));
        assert_eq!(GreetdState::Authenticating.as_u8(), 1);
        assert_eq!(GreetdState::Launched.as_str(), "Launched");
    }
}
