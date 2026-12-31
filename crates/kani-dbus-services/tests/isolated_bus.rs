//! Optional integration tests against a private `dbus-daemon --session`.
//!
//! The daemon is always started with `DBUS_SESSION_BUS_ADDRESS` removed and a
//! socket under the OS temporary directory; tests skip
//! gracefully when `dbus-daemon` is not installed. They never touch the live
//! user session bus.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use kani_dbus_services::{Error, NotificationDaemon, PowerProfile, UPowerService};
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
        let socket = base.join(format!(
            "kani-dbus-s13-{}-{id}.sock",
            std::process::id()
        ));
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

fn skip() {
    eprintln!("skipping isolated D-Bus test: dbus-daemon is not available");
}

#[test]
fn notification_daemon_serves_on_isolated_bus() {
    let Some(bus) = IsolatedBus::spawn() else {
        skip();
        return;
    };
    zbus::block_on(async {
        let daemon_conn = kani_dbus_services::connect_address(&bus.address)
            .await
            .expect("connect daemon connection");
        let daemon = NotificationDaemon::start(daemon_conn.clone())
            .await
            .expect("start notification daemon");

        let client_conn = kani_dbus_services::connect_address(&bus.address)
            .await
            .expect("connect client connection");
        let proxy = zbus::proxy::Builder::<zbus::Proxy<'_>>::new(&client_conn)
            .destination("org.freedesktop.Notifications")
            .unwrap()
            .path("/org/freedesktop/Notifications")
            .unwrap()
            .interface("org.freedesktop.Notifications")
            .unwrap()
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await
            .expect("build notifications proxy");

        let capabilities: Vec<String> = proxy
            .call("GetCapabilities", &DynamicTuple(()))
            .await
            .expect("GetCapabilities");
        assert!(capabilities.iter().any(|c| c == "body"));
        assert!(capabilities.iter().any(|c| c == "actions"));

        let info: (String, String, String, String) = proxy
            .call("GetServerInformation", &DynamicTuple(()))
            .await
            .expect("GetServerInformation");
        assert_eq!(info.0, "kani");
        assert_eq!(info.1, "kani");
        assert_eq!(info.3, "1.2");

        let hints: HashMap<String, OwnedValue> = HashMap::new();
        let actions = vec!["default".to_string(), "Open".to_string()];
        let id: u32 = proxy
            .call(
                "Notify",
                &DynamicTuple((
                    "integration-app",
                    0u32,
                    "icon",
                    "hello",
                    "body",
                    actions,
                    hints,
                    -1i32,
                )),
            )
            .await
            .expect("Notify");
        assert_eq!(id, 1);
        let stored = daemon.notifications();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].summary, "hello");
        assert_eq!(stored[0].app_name, "integration-app");

        let _: () = proxy
            .call("CloseNotification", &DynamicTuple((id,)))
            .await
            .expect("CloseNotification");
        assert!(daemon.notifications().is_empty());

        // keepOnReload(false) expires live notifications.
        let second: u32 = proxy
            .call(
                "Notify",
                &DynamicTuple((
                    "integration-app",
                    0u32,
                    "icon",
                    "second",
                    "body",
                    Vec::<String>::new(),
                    HashMap::<String, OwnedValue>::new(),
                    0i32,
                )),
            )
            .await
            .expect("Notify 2");
        assert_eq!(second, 2);
        daemon.reload(false).await.expect("reload");
        assert!(daemon.notifications().is_empty());

        // A second daemon must not steal the name.
        let other_conn = kani_dbus_services::connect_address(&bus.address)
            .await
            .expect("connect second connection");
        let err = NotificationDaemon::start(other_conn)
            .await
            .err()
            .expect("second daemon must fail");
        assert!(matches!(err, Error::NameTaken(_)), "unexpected error: {err}");

        daemon.release().await.expect("release");
        drop(client_conn);
        drop(daemon_conn);
    });
}

