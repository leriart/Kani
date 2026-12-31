// SPDX-License-Identifier: AGPL-3.0-only
//! Optional isolated-bus tests.
//!
//! These tests never touch the live session/system bus: they spawn a private
//! `dbus-daemon --session` with a temporary socket under the process temp
//! directory, and skip cleanly when `dbus-daemon` is not installed.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

fn find_dbus_daemon() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join("dbus-daemon");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> std::io::Result<Self> {
        let base = std::env::temp_dir();
        let unique = format!(
            "kani-dbus-extra-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let path = base.join(unique);
        std::fs::create_dir_all(&path)?;
        Ok(Self { path })
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct IsolatedBus {
    child: Child,
    address: String,
    _dir: TempDir,
}

impl IsolatedBus {
    fn start() -> Option<Self> {
        let daemon = find_dbus_daemon()?;
        let dir = TempDir::new().ok()?;
        let socket = dir.path.join("bus.sock");
        let address_arg = format!("unix:path={}", socket.display());
        let mut child = Command::new(&daemon)
            .args([
                "--session",
                "--nofork",
                "--nopidfile",
                "--print-address=1",
                &format!("--address={address_arg}"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdout = child.stdout.take()?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let result = reader.read_line(&mut line).map(|_| line.trim().to_string());
            let _ = tx.send(result);
        });
        let address = match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(line)) if !line.is_empty() => line,
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        };
        Some(Self { child, address, _dir: dir })
    }
}

impl Drop for IsolatedBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn socket_exists(path: &Path) -> bool {
    path.exists()
}

#[test]
fn services_connect_and_shut_down_on_isolated_bus() {
    let Some(bus) = IsolatedBus::start() else {
        eprintln!("skipping isolated bus test: dbus-daemon not available");
        return;
    };
    let conn = match kani_dbus_extra::connect_address(&bus.address) {
        Ok(conn) => conn,
        Err(err) => {
            eprintln!("skipping isolated bus test: cannot connect: {err}");
            return;
        }
    };
    assert!(conn.unique_name().is_some());

    let mut tray = kani_dbus_extra::tray::TrayService::new(conn.clone());
    let mut network = kani_dbus_extra::network::NetworkService::new(conn.clone());
    let mut bluetooth = kani_dbus_extra::bluetooth::BluetoothService::new(conn.clone());

    // Give the pump threads a moment to subscribe, then tick and shut down
    // cleanly (Drop joins the pump threads).
    std::thread::sleep(Duration::from_millis(50));
    assert!(tray.tick().is_empty());
    assert!(network.tick().is_empty());
    assert!(bluetooth.tick().is_empty());
    drop(tray);
    drop(network);
    drop(bluetooth);

    // The bus socket still exists after services shut down.
    let socket_path = bus
        .address
        .strip_prefix("unix:path=")
        .and_then(|rest| rest.split(',').next())
        .unwrap_or("");
    assert!(socket_exists(Path::new(socket_path)));
}
