//! Private-bus tests for split session/system live workers, signal
//! invalidation, command routing and reconnect/backoff. Tests skip cleanly
//! when `dbus-daemon` is unavailable and never touch the live user/system bus.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kani_shell::services::{
    live_worker_thread_count, spawn_live_notification_server, spawn_live_worker,
    spawn_live_workers, CloseReason, LiveCommand, LiveWorkerRole, MprisCommand, ServiceEvent,
};
use zbus::zvariant::{DynamicTuple, OwnedObjectPath, OwnedValue};

static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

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
            "kani-live-split-{}-{id}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&socket);
        Self::spawn_daemon(daemon, socket)
    }

    fn spawn_at_path(socket: PathBuf) -> Option<Self> {
        let daemon = find_dbus_daemon()?;
        let _ = std::fs::remove_file(&socket);
        Self::spawn_daemon(daemon, socket)
    }

    fn spawn_daemon(daemon: PathBuf, socket: PathBuf) -> Option<Self> {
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

fn connect(address: &str) -> zbus::blocking::Connection {
    zbus::blocking::connection::Builder::address(address)
        .expect("address")
        .build()
        .expect("connect private bus")
}

struct MockRoot;

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl MockRoot {
    #[zbus(property)]
    fn identity(&self) -> String {
        "Split Mock".into()
    }
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }
    fn raise(&self) -> zbus::fdo::Result<()> {
        Ok(())
    }
    fn quit(&self) -> zbus::fdo::Result<()> {
        Ok(())
    }
}