struct MockMprisRoot;

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl MockMprisRoot {
    #[zbus(property)]
    fn identity(&self) -> String {
        "Mock Player".to_string()
    }

    #[zbus(property)]
    fn desktop_entry(&self) -> String {
        "mock-player".to_string()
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

struct MockMprisPlayer;

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl MockMprisPlayer {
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
        "Paused".to_string()
    }

    #[zbus(property)]
    fn loop_status(&self) -> String {
        "None".to_string()
    }

    #[zbus(property)]
    fn shuffle(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        0.5
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        1_234_000
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        let mut map = HashMap::new();
        map.insert(
            "mpris:trackid".to_string(),
            OwnedValue::from(zbus::zvariant::ObjectPath::try_from("/track/1").unwrap()),
        );
        map.insert(
            "xesam:title".to_string(),
            OwnedValue::from(zbus::zvariant::Str::from("Integration Song")),
        );
        map.insert(
            "xesam:artist".to_string(),
            OwnedValue::try_from(zbus::zvariant::Value::from(vec![
                zbus::zvariant::Str::from("Artist A"),
                zbus::zvariant::Str::from("Artist B"),
            ]))
            .unwrap(),
        );
        map.insert(
            "xesam:album".to_string(),
            OwnedValue::from(zbus::zvariant::Str::from("Integration Album")),
        );
        map.insert(
            "xesam:albumArtist".to_string(),
            OwnedValue::from(zbus::zvariant::Str::from("Album Artist")),
        );
        map.insert(
            "mpris:length".to_string(),
            OwnedValue::from(180_000_000_i64),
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
fn mpris_service_reads_and_controls_mock_player_on_isolated_bus() {
    let Some(bus) = IsolatedBus::spawn() else {
        skip();
        return;
    };
    zbus::block_on(async {
        let server_conn = kani_dbus_services::connect_address(&bus.address)
            .await
            .expect("connect mock player");
        server_conn
            .object_server()
            .at("/org/mpris/MediaPlayer2", MockMprisRoot)
            .await
            .expect("register root interface");
        server_conn
            .object_server()
            .at("/org/mpris/MediaPlayer2", MockMprisPlayer)
            .await
            .expect("register player interface");
        server_conn
            .request_name("org.mpris.MediaPlayer2.mock")
            .await
            .expect("own mock MPRIS name");

        let client_conn = kani_dbus_services::connect_address(&bus.address)
            .await
            .expect("connect MPRIS service");
        let service = kani_dbus_services::MprisService::new(client_conn);

        let names = service.list_players().await.expect("list players");
        assert_eq!(names, vec!["org.mpris.MediaPlayer2.mock".to_string()]);

        let events = service.refresh().await.expect("refresh");
        assert!(events
            .iter()
            .any(|event| matches!(event, kani_dbus_services::MprisEvent::PlayerAppeared { .. })));
        let player = service
            .player("org.mpris.MediaPlayer2.mock")
            .expect("player registered");
        assert!(player.ready);
        assert_eq!(player.identity, "Mock Player");
        assert_eq!(player.desktop_entry.as_deref(), Some("mock-player"));
        assert_eq!(player.playback_status, kani_dbus_services::MprisPlaybackStatus::Paused);
        assert_eq!(player.volume, 0.5);
        assert!(player.can_play && player.can_pause && player.can_seek);
        assert_eq!(
            player.metadata.title.as_deref(),
            Some("Integration Song")
        );
        assert_eq!(player.metadata.artist_line(), "Artist A, Artist B");
        assert_eq!(
            player.metadata.album.as_deref(),
            Some("Integration Album")
        );
        assert_eq!(player.metadata.length_ms(), Some(180_000));
        assert_eq!(
            service.album_artists("org.mpris.MediaPlayer2.mock"),
            vec!["Album Artist".to_string()]
        );

        let position = service
            .sync_position("org.mpris.MediaPlayer2.mock", 5000)
            .await
            .expect("sync position");
        assert_eq!(position, 1_234_000);

        service
            .execute("org.mpris.MediaPlayer2.mock", &kani_dbus_services::MprisCommand::Play)
            .await
            .expect("play command");
        service
            .execute("org.mpris.MediaPlayer2.mock", &kani_dbus_services::MprisCommand::Raise)
            .await
            .expect("raise command");
        service
            .execute("org.mpris.MediaPlayer2.mock", &kani_dbus_services::MprisCommand::Quit)
            .await
            .expect("quit command");

        drop(server_conn);
    });
}

struct MockUPowerRoot;

#[zbus::interface(name = "org.freedesktop.UPower")]
impl MockUPowerRoot {
    fn enumerate_devices(&self) -> Vec<zbus::zvariant::OwnedObjectPath> {
        vec!["/org/freedesktop/UPower/devices/battery_BAT0"
            .try_into()
            .expect("device path")]
    }

    #[zbus(property)]
    fn on_battery(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn lid_is_closed(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn display_device(&self) -> zbus::zvariant::OwnedObjectPath {
        "/org/freedesktop/UPower/devices/battery_BAT0"
            .try_into()
            .expect("display device path")
    }
}

struct MockUPowerDevice;

#[zbus::interface(name = "org.freedesktop.UPower.Device")]
impl MockUPowerDevice {
    #[zbus(property)]
    fn percentage(&self) -> f64 {
        64.5
    }

    #[zbus(property)]
    fn state(&self) -> u32 {
        2
    }

    #[zbus(property)]
    fn energy(&self) -> f64 {
        30.0
    }

    #[zbus(property)]
    fn energy_full(&self) -> f64 {
        50.0
    }

    #[zbus(property)]
    fn energy_rate(&self) -> f64 {
        8.0
    }

    #[zbus(property)]
    fn time_to_empty(&self) -> i64 {
        5400
    }

    #[zbus(property)]
    fn time_to_full(&self) -> i64 {
        0
    }

    #[zbus(property)]
    fn capacity(&self) -> f64 {
        87.5
    }

    #[zbus(property)]
    fn is_present(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn icon_name(&self) -> String {
        "battery-good-symbolic".to_string()
    }

    #[zbus(property)]
    fn model(&self) -> String {
        "Mock Cell".to_string()
    }

    #[zbus(property)]
    fn native_path(&self) -> String {
        "BAT0".to_string()
    }
}

struct MockPowerProfilesState {
    active: std::sync::Mutex<String>,
}

struct MockPowerProfiles {
    state: std::sync::Arc<MockPowerProfilesState>,
}

#[zbus::interface(name = "net.hadess.PowerProfiles")]
impl MockPowerProfiles {
    #[zbus(property)]
    fn active_profile(&self) -> String {
        self.state.active.lock().unwrap().clone()
    }

    #[zbus(property)]
    fn set_active_profile(&self, value: &str) {
        *self.state.active.lock().unwrap() = value.to_string();
    }

    #[zbus(property)]
    fn profiles(&self) -> Vec<String> {
        vec![
            "power-saver".to_string(),
            "balanced".to_string(),
            "performance".to_string(),
        ]
    }

    #[zbus(property)]
    fn holds(&self) -> Vec<HashMap<String, String>> {
        let mut hold = HashMap::new();
        hold.insert("application_id".to_string(), "org.example.Game".to_string());
        hold.insert("profile".to_string(), "performance".to_string());
        hold.insert("reason".to_string(), "gaming".to_string());
        vec![hold]
    }

    #[zbus(property)]
    fn performance_degraded(&self) -> String {
        "high-operating-temperature".to_string()
    }
}

#[test]
fn upower_service_queries_and_sets_profile_on_isolated_bus() {
    let Some(bus) = IsolatedBus::spawn() else {
        skip();
        return;
    };
    zbus::block_on(async {
        let server_conn = kani_dbus_services::connect_address(&bus.address)
            .await
            .expect("connect mock upower");
        server_conn
            .object_server()
            .at("/org/freedesktop/UPower", MockUPowerRoot)
            .await
            .expect("register UPower root");
        server_conn
            .object_server()
            .at(
                "/org/freedesktop/UPower/devices/battery_BAT0",
                MockUPowerDevice,
            )
            .await
            .expect("register UPower device");
        let profiles_state = std::sync::Arc::new(MockPowerProfilesState {
            active: std::sync::Mutex::new("balanced".to_string()),
        });
        server_conn
            .object_server()
            .at(
                "/net/hadess/PowerProfiles",
                MockPowerProfiles {
                    state: profiles_state.clone(),
                },
            )
            .await
            .expect("register PowerProfiles");
        server_conn
            .request_name("org.freedesktop.UPower")
            .await
            .expect("own UPower name");
        server_conn
            .request_name("net.hadess.PowerProfiles")
            .await
            .expect("own PowerProfiles name");

        let client_conn = kani_dbus_services::connect_address(&bus.address)
            .await
            .expect("connect UPower service");
        let service = UPowerService::new(client_conn);
        service.refresh().await.expect("refresh UPower");

        let state = service.state();
        assert!(state.model.service_available);
        assert!(state.model.on_battery);
        assert_eq!(state.model.devices.len(), 1);
        let device = service.display_device().expect("display device");
        assert_eq!(device.path, "/org/freedesktop/UPower/devices/battery_BAT0");
        assert_eq!(device.percentage, 64.5);
        assert_eq!(device.state, kani_shell::services::BatteryState::Discharging);
        assert_eq!(device.time_to_empty_s, 5400);
        assert_eq!(device.model, "Mock Cell");
        assert_eq!(device.icon_name, "battery-good-symbolic");
        assert_eq!(kani_dbus_services::health_percentage(&device), 87.5);

        let profiles = service.power_profiles();
        assert!(profiles.available);
        assert_eq!(profiles.active_profile, PowerProfile::Balanced);
        assert!(profiles.has_performance_profile());
        assert!(profiles.is_degraded());
        assert_eq!(profiles.holds.len(), 1);
        assert_eq!(profiles.holds[0].application_id, "org.example.Game");
        assert_eq!(profiles.holds[0].profile, PowerProfile::Performance);
        assert_eq!(profiles.holds[0].reason, "gaming");

        service
            .set_active_profile(PowerProfile::PowerSaver)
            .await
            .expect("set active profile");
        assert_eq!(*profiles_state.active.lock().unwrap(), "power-saver");
        assert_eq!(service.power_profiles().active_profile, PowerProfile::PowerSaver);

        drop(server_conn);
    });
}
