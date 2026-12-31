// SPDX-License-Identifier: AGPL-3.0-only
//! Subprocess integration tests for the PAM helper protocol.
//!
//! Every test spawns the in-crate `kani-pam-helper` reference binary with a
//! scripted mode; no real PAM service or system configuration is touched.

use std::process::Command;
use std::time::{Duration, Instant};

use kani_system_services::pam::{
    PamConversation, PamError, PamEvent, PamResult, ProcessPamTransport, PromptKind,
};

fn helper_bin() -> &'static str {
    env!("CARGO_BIN_EXE_kani-pam-helper")
}

fn spawn_helper(mode: &str, extra_args: &[&str]) -> ProcessPamTransport {
    let mut command = Command::new(helper_bin());
    command.arg("--mode").arg(mode);
    command.args(extra_args);
    ProcessPamTransport::spawn_command(command).expect("spawn reference PAM helper")
}

fn drive_to_completion(
    conversation: &mut PamConversation<ProcessPamTransport>,
    answers: &[&str],
) -> Vec<PamEvent> {
    let mut answers = answers.iter();
    let mut events = Vec::new();
    for _ in 0..64 {
        let event = conversation
            .next_event()
            .expect("transport error")
            .expect("conversation ended unexpectedly");
        let needs_response = matches!(
            event,
            PamEvent::Message {
                response_required: true,
                ..
            }
        );
        let terminal = matches!(event, PamEvent::Completed(_));
        events.push(event);
        if needs_response {
            let answer = answers.next().expect("script ran out of answers");
            conversation.respond(*answer).expect("send response");
        }
        if terminal {
            return events;
        }
    }
    panic!("conversation did not terminate");
}

#[test]
fn helper_success_and_wrong_password_failure() {
    let transport = spawn_helper("success", &["--password", "secret"]);
    let mut conversation = PamConversation::with_timeout(transport, Duration::from_secs(2));
    conversation.start("alice", "login", None).unwrap();

    let first = conversation.next_event().unwrap().unwrap();
    match &first {
        PamEvent::Message {
            text,
            kind,
            is_error,
            response_required,
            response_visible,
        } => {
            assert_eq!(text, "Password for alice: ");
            assert_eq!(*kind, PromptKind::Secret);
            assert!(!is_error);
            assert!(*response_required);
            assert!(!response_visible);
        }
        other => panic!("unexpected event: {other:?}"),
    }
    conversation.respond("secret").unwrap();
    assert_eq!(
        conversation.next_event().unwrap().unwrap(),
        PamEvent::Completed(PamResult::Success)
    );
    assert!(conversation.next_event().unwrap().is_none());
    assert!(conversation.transport().is_aborted() || !conversation.state().is_active());

    let transport = spawn_helper("success", &["--password", "secret"]);
    let mut conversation = PamConversation::with_timeout(transport, Duration::from_secs(2));
    conversation.start("bob", "kani", Some("/tmp/pam.d".into())).unwrap();
    let events = drive_to_completion(&mut conversation, &["wrong"]);
    assert!(events.iter().any(|event| matches!(
        event,
        PamEvent::Message { text, .. } if text == "Password for bob: "
    )));
    assert_eq!(events.last(), Some(&PamEvent::Completed(PamResult::Failed)));
}

#[test]
fn helper_max_tries_echo_and_info_modes() {
    let transport = spawn_helper("max_tries", &[]);
    let mut conversation = PamConversation::with_timeout(transport, Duration::from_secs(2));
    conversation.start("alice", "login", None).unwrap();
    let events = drive_to_completion(&mut conversation, &["x"]);
    assert_eq!(events.last(), Some(&PamEvent::Completed(PamResult::MaxTries)));

    // Echo prompt advertises a visible response.
    let transport = spawn_helper("echo", &[]);
    let mut conversation = PamConversation::with_timeout(transport, Duration::from_secs(2));
    conversation.start("alice", "login", None).unwrap();
    match conversation.next_event().unwrap().unwrap() {
        PamEvent::Message {
            kind,
            response_required,
            response_visible,
            ..
        } => {
            assert_eq!(kind, PromptKind::Echo);
            assert!(response_required);
            assert!(response_visible);
        }
        other => panic!("unexpected event: {other:?}"),
    }
    conversation.respond("alice").unwrap();
    assert_eq!(
        conversation.next_event().unwrap().unwrap(),
        PamEvent::Completed(PamResult::Success)
    );

    // Informational message followed by a secret prompt.
    let transport = spawn_helper("info_then_success", &["--password", "pw"]);
    let mut conversation = PamConversation::with_timeout(transport, Duration::from_secs(2));
    conversation.start("alice", "login", None).unwrap();
    match conversation.next_event().unwrap().unwrap() {
        PamEvent::Message {
            text,
            response_required,
            is_error,
            ..
        } => {
            assert_eq!(text, "Authenticating");
            assert!(!response_required);
            assert!(!is_error);
        }
        other => panic!("unexpected event: {other:?}"),
    }
    match conversation.next_event().unwrap().unwrap() {
        PamEvent::Message {
            text,
            response_required,
            ..
        } => {
            assert_eq!(text, "Password for alice: ");
            assert!(response_required);
        }
        other => panic!("unexpected event: {other:?}"),
    }
    conversation.respond("pw").unwrap();
    assert_eq!(
        conversation.next_event().unwrap().unwrap(),
        PamEvent::Completed(PamResult::Success)
    );
}

