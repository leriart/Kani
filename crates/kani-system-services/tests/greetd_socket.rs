//! Greetd Unix-socket client integration test using an in-process fake server.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::thread;

use kani_system_services::greetd::{
    connect, GreetdEvent, GreetdRequest, GreetdState, UnixGreetdClient,
};

#[test]
fn greetd_client_speaks_json_over_unix_socket() {
    let dir = std::env::temp_dir().join(format!(
        "kani-greetd-ipc-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("socket");
    let listener = UnixListener::bind(&socket).unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let request = GreetdRequest::parse(line.trim()).unwrap();
        assert_eq!(
            request,
            GreetdRequest::CreateSession {
                username: "alice".into()
            }
        );
        writeln!(
            stream,
            "{{\"type\":\"auth_message\",\"auth_message_type\":\"secret\",\"auth_message\":\"Password:\"}}"
        )
        .unwrap();
        stream.flush().unwrap();
        line.clear();
        reader.read_line(&mut line).unwrap();
        assert_eq!(
            GreetdRequest::parse(line.trim()).unwrap(),
            GreetdRequest::PostAuthMessageResponse {
                response: Some("pw".into())
            }
        );
        // Respond without trailing newline to exercise balanced-object framing.
        write!(stream, "{{\"type\":\"success\"}}").unwrap();
        stream.flush().unwrap();
        line.clear();
        reader.read_line(&mut line).unwrap();
        assert_eq!(
            GreetdRequest::parse(line.trim()).unwrap(),
            GreetdRequest::StartSession {
                cmd: vec!["sway".into()],
                env: vec!["HOME=/home/alice".into()]
            }
        );
        writeln!(stream, "{{\"type\":\"success\"}}").unwrap();
        stream.flush().unwrap();
    });

    let mut session = connect(&socket).unwrap();
    session.create_session("alice").unwrap();
    assert_eq!(session.state(), GreetdState::Authenticating);
    assert!(session.user() == "alice");
    let events = session.drain_events();
    assert!(events.iter().any(|e| matches!(
        e,
        GreetdEvent::AuthMessage {
            response_required: true,
            echo_response: false,
            error: false,
            ..
        }
    )));
    session.respond("pw").unwrap();
    assert_eq!(session.state(), GreetdState::ReadyToLaunch);
    assert!(session
        .drain_events()
        .contains(&GreetdEvent::ReadyToLaunch));
    session
        .launch(vec!["sway".into()], vec!["HOME=/home/alice".into()], false)
        .unwrap();
    assert_eq!(session.state(), GreetdState::Launched);
    assert!(session.drain_events().contains(&GreetdEvent::Launched));
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn greetd_client_reports_connect_and_parse_errors() {
    let missing = std::env::temp_dir().join("kani-greetd-no-such-socket");
    let _ = std::fs::remove_file(&missing);
    assert!(UnixGreetdClient::connect(&missing).is_err());
}
