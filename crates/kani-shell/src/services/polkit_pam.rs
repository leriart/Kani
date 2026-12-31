//! Injectable polkit agent and PAM authentication contracts.
//!
//! Both subsystems are behind traits with in-memory test implementations so
//! the shell logic can be tested without a session bus or PAM service. Real
//! adapters (zbus polkit agent, libpam or `pamtester` via `Process`) implement
//! these traits in the future platform task.

use std::collections::{BTreeMap, VecDeque};

/// Polkit authorization request delivered to the agent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PolkitRequest {
    pub action_id: String,
    pub message: String,
    pub details: BTreeMap<String, String>,
    pub cookie: String,
    pub user: Option<String>,
    pub process_id: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolkitResponse {
    Authorized,
    NotAuthorized,
    Dismissed,
}

/// Agent boundary implemented by a future zbus polkit agent.
pub trait PolkitAgent {
    fn authorize(&mut self, request: &PolkitRequest) -> PolkitResponse;
}

/// Deterministic mock agent recording every request.
#[derive(Debug, Default)]
pub struct MockPolkitAgent {
    pub response: Option<PolkitResponse>,
    pub requests: Vec<PolkitRequest>,
}

impl MockPolkitAgent {
    pub fn allowing() -> Self {
        Self { response: Some(PolkitResponse::Authorized), requests: Vec::new() }
    }

    pub fn denying() -> Self {
        Self { response: Some(PolkitResponse::NotAuthorized), requests: Vec::new() }
    }
}

impl PolkitAgent for MockPolkitAgent {
    fn authorize(&mut self, request: &PolkitRequest) -> PolkitResponse {
        self.requests.push(request.clone());
        self.response.unwrap_or(PolkitResponse::Dismissed)
    }
}

/// Session-side polkit request queue; serializes requests like the upstream
/// agent (one dialog at a time).
#[derive(Debug, Default)]
pub struct PolkitSession<A: PolkitAgent> {
    agent: A,
    pending: VecDeque<PolkitRequest>,
    history: Vec<(PolkitRequest, PolkitResponse)>,
}

impl<A: PolkitAgent> PolkitSession<A> {
    pub fn new(agent: A) -> Self {
        Self { agent, pending: VecDeque::new(), history: Vec::new() }
    }

    pub fn submit(&mut self, request: PolkitRequest) {
        self.pending.push_back(request);
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Processes the oldest pending request synchronously if called.
    pub fn process_next(&mut self) -> Option<PolkitResponse> {
        let request = self.pending.pop_front()?;
        let response = self.agent.authorize(&request);
        self.history.push((request, response));
        Some(response)
    }

    pub fn drain_all(&mut self) -> Vec<PolkitResponse> {
        let mut responses = Vec::new();
        while let Some(response) = self.process_next() {
            responses.push(response);
        }
        responses
    }

    pub fn history(&self) -> &[(PolkitRequest, PolkitResponse)] {
        &self.history
    }

    pub fn agent(&self) -> &A {
        &self.agent
    }

    pub fn agent_mut(&mut self) -> &mut A {
        &mut self.agent
    }
}

/// PAM error codes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PamError {
    ConversationFailed(String),
    AuthError(String),
    ServiceError(String),
    Aborted,
}

impl std::fmt::Display for PamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PamError::ConversationFailed(m) => write!(f, "conversation failed: {m}"),
            PamError::AuthError(m) => write!(f, "authentication failed: {m}"),
            PamError::ServiceError(m) => write!(f, "service error: {m}"),
            PamError::Aborted => f.write_str("authentication aborted"),
        }
    }
}

impl std::error::Error for PamError {}

/// One PAM prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PamPrompt {
    pub text: String,
    pub echo: bool,
}

/// Injectable PAM conversation boundary.
pub trait PamConversation {
    fn prompt(&mut self, prompt: &PamPrompt) -> Result<String, PamError>;
}

/// Injectable PAM authenticator (libpam adapter or test mock).
pub trait PamAuthenticator {
    fn authenticate(
        &mut self,
        service: &str,
        user: &str,
        conversation: &mut dyn PamConversation,
    ) -> Result<(), PamError>;
}

