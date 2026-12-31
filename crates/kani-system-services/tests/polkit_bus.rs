// SPDX-License-Identifier: AGPL-3.0-only
//! Optional isolated-bus tests for the polkit agent protocol.
//!
//! A private `dbus-daemon --session` is spawned with `DBUS_SESSION_BUS_ADDRESS`
//! removed and a socket under the OS temporary directory. Tests skip cleanly when
//! `dbus-daemon` is not installed and never touch the live user/system bus.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use kani_system_services::polkit::{
    AuthBackendEvent, PolkitAgent, PolkitAgentConfig, PolkitEvent, ScriptedPolkitBackend,
    ScriptedSessionScript, POLKIT_AGENT_INTERFACE, POLKIT_AUTHORITY_PATH, POLKIT_SERVICE,
};
use zbus::zvariant::{DynamicTuple, OwnedValue};

static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

struct IsolatedBus {
    child: Child,
    address: String,
    socket: PathBuf,
    _stdout: BufReader<ChildStdout>,
}

impl IsolatedBus {
    fn spawn() -> Option<Self> {
        let daemon = find_dbus_daemon()?;
        let base = std::env::temp_dir();
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let socket = base.join(format!("kani-s17-polkit-{}-{id}.sock", std::process::id()));
        let _ = fs::remove_file(&socket);
        let address_arg = format!("unix:path={}", socket.display());
        let mut child = Command::new(&daemon)
            .arg("--session")
            .arg("--nofork")
            .arg("--nopidfile")
            .arg(format!("--address={address_arg}"))
            .arg("--print-address=1")
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdout = child.stdout.take()?;
        let mut stdout = BufReader::new(stdout);
        let mut line = String::new();
        let read = stdout.read_line(&mut line).unwrap_or(0);
        if read == 0 {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_file(&socket);
            return None;
        }
        let address = line.trim().to_string();
        if address.is_empty() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_file(&socket);
            return None;
        }
        Some(Self {
            child,
            address,
            socket,
            _stdout: stdout,
        })
    }

    fn connect(&self) -> zbus::Connection {
        zbus::block_on(connect_address(&self.address)).expect("connect isolated bus")
    }
}

impl Drop for IsolatedBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.socket);
    }
}

fn find_dbus_daemon() -> Option<PathBuf> {
    if let Some(candidate) = std::env::var_os("KANI_TEST_DBUS_DAEMON") {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return Some(path);
        }
    }
    let candidates = [
        PathBuf::from("dbus-daemon"),
        PathBuf::from("/usr/bin/dbus-daemon"),
        PathBuf::from("/bin/dbus-daemon"),
        PathBuf::from("/run/current-system/sw/bin/dbus-daemon"),
    ];
    for candidate in candidates {
        let ok = Command::new(&candidate)
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
        if ok {
            return Some(candidate);
        }
    }
    None
}

async fn connect_address(address: &str) -> kani_system_services::polkit::PolkitResult<zbus::Connection> {
    let builder = zbus::connection::Builder::address(address)
        .map_err(kani_system_services::polkit::PolkitError::Dbus)?;
    builder.build().await.map_err(kani_system_services::polkit::PolkitError::from)
}

#[derive(Debug, Default)]
struct AuthorityState {
    registered: bool,
    registered_with_options: bool,
    subject_kind: Option<String>,
    session_id: Option<String>,
    locale: Option<String>,
    object_path: Option<String>,
    fallback_option: Option<bool>,
    responses: Vec<(u32, String, String, u32)>,
    unregistered: bool,
}

struct MockAuthority {
    state: Arc<Mutex<AuthorityState>>,
}