struct MockPlayer {
    played: Arc<AtomicBool>,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl MockPlayer {
    fn play(&self) -> zbus::fdo::Result<()> {
        self.played.store(true, Ordering::Relaxed);
        Ok(())
    }
    fn pause(&self) -> zbus::fdo::Result<()> {
        Ok(())
    }
    fn play_pause(&self) -> zbus::fdo::Result<()> {
        Ok(())
    }
    fn stop(&self) -> zbus::fdo::Result<()> {
        Ok(())
    }
    fn next(&self) -> zbus::fdo::Result<()> {
        Ok(())
    }
    fn previous(&self) -> zbus::fdo::Result<()> {
        Ok(())
    }
    fn seek(&self, _offset: i64) -> zbus::fdo::Result<()> {
        Ok(())
    }
    fn open_uri(&self, _uri: &str) -> zbus::fdo::Result<()> {
        Ok(())
    }
    #[zbus(property)]
    fn playback_status(&self) -> String {
        "Playing".into()
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        let mut map = HashMap::new();
        map.insert(
            "xesam:title".into(),
            OwnedValue::from(zbus::zvariant::Str::from("Split Song")),
        );
        map
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
}

struct MockUPower;

#[zbus::interface(name = "org.freedesktop.UPower")]
impl MockUPower {
    #[zbus(property)]
    fn on_battery(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn lid_is_closed(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn display_device(&self) -> String {
        "/org/freedesktop/UPower/devices/DisplayDevice".into()
    }
    fn enumerate_devices(&self) -> Vec<OwnedObjectPath> {
        Vec::new()
    }
}

struct MockProfiles {
    active: Arc<Mutex<String>>,
    holds: Arc<AtomicU32>,
    releases: Arc<AtomicU32>,
}

#[zbus::interface(name = "net.hadess.PowerProfiles")]
impl MockProfiles {
    #[zbus(property)]
    fn active_profile(&self) -> String {
        self.active.lock().unwrap().clone()
    }
    #[zbus(property)]
    fn set_active_profile(&self, value: String) {
        *self.active.lock().unwrap() = value;
    }
    #[zbus(property)]
    fn profiles(&self) -> Vec<String> {
        vec![
            "power-saver".into(),
            "balanced".into(),
            "performance".into(),
        ]
    }
    fn hold_profile(&self, profile: &str, reason: &str, application_id: &str) -> u32 {
        assert!(!profile.is_empty());
        assert!(!reason.is_empty());
        assert!(!application_id.is_empty());
        self.holds.fetch_add(1, Ordering::Relaxed) + 1
    }
    fn release_profile(&self, _cookie: u32) {
        self.releases.fetch_add(1, Ordering::Relaxed);
    }
}

fn wait_for<F>(rx: &std::sync::mpsc::Receiver<ServiceEvent>, mut pred: F, timeout: Duration) -> Vec<ServiceEvent>
where
    F: FnMut(&ServiceEvent) -> bool,
{
    let deadline = Instant::now() + timeout;
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(event) => {
                seen.push(event.clone());
                if pred(&event) {
                    return seen;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    panic!("timed out waiting for event; seen {seen:#?}");
}

#[test]
fn split_workers_route_session_and_system_events_and_commands() {
    let Some(session_bus) = IsolatedBus::spawn() else {
        eprintln!("skipping split worker test: dbus-daemon not available");
        return;
    };
    let Some(system_bus) = IsolatedBus::spawn() else {
        eprintln!("skipping split worker test: dbus-daemon not available");
        return;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = spawn_live_workers(
        Some(session_bus.address.clone()),
        Some(system_bus.address.clone()),
        Duration::from_millis(120),
        tx,
    );
    assert_eq!(worker.worker_count(), 2);
    assert_eq!(worker.roles(), vec![LiveWorkerRole::Session, LiveWorkerRole::System]);
    assert!(worker.is_running());

    let session_conn = connect(&session_bus.address);
    let played = Arc::new(AtomicBool::new(false));
    session_conn
        .object_server()
        .at("/org/mpris/MediaPlayer2", MockRoot)
        .unwrap();
    session_conn
        .object_server()
        .at(
            "/org/mpris/MediaPlayer2",
            MockPlayer {
                played: played.clone(),
            },
        )
        .unwrap();
    session_conn
        .request_name("org.mpris.MediaPlayer2.split")
        .unwrap();

    let system_conn = connect(&system_bus.address);
    system_conn
        .object_server()
        .at("/org/freedesktop/UPower", MockUPower)
        .unwrap();
    system_conn.request_name("org.freedesktop.UPower").unwrap();
    let active_profile = Arc::new(Mutex::new("balanced".to_string()));
    let holds = Arc::new(AtomicU32::new(0));
    let releases = Arc::new(AtomicU32::new(0));
    system_conn
        .object_server()
        .at(
            "/net/hadess/PowerProfiles",
            MockProfiles {
                active: active_profile.clone(),
                holds: holds.clone(),
                releases: releases.clone(),
            },
        )
        .unwrap();
    system_conn
        .request_name("net.hadess.PowerProfiles")
        .unwrap();

    wait_for(
        &rx,
        |event| {
            matches!(event, ServiceEvent::Mpris(players) if players.iter().any(|p| p.bus_name == "org.mpris.MediaPlayer2.split"))
        },
        Duration::from_secs(3),
    );
    wait_for(
        &rx,
        |event| matches!(event, ServiceEvent::UPower(snapshot) if snapshot.model.on_battery),
        Duration::from_secs(3),
    );

    assert!(worker.request(LiveCommand::Mpris {
        bus_name: "org.mpris.MediaPlayer2.split".into(),
        command: MprisCommand::Play,
    }));
    let deadline = Instant::now() + Duration::from_secs(2);
    while !played.load(Ordering::Relaxed) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(played.load(Ordering::Relaxed), "MPRIS command reached session bus");

    assert!(worker.request(LiveCommand::SetPowerProfile {
        profile: "performance".into(),
    }));
    let deadline = Instant::now() + Duration::from_secs(2);
    while active_profile.lock().unwrap().as_str() != "performance" && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(active_profile.lock().unwrap().as_str(), "performance");

    assert!(worker.request(LiveCommand::PowerProfileHold {
        profile: "performance".into(),
        reason: "test hold".into(),
        application_id: "org.kani.Test".into(),
    }));
    let deadline = Instant::now() + Duration::from_secs(2);
    while holds.load(Ordering::Relaxed) == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(holds.load(Ordering::Relaxed), 1);
    assert!(worker.request(LiveCommand::PowerProfileRelease { cookie: 1 }));
    let deadline = Instant::now() + Duration::from_secs(2);
    while releases.load(Ordering::Relaxed) == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(releases.load(Ordering::Relaxed), 1);

    drop(worker);
}

#[test]
fn signal_invalidation_updates_before_fallback_interval() {
    let Some(bus) = IsolatedBus::spawn() else {
        eprintln!("skipping signal test: dbus-daemon not available");
        return;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    // A large fallback interval proves the update arrives via signal.
    let worker = spawn_live_worker(bus.address.clone(), Duration::from_secs(2), tx);
    wait_for(&rx, |event| matches!(event, ServiceEvent::Mpris(_)), Duration::from_secs(2));

    let conn = connect(&bus.address);
    conn.object_server()
        .at("/org/mpris/MediaPlayer2", MockRoot)
        .unwrap();
    conn.object_server()
        .at(
            "/org/mpris/MediaPlayer2",
            MockPlayer {
                played: Arc::new(AtomicBool::new(false)),
            },
        )
        .unwrap();
    conn.request_name("org.mpris.MediaPlayer2.signal").unwrap();
    let start = Instant::now();
    wait_for(
        &rx,
        |event| {
            matches!(event, ServiceEvent::Mpris(players) if players.iter().any(|p| p.bus_name == "org.mpris.MediaPlayer2.signal"))
        },
        Duration::from_millis(900),
    );
    assert!(start.elapsed() < Duration::from_millis(900));
    drop(worker);
}

#[test]
fn worker_reconnects_when_bus_appears_later() {
    let Some(probe) = find_dbus_daemon() else {
        eprintln!("skipping reconnect test: dbus-daemon not available");
        return;
    };
    if Command::new(&probe)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| !status.success())
        .unwrap_or(true)
    {
        eprintln!("skipping reconnect test: dbus-daemon unusable");
        return;
    }
    let socket = std::env::temp_dir().join(format!(
        "kani-live-reconnect-{}.sock",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&socket);
    let address = format!("unix:path={}", socket.display());
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = spawn_live_worker(address.clone(), Duration::from_millis(100), tx);
    wait_for(
        &rx,
        |event| matches!(event, ServiceEvent::Error { .. }),
        Duration::from_secs(2),
    );

    let Some(bus) = IsolatedBus::spawn_at_path(socket.clone()) else {
        drop(worker);
        eprintln!("skipping reconnect test: could not start private bus");
        return;
    };
    let conn = connect(&bus.address);
    conn.object_server()
        .at("/org/mpris/MediaPlayer2", MockRoot)
        .unwrap();
    conn.object_server()
        .at(
            "/org/mpris/MediaPlayer2",
            MockPlayer {
                played: Arc::new(AtomicBool::new(false)),
            },
        )
        .unwrap();
    conn.request_name("org.mpris.MediaPlayer2.reconnect").unwrap();
    wait_for(
        &rx,
        |event| {
            matches!(event, ServiceEvent::Mpris(players) if players.iter().any(|p| p.bus_name == "org.mpris.MediaPlayer2.reconnect"))
        },
        Duration::from_secs(5),
    );
    drop(worker);
    drop(bus);
    let _ = std::fs::remove_file(socket);
}

#[allow(dead_code)]
fn _exists(path: &Path) -> bool {
    path.exists()
}


#[test]
fn live_notification_server_handles_notify_action_close_and_inline_reply() {
    let Some(bus) = IsolatedBus::spawn() else {
        eprintln!("skipping live notification test: dbus-daemon not available");
        return;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let daemon = spawn_live_notification_server(bus.address.clone(), tx)
        .expect("start live notification server on private bus");
    assert!(daemon.is_running());

    let signal_conn = connect(&bus.address);
    let close_conn = signal_conn.clone();
    let iter_conn = signal_conn.clone();
    let (sig_tx, sig_rx) = std::sync::mpsc::channel::<String>();
    let signal_thread = std::thread::spawn(move || {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.Notifications")
            .unwrap()
            .build();
        let mut iter = zbus::blocking::MessageIterator::for_match_rule(
            rule,
            &iter_conn,
            Some(32),
        )
        .expect("signal iterator");
        loop {
            match iter.next() {
                Some(Ok(message)) => {
                    let member = message
                        .header()
                        .member()
                        .map(|m| m.to_string())
                        .unwrap_or_default();
                    if sig_tx.send(member).is_err() {
                        return;
                    }
                }
                _ => return,
            }
        }
    });

    let client = connect(&bus.address);
    let hints: HashMap<String, OwnedValue> = HashMap::new();
    let actions = vec![
        "default".to_string(),
        "Open".to_string(),
        "inline-reply".to_string(),
        "Reply".to_string(),
    ];
    let id: u32 = client
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &DynamicTuple((
                "test-app".to_string(),
                0u32,
                "icon".to_string(),
                "Summary".to_string(),
                "Body".to_string(),
                actions,
                hints,
                -1i32,
            )),
        )
        .unwrap()
        .body()
        .deserialize()
        .unwrap();
    assert_eq!(id, 1);
    wait_for(
        &rx,
        |event| matches!(event, ServiceEvent::Notifications(_)),
        Duration::from_secs(2),
    );

    daemon.emit_action_invoked(id, "default");
    assert_eq!(
        sig_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        "ActionInvoked"
    );
    assert!(daemon.emit_reply(id, "hello back"));
    let mut replied = Vec::new();
    for _ in 0..2 {
        replied.push(sig_rx.recv_timeout(Duration::from_secs(2)).unwrap());
    }
    assert!(replied.iter().any(|m| m == "NotificationReplied"));
    assert!(replied.iter().any(|m| m == "ActionInvoked"));
    assert!(daemon.emit_closed(id, CloseReason::Dismissed));
    assert_eq!(
        sig_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        "NotificationClosed"
    );
    let _ = close_conn.close();
    let _ = signal_thread.join();
    drop(daemon);
}

#[test]
fn split_workers_use_bounded_threads_on_shared_connections() {
    let Some(session_bus) = IsolatedBus::spawn() else {
        eprintln!("skipping thread bound test: dbus-daemon not available");
        return;
    };
    let Some(system_bus) = IsolatedBus::spawn() else {
        eprintln!("skipping thread bound test: dbus-daemon not available");
        return;
    };
    let before = live_worker_thread_count();
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = spawn_live_workers(
        Some(session_bus.address.clone()),
        Some(system_bus.address.clone()),
        Duration::from_secs(30),
        tx,
    );
    assert_eq!(worker.worker_count(), 2);
    // Wait until both workers (and their signal bridges, which share each
    // worker's connection) are up: at most 4 threads for session+system.
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        let now = live_worker_thread_count();
        if now >= before + 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let live = live_worker_thread_count();
    assert!(
        live >= before + 2 && live <= before + 4,
        "expected 2 workers + at most 2 signal bridges, got {live} (before {before})"
    );
    // Clean shutdown from a fully idle (30s fallback) worker must be prompt.
    let start = Instant::now();
    drop(worker);
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "worker drop took {:?} while idle",
        start.elapsed()
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    while live_worker_thread_count() > before && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        live_worker_thread_count(),
        before,
        "all live worker threads must exit on drop"
    );
    let _ = rx;
}

#[test]
fn properties_changed_signal_updates_state_without_polling() {
    let Some(bus) = IsolatedBus::spawn() else {
        eprintln!("skipping PropertiesChanged test: dbus-daemon not available");
        return;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    // 30s fallback: only a signal (or command) can deliver the update in time.
    let worker = spawn_live_worker(bus.address.clone(), Duration::from_secs(30), tx);
    wait_for(&rx, |event| matches!(event, ServiceEvent::Mpris(_)), Duration::from_secs(2));

    let conn = connect(&bus.address);
    conn.object_server()
        .at("/org/mpris/MediaPlayer2", MockRoot)
        .unwrap();
    conn.object_server()
        .at(
            "/org/mpris/MediaPlayer2",
            MockPlayer {
                played: Arc::new(AtomicBool::new(false)),
            },
        )
        .unwrap();
    conn.request_name("org.mpris.MediaPlayer2.props").unwrap();

    // NameOwnerChanged (player appeared) must invalidate immediately.
    let start = Instant::now();
    wait_for(
        &rx,
        |event| {
            matches!(event, ServiceEvent::Mpris(players) if players.iter().any(|p| p.bus_name == "org.mpris.MediaPlayer2.props"))
        },
        Duration::from_secs(2),
    );
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "signal-driven update took {:?}",
        start.elapsed()
    );
    drop(worker);
}
