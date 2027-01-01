//! Live PAM helper protocol and polkit agent flow tests without real auth.
//! The scripted helper is a tiny temporary Python program speaking the
//! length-prefixed JSON protocol; the polkit test requires `dbus-daemon` and
//! skips cleanly when absent. No system PAM, polkit daemon or live bus is used.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kani_shell::services::{
    LivePamEvent, LivePamSession, LivePolkitAgent, LivePolkitConfig, LivePolkitEvent,
    POLKIT_AGENT_INTERFACE, POLKIT_AUTHORITY_PATH, POLKIT_SERVICE,
};
use zbus::zvariant::{DynamicTuple, OwnedValue};

static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

const HELPER_SCRIPT: &str = r#"
import sys, struct, json
def send(obj):
    data = json.dumps(obj).encode('utf-8')
    sys.stdout.buffer.write(struct.pack('>I', len(data)) + data)
    sys.stdout.buffer.flush()
def recv():
    hdr = sys.stdin.buffer.read(4)
    if len(hdr) < 4:
        return None
    n = struct.unpack('>I', hdr)[0]
    data = sys.stdin.buffer.read(n)
    return json.loads(data.decode('utf-8'))
while True:
    msg = recv()
    if msg is None:
        break
    kind = msg.get('type')
    if kind == 'start':
        send({'type':'prompt','text':'Password for ' + msg.get('user','') + ': ','kind':'secret','is_error':False,'response_required':True})
    elif kind == 'response':
        ok = msg.get('value') == 'secret'
        send({'type':'completed','result':'success' if ok else 'failed'})
        break
    elif kind == 'abort':
        send({'type':'error','error':{'kind':'aborted','message':'aborted'}})
        break
"#;