impl MockAuthority {
    fn lock(&self) -> std::sync::MutexGuard<'_, AuthorityState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
impl MockAuthority {
    async fn register_authentication_agent_with_options(
        &self,
        subject: (String, HashMap<String, OwnedValue>),
        locale: String,
        object_path: String,
        options: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<()> {
        let mut state = self.lock();
        state.registered = true;
        state.registered_with_options = true;
        state.subject_kind = Some(subject.0.clone());
        state.session_id = subject
            .1
            .get("session-id")
            .and_then(|value| <&str>::try_from(value).ok())
            .map(str::to_string);
        state.locale = Some(locale);
        state.object_path = Some(object_path);
        state.fallback_option = options
            .get("fallback")
            .and_then(|value| bool::try_from(value).ok());
        Ok(())
    }

    async fn register_authentication_agent(
        &self,
        subject: (String, HashMap<String, OwnedValue>),
        locale: String,
        object_path: String,
    ) -> zbus::fdo::Result<()> {
        let mut state = self.lock();
        state.registered = true;
        state.subject_kind = Some(subject.0);
        state.locale = Some(locale);
        state.object_path = Some(object_path);
        Ok(())
    }

    async fn unregister_authentication_agent(
        &self,
        _subject: (String, HashMap<String, OwnedValue>),
        _object_path: String,
    ) -> zbus::fdo::Result<()> {
        let mut state = self.lock();
        state.unregistered = true;
        state.registered = false;
        Ok(())
    }

    async fn authentication_agent_response2(
        &self,
        uid: u32,
        cookie: String,
        identity: (String, HashMap<String, OwnedValue>),
    ) -> zbus::fdo::Result<()> {
        let id = identity
            .1
            .get("uid")
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(u32::MAX);
        self.lock().responses.push((uid, cookie, identity.0, id));
        Ok(())
    }
}

fn ident(uid: u32) -> (String, HashMap<String, OwnedValue>) {
    let mut details = HashMap::new();
    details.insert("uid".to_string(), OwnedValue::from(uid));
    ("unix-user".to_string(), details)
}

fn spawn_begin_call(
    connection: zbus::Connection,
    agent_name: String,
    agent_path: String,
    cookie: &str,
    action_id: &str,
) -> thread::JoinHandle<Result<(), String>> {
    let cookie = cookie.to_string();
    let action_id = action_id.to_string();
    thread::spawn(move || {
        zbus::block_on(async move {
            let identities = vec![ident(1000)];
            let details: HashMap<String, String> = HashMap::new();
            connection
                .call_method(
                    Some(agent_name.as_str()),
                    agent_path.as_str(),
                    Some(POLKIT_AGENT_INTERFACE),
                    "BeginAuthentication",
                    &DynamicTuple((
                        action_id,
                        "Authentication is required".to_string(),
                        "dialog-password".to_string(),
                        details,
                        cookie,
                        identities,
                    )),
                )
                .await
                .map(|_| ())
                .map_err(|err| err.to_string())
        })
    })
}

fn wait_for_event<F>(
    agent: &PolkitAgent,
    mut predicate: F,
    timeout: Duration,
    seen: &mut Vec<PolkitEvent>,
) -> PolkitEvent
where
    F: FnMut(&PolkitEvent) -> bool,
{
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            panic!("timed out waiting for polkit event; seen: {seen:#?}");
        }
        match agent.next_event(remaining) {
            Some(event) => {
                seen.push(event.clone());
                if predicate(&event) {
                    return event;
                }
            }
            None => panic!("timed out waiting for polkit event; seen: {seen:#?}"),
        }
    }
}