/// Scripted conversation that records prompts and replies from a queue.
#[derive(Debug, Default)]
pub struct ScriptedConversation {
    answers: VecDeque<String>,
    pub prompts: Vec<PamPrompt>,
}

impl ScriptedConversation {
    pub fn new(answers: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self { answers: answers.into_iter().map(Into::into).collect(), prompts: Vec::new() }
    }
}

impl PamConversation for ScriptedConversation {
    fn prompt(&mut self, prompt: &PamPrompt) -> Result<String, PamError> {
        self.prompts.push(prompt.clone());
        self.answers.pop_front().ok_or(PamError::ConversationFailed("no scripted answer".into()))
    }
}

/// Test authenticator that asks for a password and compares it to a secret.
/// Stands in for a libpam adapter; touches no system PAM configuration.
#[derive(Debug)]
pub struct MockPamAuthenticator {
    expected_user: String,
    expected_password: String,
    pub attempts: usize,
}

impl MockPamAuthenticator {
    pub fn new(user: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            expected_user: user.into(),
            expected_password: password.into(),
            attempts: 0,
        }
    }
}

impl PamAuthenticator for MockPamAuthenticator {
    fn authenticate(
        &mut self,
        _service: &str,
        user: &str,
        conversation: &mut dyn PamConversation,
    ) -> Result<(), PamError> {
        self.attempts += 1;
        if user != self.expected_user {
            return Err(PamError::AuthError("unknown user".into()));
        }
        let answer = conversation.prompt(&PamPrompt {
            text: format!("Password for {user}: "),
            echo: false,
        })?;
        if answer == self.expected_password {
            Ok(())
        } else {
            Err(PamError::AuthError("wrong password".into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(action: &str) -> PolkitRequest {
        PolkitRequest {
            action_id: action.into(),
            message: "Authentication required".into(),
            cookie: "cookie-1".into(),
            user: Some("lerit".into()),
            ..PolkitRequest::default()
        }
    }

    #[test]
    fn polkit_session_serializes_and_records_requests() {
        let mut session = PolkitSession::new(MockPolkitAgent::allowing());
        session.submit(request("a"));
        session.submit(request("b"));
        assert_eq!(session.pending_count(), 2);
        assert_eq!(session.process_next(), Some(PolkitResponse::Authorized));
        assert_eq!(session.pending_count(), 1);
        assert_eq!(session.agent().requests.len(), 1);
        session.agent_mut().response = Some(PolkitResponse::Dismissed);
        assert_eq!(session.drain_all(), vec![PolkitResponse::Dismissed]);
        assert_eq!(session.history().len(), 2);
        assert_eq!(session.history()[0].0.action_id, "a");
        assert_eq!(session.process_next(), None);

        let mut deny = MockPolkitAgent::denying();
        assert_eq!(deny.authorize(&request("x")), PolkitResponse::NotAuthorized);
    }

    #[test]
    fn pam_mock_authenticates_through_conversation() {
        let mut auth = MockPamAuthenticator::new("lerit", "correct horse");
        let mut good = ScriptedConversation::new(["correct horse"]);
        assert_eq!(auth.authenticate("kani", "lerit", &mut good), Ok(()));
        assert_eq!(good.prompts.len(), 1);
        assert_eq!(good.prompts[0].text, "Password for lerit: ");
        assert!(!good.prompts[0].echo);

        let mut bad = ScriptedConversation::new(["wrong"]);
        assert!(matches!(
            auth.authenticate("kani", "lerit", &mut bad),
            Err(PamError::AuthError(_))
        ));
        let mut unknown = ScriptedConversation::new(["x"]);
        assert!(matches!(
            auth.authenticate("kani", "root", &mut unknown),
            Err(PamError::AuthError(_))
        ));
        let mut empty = ScriptedConversation::new(Vec::<String>::new());
        assert!(matches!(
            auth.authenticate("kani", "lerit", &mut empty),
            Err(PamError::ConversationFailed(_))
        ));
        assert_eq!(auth.attempts, 4);
        assert_eq!(PamError::Aborted.to_string(), "authentication aborted");
    }
}