fn python_helper() -> Option<(PathBuf, Vec<String>)> {
    let ok = Command::new("python3")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if !ok {
        return None;
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let script = std::env::temp_dir().join(format!(
        "kani-pam-test-helper-{}-{id}.py",
        std::process::id()
    ));
    std::fs::write(&script, HELPER_SCRIPT).ok()?;
    Some((PathBuf::from("python3"), vec![script.to_string_lossy().into_owned()]))
}

fn cleanup_helper(args: &[String]) {
    if let Some(script) = args.first() {
        let _ = std::fs::remove_file(script);
    }
}

fn poll_pam(session: &mut LivePamSession, timeout: Duration) -> Vec<LivePamEvent> {
    let deadline = Instant::now() + timeout;
    let mut out = Vec::new();
    loop {
        let events = session.poll();
        if !events.is_empty() {
            out.extend(events);
            return out;
        }
        if Instant::now() >= deadline {
            panic!("timed out waiting for PAM event; seen {out:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn pam_helper_protocol_success_and_failure_without_real_auth() {
    let Some((program, args)) = python_helper() else {
        eprintln!("skipping PAM helper test: python3 not available");
        return;
    };
    let mut session = LivePamSession::start(&program, &args, "alice", "login", None)
        .expect("spawn scripted helper");
    let events = poll_pam(&mut session, Duration::from_secs(3));
    match &events[0] {
        LivePamEvent::Prompt {
            text,
            kind,
            response_required,
            response_visible,
            ..
        } => {
            assert_eq!(text, "Password for alice: ");
            assert_eq!(kind, "secret");
            assert!(*response_required);
            assert!(!*response_visible);
        }
        other => panic!("unexpected event {other:?}"),
    }
    session.respond("secret").unwrap();
    let events = poll_pam(&mut session, Duration::from_secs(3));
    assert_eq!(events, vec![LivePamEvent::Completed { result: 0 }]);

    let mut session = LivePamSession::start(&program, &args, "alice", "login", None).unwrap();
    poll_pam(&mut session, Duration::from_secs(3));
    session.respond("wrong").unwrap();
    let events = poll_pam(&mut session, Duration::from_secs(3));
    assert_eq!(events, vec![LivePamEvent::Completed { result: 1 }]);

    // Aborting kills the helper and releases the reader thread.
    let mut hanging = LivePamSession::start(&program, &args, "alice", "login", None).unwrap();
    poll_pam(&mut hanging, Duration::from_secs(3));
    hanging.abort();
    assert!(hanging.is_finished());
    cleanup_helper(&args);
}

struct IsolatedBus {
    child: Child,
    address: String,
    socket: PathBuf,
    config: PathBuf,
    _stdout: BufReader<ChildStdout>,
}

impl IsolatedBus {
    fn spawn() -> Option<Self> {
        let daemon = find_dbus_daemon()?;
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let socket = std::env::temp_dir().join(format!(
            "kani-auth-polkit-{}-{id}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&socket);
        let address_arg = format!("unix:path={}", socket.display());
        let config = socket.with_extension("conf");
        std::fs::write(&config, SESSION_CONF).ok()?;
        let config_arg = format!("--config-file={}", config.display());
        let mut child = Command::new(&daemon)
            .args([
                &config_arg,
                "--nofork",
                "--nopidfile",
                "--print-address=1",
                &format!("--address={address_arg}"),
            ])
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdout = child.stdout.take()?;
        let mut stdout = BufReader::new(stdout);
        let mut line = String::new();
        if stdout.read_line(&mut line).unwrap_or(0) == 0 {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        let address = line.trim().to_string();
        if address.is_empty() {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        Some(Self {
            child,
            address,
            socket,
            config,
            _stdout: stdout,
        })
    }

    fn connect(&self) -> zbus::Connection {
        zbus::block_on(async {
            zbus::connection::Builder::address(self.address.as_str())
                .expect("address")
                .build()
                .await
                .expect("connect private bus")
        })
    }
}

impl Drop for IsolatedBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.socket);
        let _ = std::fs::remove_file(&self.config);
    }
}

const SESSION_CONF: &str = r#"
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <auth>EXTERNAL</auth>
  <listen>unix:tmpdir=/tmp</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

fn find_dbus_daemon() -> Option<PathBuf> {
    if let Some(candidate) = std::env::var_os("KANI_TEST_DBUS_DAEMON") {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            let ok = Command::new(&path)
                .arg("--version")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|status| status.success())
                .unwrap_or(false);
            if ok {
                return Some(path);
            }
            return None;
        }
    }
    for candidate in [
        PathBuf::from("dbus-daemon"),
        PathBuf::from("/usr/bin/dbus-daemon"),
        PathBuf::from("/bin/dbus-daemon"),
        PathBuf::from("/run/current-system/sw/bin/dbus-daemon"),
    ] {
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

#[derive(Debug, Default)]
struct AuthorityState {
    registered: bool,
    unregistered: bool,
    responses: Vec<(u32, String, String, u32)>,
}

struct MockAuthority {
    state: Arc<Mutex<AuthorityState>>,
}

#[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
impl MockAuthority {
    async fn register_authentication_agent_with_options(
        &self,
        _subject: (String, HashMap<String, OwnedValue>),
        _locale: String,
        _object_path: String,
        _options: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<()> {
        self.state.lock().unwrap().registered = true;
        Ok(())
    }

    async fn register_authentication_agent(
        &self,
        _subject: (String, HashMap<String, OwnedValue>),
        _locale: String,
        _object_path: String,
    ) -> zbus::fdo::Result<()> {
        self.state.lock().unwrap().registered = true;
        Ok(())
    }

    async fn unregister_authentication_agent(
        &self,
        _subject: (String, HashMap<String, OwnedValue>),
        _object_path: String,
    ) -> zbus::fdo::Result<()> {
        let mut state = self.state.lock().unwrap();
        state.registered = false;
        state.unregistered = true;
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
        self.state
            .lock()
            .unwrap()
            .responses
            .push((uid, cookie, identity.0, id));
        Ok(())
    }
}

fn wait_polkit(
    agent: &LivePolkitAgent,
    mut predicate: impl FnMut(&LivePolkitEvent) -> bool,
    timeout: Duration,
) -> LivePolkitEvent {
    let deadline = Instant::now() + timeout;
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        if let Some(event) = agent.try_next_event() {
            seen.push(event.clone());
            if predicate(&event) {
                return event;
            }
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    panic!("timed out waiting for polkit event; seen {seen:#?}");
}

#[test]
fn live_polkit_agent_registers_prompts_retries_and_reports_success_on_private_bus() {
    let Some(bus) = IsolatedBus::spawn() else {
        eprintln!("skipping live polkit test: dbus-daemon not available");
        return;
    };
    let Some((helper_program, helper_args)) = python_helper() else {
        eprintln!("skipping live polkit test: python3 not available");
        return;
    };

    let authority_conn = bus.connect();
    let state = Arc::new(Mutex::new(AuthorityState::default()));
    let authority = MockAuthority { state: state.clone() };
    zbus::block_on(async {
        authority_conn
            .object_server()
            .at(POLKIT_AUTHORITY_PATH, authority)
            .await
            .unwrap();
        authority_conn
            .request_name_with_flags(
                POLKIT_SERVICE,
                zbus::fdo::RequestNameFlags::DoNotQueue.into(),
            )
            .await
            .unwrap();
    });

    let config = LivePolkitConfig::session("test-session")
        .with_path("/org/kani/test/Agent")
        .with_uid(1000);
    let agent = LivePolkitAgent::start(
        &bus.address,
        config,
        &helper_program,
        helper_args.clone(),
        "polkit-1",
    )
    .expect("start live polkit agent");
    assert!(agent.is_registered());
    assert_eq!(agent.path(), "/org/kani/test/Agent");
    assert!(state.lock().unwrap().registered);

    let authority_name = authority_conn
        .unique_name()
        .map(|name| name.to_string())
        .unwrap();
    let client = bus.connect();
    let client_name = client
        .unique_name()
        .map(|name| name.to_string())
        .unwrap();
    let mut agent_unique = None;
    for _ in 0..100 {
        let names: Vec<String> = zbus::block_on(async {
            client
                .call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus"),
                    "ListNames",
                    &(),
                )
                .await
                .unwrap()
                .body()
                .deserialize()
                .unwrap()
        });
        for name in names {
            if name.starts_with(':') && name != client_name && name != authority_name {
                agent_unique = Some(name);
                break;
            }
        }
        if agent_unique.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let agent_unique = agent_unique.expect("agent unique name");

    let caller = bus.connect();
    let destination = agent_unique.clone();
    let begin = std::thread::spawn(move || {
        zbus::block_on(async move {
            let mut details = HashMap::new();
            details.insert("polkit.caller-pid".to_string(), "42".to_string());
            let mut ident = HashMap::new();
            ident.insert("uid".to_string(), OwnedValue::from(1000u32));
            let identities = vec![("unix-user".to_string(), ident)];
            caller
                .call_method(
                    Some(destination.as_str()),
                    "/org/kani/test/Agent",
                    Some(POLKIT_AGENT_INTERFACE),
                    "BeginAuthentication",
                    &DynamicTuple((
                        "org.example.test".to_string(),
                        "Authentication is required".to_string(),
                        "dialog-password".to_string(),
                        details,
                        "cookie-1".to_string(),
                        identities,
                    )),
                )
                .await
                .map(|_| ())
                .map_err(|err| err.to_string())
        })
    });

    wait_polkit(
        &agent,
        |event| matches!(event, LivePolkitEvent::Prompt { message, echo: false, .. } if message.contains("Password")),
        Duration::from_secs(3),
    );
    let flow = agent
        .drain_events()
        .into_iter()
        .find_map(|event| match event {
            LivePolkitEvent::FlowChanged { flow } => Some(flow),
            _ => None,
        });
    let _ = flow;

    agent.submit("wrong").unwrap();
    wait_polkit(
        &agent,
        |event| matches!(event, LivePolkitEvent::AuthenticationFailed { .. }),
        Duration::from_secs(3),
    );
    wait_polkit(
        &agent,
        |event| matches!(event, LivePolkitEvent::Prompt { .. }),
        Duration::from_secs(3),
    );
    agent.submit("secret").unwrap();
    wait_polkit(
        &agent,
        |event| matches!(event, LivePolkitEvent::AuthenticationSucceeded { .. }),
        Duration::from_secs(3),
    );
    begin.join().unwrap().expect("BeginAuthentication succeeds");
    {
        let state = state.lock().unwrap();
        assert_eq!(state.responses.len(), 1);
        assert_eq!(state.responses[0].0, 1000);
        assert_eq!(state.responses[0].1, "cookie-1");
        assert_eq!(state.responses[0].2, "unix-user");
        assert_eq!(state.responses[0].3, 1000);
    }
    let mut agent = agent;
    agent.shutdown();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !state.lock().unwrap().unregistered && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(state.lock().unwrap().unregistered);
    cleanup_helper(&helper_args);
}