#[test]
fn helper_errors_map_to_pam_error_events() {
    for (mode, expected_fragment) in [
        ("start_failed", "PAM start failed"),
        ("service_error", "PAM service error"),
    ] {
        let transport = spawn_helper(mode, &[]);
        let mut conversation = PamConversation::with_timeout(transport, Duration::from_secs(2));
        conversation.start("alice", "login", None).unwrap();
        let first = conversation.next_event().unwrap().unwrap();
        match first {
            PamEvent::Error(error) => {
                assert!(
                    matches!(error, PamError::ServiceError(_)),
                    "unexpected PamError: {error:?}"
                );
                assert!(error.to_string().contains(expected_fragment));
            }
            other => panic!("unexpected event: {other:?}"),
        }
        assert_eq!(
            conversation.next_event().unwrap().unwrap(),
            PamEvent::Completed(PamResult::Error)
        );
        assert_eq!(conversation.state().result(), Some(PamResult::Error));
    }
}

#[test]
fn malformed_oversized_and_closed_helpers_emit_error_then_completed() {
    for mode in ["malformed", "oversized", "close"] {
        let transport = spawn_helper(mode, &[]);
        let mut conversation =
            PamConversation::with_timeout(transport, Duration::from_millis(500));
        conversation.start("alice", "login", None).unwrap();
        let first = conversation.next_event().unwrap().unwrap();
        assert!(
            matches!(first, PamEvent::Error(PamError::ConversationFailed(_))),
            "mode {mode} produced {first:?}"
        );
        assert_eq!(
            conversation.next_event().unwrap().unwrap(),
            PamEvent::Completed(PamResult::Error),
            "mode {mode}"
        );
    }
}

#[test]
fn partial_frames_are_reassembled_across_reads() {
    let transport = spawn_helper("partial", &["--password", "secret"]);
    let mut conversation = PamConversation::with_timeout(transport, Duration::from_secs(3));
    conversation.start("alice", "login", None).unwrap();
    let events = drive_to_completion(&mut conversation, &["secret"]);
    assert!(events.iter().any(|event| matches!(
        event,
        PamEvent::Message { kind: PromptKind::Secret, .. }
    )));
    assert_eq!(events.last(), Some(&PamEvent::Completed(PamResult::Success)));
}

#[test]
fn timeout_and_abort_terminate_the_helper_process() {
    // Timeout: helper hangs after Start.
    let transport = spawn_helper("hang", &[]);
    let mut conversation = PamConversation::with_timeout(transport, Duration::from_millis(150));
    conversation.start("alice", "login", None).unwrap();
    let started = Instant::now();
    let first = conversation.next_event().unwrap().unwrap();
    assert!(
        matches!(first, PamEvent::Error(PamError::ConversationFailed(_))),
        "unexpected event: {first:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(
        conversation.next_event().unwrap().unwrap(),
        PamEvent::Completed(PamResult::Error)
    );
    assert!(conversation.transport().is_aborted());

    // Explicit abort: helper killed and conversation goes quiet.
    let transport = spawn_helper("hang", &[]);
    let mut conversation = PamConversation::with_timeout(transport, Duration::from_secs(5));
    conversation.start("alice", "login", None).unwrap();
    // Give the helper a moment to enter its wait loop, then abort.
    std::thread::sleep(Duration::from_millis(30));
    conversation.abort();
    assert!(conversation.transport().is_aborted());
    assert!(conversation.next_event().unwrap().is_none());

    // Abort during a started "success" helper also releases the child.
    let transport = spawn_helper("success", &[]);
    let mut conversation = PamConversation::with_timeout(transport, Duration::from_secs(2));
    conversation.start("alice", "login", None).unwrap();
    let _ = conversation.next_event().unwrap();
    conversation.abort();
    assert!(conversation.transport().is_aborted());
    assert!(conversation.next_event().unwrap().is_none());
}

#[test]
fn missing_helper_binary_is_a_service_error() {
    let err = ProcessPamTransport::spawn("/nonexistent/kani-pam-helper-does-not-exist")
        .err()
        .expect("spawn must fail");
    assert!(
        matches!(err, PamError::ServiceError(_)),
        "unexpected error: {err:?}"
    );
}