#[test]
fn polkit_agent_registers_and_runs_retry_cancel_and_queue_flows_on_isolated_bus() {
    let Some(bus) = IsolatedBus::spawn() else {
        eprintln!("skipping polkit isolated-bus test: dbus-daemon is not available");
        return;
    };

    // Mock authority plays org.freedesktop.PolicyKit1.
    let authority_conn = bus.connect();
    let state = Arc::new(Mutex::new(AuthorityState::default()));
    let authority = MockAuthority {
        state: state.clone(),
    };
    zbus::block_on(async {
        authority_conn
            .object_server()
            .at(POLKIT_AUTHORITY_PATH, authority)
            .await
            .expect("serve mock authority");
        authority_conn
            .request_name_with_flags(
                POLKIT_SERVICE,
                zbus::fdo::RequestNameFlags::DoNotQueue.into(),
            )
            .await
            .expect("own mock authority name");
    });

    // Agent connection + scripted backend:
    // 1st session: prompt -> wrong password -> Completed(false) -> automatic retry
    // 2nd session: prompt -> correct -> Completed(true)
    let scripted = ScriptedPolkitBackend::new([
        ScriptedSessionScript::new([AuthBackendEvent::Request {
            message: "Password: ".into(),
            echo: false,
        }])
        .on_response([AuthBackendEvent::Completed(false)]),
        ScriptedSessionScript::new([AuthBackendEvent::Request {
            message: "Password: ".into(),
            echo: false,
        }])
        .on_response([AuthBackendEvent::Completed(true)]),
        // Third request (cookie-2) gets cancelled by the user.
        ScriptedSessionScript::new([AuthBackendEvent::Request {
            message: "Password: ".into(),
            echo: false,
        }])
        .on_response([AuthBackendEvent::Completed(true)]),
        // Fourth request (cookie-3) queued behind cookie-2 succeeds.
        ScriptedSessionScript::new([AuthBackendEvent::Request {
            message: "Password: ".into(),
            echo: false,
        }])
        .on_response([AuthBackendEvent::Completed(true)]),
        // Fifth request (cookie-4) cancelled by the daemon.
        ScriptedSessionScript::new([AuthBackendEvent::Request {
            message: "Password: ".into(),
            echo: false,
        }]),
    ]);
    let scripted_state = scripted.state();

    let agent_conn = bus.connect();
    let agent_name = agent_conn
        .unique_name()
        .map(|name| name.to_string())
        .expect("agent connection has unique name");
    let config = PolkitAgentConfig::session("test-session")
        .with_path("/org/kani/test/Agent")
        .with_locale("C")
        .with_uid(1000)
        .with_fallback(false);
    let agent_path = config.object_path.clone();
    let agent = zbus::block_on(PolkitAgent::connect_with(
        agent_conn.clone(),
        config,
        scripted,
    ))
    .expect("connect polkit agent");

    {
        let state = state.lock().unwrap();
        assert!(state.registered);
        assert!(state.registered_with_options);
        assert_eq!(state.subject_kind.as_deref(), Some("unix-session"));
        assert_eq!(state.session_id.as_deref(), Some("test-session"));
        assert_eq!(state.locale.as_deref(), Some("C"));
        assert_eq!(state.object_path.as_deref(), Some(agent_path.as_str()));
        assert_eq!(state.fallback_option, Some(false));
    }
    assert!(agent.is_registered());
    assert_eq!(agent.path(), "/org/kani/test/Agent");

    // --- Request 1: retry then success ---
    let caller_conn = bus.connect();
    let begin_one = spawn_begin_call(
        caller_conn.clone(),
        agent_name.clone(),
        agent_path.clone(),
        "cookie-1",
        "org.example.one",
    );
    let mut seen = Vec::new();
    let event = wait_for_event(
        &agent,
        |event| matches!(event, PolkitEvent::Prompt { message, echo, .. } if message == "Password: " && !echo),
        Duration::from_secs(3),
        &mut seen,
    );
    match event {
        PolkitEvent::Prompt { cookie, .. } => assert_eq!(cookie, "cookie-1"),
        _ => unreachable!(),
    }
    let flow = agent.flow().expect("active flow");
    assert_eq!(flow.action_id, "org.example.one");
    assert_eq!(flow.cookie, "cookie-1");
    assert_eq!(flow.selected_identity.as_ref().unwrap().name, "1000");
    assert!(flow.is_response_required);
    assert_eq!(flow.input_prompt, "Password: ");
    assert!(!flow.response_visible);
    assert!(agent.is_active());

    // Wrong password -> failed flow stays active and automatically retries.
    agent.submit("wrong").unwrap();
    wait_for_event(
        &agent,
        |event| matches!(event, PolkitEvent::AuthenticationFailed { flow } if flow.failed && !flow.is_completed),
        Duration::from_secs(3),
        &mut seen,
    );
    wait_for_event(
        &agent,
        |event| matches!(event, PolkitEvent::Prompt { .. }),
        Duration::from_secs(3),
        &mut seen,
    );
    let flow = agent.flow().expect("active flow after retry");
    assert!(flow.failed);
    assert!(flow.is_response_required);
    assert_eq!(flow.cookie, "cookie-1");

    agent.submit("secret").unwrap();
    wait_for_event(
        &agent,
        |event| matches!(event, PolkitEvent::AuthenticationSucceeded { flow } if flow.is_successful && flow.is_completed),
        Duration::from_secs(3),
        &mut seen,
    );
    let result = begin_one.join().expect("begin thread");
    assert!(result.is_ok(), "BeginAuthentication should succeed: {result:?}");
    {
        let state = state.lock().unwrap();
        assert_eq!(state.responses.len(), 1);
        assert_eq!(state.responses[0].0, 1000);
        assert_eq!(state.responses[0].1, "cookie-1");
        assert_eq!(state.responses[0].2, "unix-user");
        assert_eq!(state.responses[0].3, 1000);
    }
    {
        let state = scripted_state.lock().unwrap();
        assert_eq!(state.created.len(), 2);
        assert_eq!(state.created[0], ("1000".to_string(), "cookie-1".to_string()));
        assert_eq!(state.responses, vec!["wrong".to_string(), "secret".to_string()]);
    }

    // --- Request 2 (user cancel) and queued request 3 ---
    let caller_conn2 = bus.connect();
    let begin_two = spawn_begin_call(
        caller_conn2.clone(),
        agent_name.clone(),
        agent_path.clone(),
        "cookie-2",
        "org.example.two",
    );
    seen.clear();
    wait_for_event(
        &agent,
        |event| matches!(event, PolkitEvent::Prompt { cookie, .. } if cookie == "cookie-2"),
        Duration::from_secs(3),
        &mut seen,
    );

    // Queue request 3 while request 2 is active.
    let caller_conn3 = bus.connect();
    let begin_three = spawn_begin_call(
        caller_conn3.clone(),
        agent_name.clone(),
        agent_path.clone(),
        "cookie-3",
        "org.example.three",
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    while agent.pending_count() == 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(agent.pending_count(), 1);
    assert_eq!(agent.flow().unwrap().cookie, "cookie-2");

    agent.cancel().unwrap();
    seen.clear();
    wait_for_event(
        &agent,
        |event| matches!(event, PolkitEvent::AuthenticationCancelled { by_daemon: false, .. }),
        Duration::from_secs(3),
        &mut seen,
    );
    let cancelled = begin_two.join().expect("cancel thread");
    assert!(
        cancelled
            .as_ref()
            .is_err_and(|err| err.contains("Cancelled") || err.contains("cancelled")),
        "unexpected cancel result: {cancelled:?}"
    );
    wait_for_event(
        &agent,
        |event| matches!(event, PolkitEvent::Prompt { cookie, .. } if cookie == "cookie-3"),
        Duration::from_secs(3),
        &mut seen,
    );
    agent.submit("secret").unwrap();
    wait_for_event(
        &agent,
        |event| matches!(event, PolkitEvent::AuthenticationSucceeded { flow } if flow.cookie == "cookie-3"),
        Duration::from_secs(3),
        &mut seen,
    );
    let third = begin_three.join().expect("third thread");
    assert!(third.is_ok(), "queued request should succeed: {third:?}");

    // --- Request 4: cancelled by the daemon ---
    let caller_conn4 = bus.connect();
    let begin_four = spawn_begin_call(
        caller_conn4.clone(),
        agent_name.clone(),
        agent_path.clone(),
        "cookie-4",
        "org.example.four",
    );
    seen.clear();
    wait_for_event(
        &agent,
        |event| matches!(event, PolkitEvent::Prompt { cookie, .. } if cookie == "cookie-4"),
        Duration::from_secs(3),
        &mut seen,
    );
    zbus::block_on(async {
        caller_conn4
            .call_method(
                Some(agent_name.as_str()),
                agent_path.as_str(),
                Some(POLKIT_AGENT_INTERFACE),
                "CancelAuthentication",
                &DynamicTuple(("cookie-4".to_string(),)),
            )
            .await
            .expect("CancelAuthentication");
    });
    wait_for_event(
        &agent,
        |event| matches!(event, PolkitEvent::AuthenticationCancelled { by_daemon: true, flow } if flow.cookie == "cookie-4"),
        Duration::from_secs(3),
        &mut seen,
    );
    let fourth = begin_four.join().expect("fourth thread");
    assert!(fourth.is_err(), "daemon-cancelled request must fail: {fourth:?}");

    // Unknown cookie cancels fail at the interface.
    let cancel_unknown = zbus::block_on(async {
        caller_conn4
            .call_method(
                Some(agent_name.as_str()),
                agent_path.as_str(),
                Some(POLKIT_AGENT_INTERFACE),
                "CancelAuthentication",
                &DynamicTuple(("no-such-cookie".to_string(),)),
            )
            .await
    });
    assert!(cancel_unknown.is_err());

    // Unregister removes the agent from the authority.
    zbus::block_on(agent.unregister()).expect("unregister");
    assert!(!agent.is_registered());
    assert!(state.lock().unwrap().unregistered);
}
