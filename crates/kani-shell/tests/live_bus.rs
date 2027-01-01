//! Optional private-bus test for the shared live service worker. Skips
//! cleanly when `dbus-daemon` is unavailable; never touches the real session
//! bus.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use kani_shell::services::{spawn_live_worker, LiveCommand, MprisCommand, ServiceEvent};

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
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let socket = std::env::temp_dir().join(format!(
            "kani-shell-live-{}-{id}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&socket);
        let address_arg = format!("unix:path={}", socket.display());
        let mut child = Command::new(&daemon)
            .args([
                "--session",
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
            _stdout: stdout,
        })
    }
}

impl Drop for IsolatedBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.socket);
    }
}

fn find_dbus_daemon() -> Option<PathBuf> {
    if let Some(candidate) = std::env::var_os("KANI_TEST_DBUS_DAEMON") {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return Some(path);
        }
    }
    for candidate in [
        PathBuf::from("/usr/bin/dbus-daemon"),
        PathBuf::from("/bin/dbus-daemon"),
        PathBuf::from("/run/current-system/sw/bin/dbus-daemon"),
    ] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

struct MockRoot;

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl MockRoot {
    #[zbus(property)]
    fn identity(&self) -> String {
        "Live Mock".into()
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> String {
        "live-mock".into()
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

struct MockPlayer;

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl MockPlayer {
    fn play(&self) -> zbus::fdo::Result<()> {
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
    fn loop_status(&self) -> String {
        "Playlist".into()
    }
    #[zbus(property)]
    fn shuffle(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn volume(&self) -> f64 {
        0.75
    }
    #[zbus(property)]
    fn position(&self) -> i64 {
        42_000_000
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, zbus::zvariant::OwnedValue> {
        let mut map = HashMap::new();
        map.insert(
            "mpris:trackid".into(),
            zbus::zvariant::OwnedValue::from(
                zbus::zvariant::ObjectPath::try_from("/track/1").unwrap(),
            ),
        );
        map.insert(
            "xesam:title".into(),
            zbus::zvariant::OwnedValue::from(zbus::zvariant::Str::from("Live Song")),
        );
        map.insert(
            "xesam:artist".into(),
            zbus::zvariant::OwnedValue::try_from(zbus::zvariant::Value::from(vec![
                zbus::zvariant::Str::from("Artist"),
            ]))
            .unwrap(),
        );
        map.insert(
            "mpris:artUrl".into(),
            zbus::zvariant::OwnedValue::from(zbus::zvariant::Str::from("file:///cover.png")),
        );
        map.insert(
            "mpris:length".into(),
            zbus::zvariant::OwnedValue::from(120_000_000_i64),
        );
        map
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

#[test]
fn live_worker_discovers_mpris_and_dispatches_commands_on_isolated_bus() {
    let Some(bus) = IsolatedBus::spawn() else {
        eprintln!("skipping live worker test: dbus-daemon not available");
        return;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = spawn_live_worker(
        bus.address.clone(),
        Duration::from_millis(50),
        tx,
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    // Wait for worker connection to settle before registering the player.
    loop {
        if let Ok(event) = rx.try_recv() {
            match event {
                ServiceEvent::Error { .. } => {}
                _ => break,
            }
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut server_conn = None;
    let deadline = Instant::now() + Duration::from_secs(3);
    while server_conn.is_none() {
        if let Ok(conn) =
            zbus::blocking::connection::Builder::address(bus.address.as_str()).and_then(|b| b.build())
        {
            server_conn = Some(conn);
        } else if Instant::now() >= deadline {
            break;
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let conn = server_conn.expect("connect mock server");
    conn.object_server()
        .at("/org/mpris/MediaPlayer2", MockRoot)
        .unwrap();
    conn.object_server()
        .at("/org/mpris/MediaPlayer2", MockPlayer)
        .unwrap();
    conn.request_name("org.mpris.MediaPlayer2.live").unwrap();
    let mut found = None;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        while let Ok(event) = rx.try_recv() {
            if let ServiceEvent::Mpris(players) = event {
                if players
                    .iter()
                    .any(|p| p.bus_name == "org.mpris.MediaPlayer2.live")
                {
                    found = Some(players);
                    break;
                }
            }
        }
        if found.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let players = found.expect("live worker discovered MPRIS player");
    let player = players
        .iter()
        .find(|p| p.bus_name == "org.mpris.MediaPlayer2.live")
        .unwrap();
    assert_eq!(player.identity, "Live Mock");
    assert_eq!(player.metadata.title.as_deref(), Some("Live Song"));
    assert_eq!(player.metadata.art_url.as_deref(), Some("file:///cover.png"));
    assert_eq!(player.metadata.length_ms(), Some(120_000));
    assert_eq!(player.volume, 0.75);
    assert!(player.can_control && player.can_seek);

    assert!(worker.request(LiveCommand::Mpris {
        bus_name: "org.mpris.MediaPlayer2.live".into(),
        command: MprisCommand::Play,
    }));
    std::thread::sleep(Duration::from_millis(60));
    drop(conn);
    drop(worker);
}
