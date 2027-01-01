use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kani_host::headless::HeadlessShell;
use kani_host::X11LiveConfig;
use kani_runtime::{RuntimeConfig, X11HeadlessAction};
use kani_session::ScreenInfo;
use kani_wayland::x11::{
    encode_map_notify_event, encode_setup_success, X11PixmapFormat, X11Screen, OP_CONFIGURE_WINDOW,
};

struct MockX11Transport {
    input: Vec<u8>,
    written: Arc<Mutex<Vec<u8>>>,
    closed: bool,
}

impl Read for MockX11Transport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.closed {
            return Ok(0);
        }
        if self.input.is_empty() {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "no more mock input"));
        }
        let n = buf.len().min(self.input.len());
        buf[..n].copy_from_slice(&self.input[..n]);
        self.input.drain(..n);
        Ok(n)
    }
}

impl Write for MockX11Transport {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.written
            .lock()
            .unwrap()
            .extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl kani_wayland::x11::Transport for MockX11Transport {
    fn set_read_timeout(&mut self, _timeout: Option<Duration>) -> io::Result<()> {
        Ok(())
    }
    fn set_write_timeout(&mut self, _timeout: Option<Duration>) -> io::Result<()> {
        Ok(())
    }
    fn shutdown(&mut self) -> io::Result<()> {
        self.closed = true;
        Ok(())
    }
}

fn screen() -> X11Screen {
    X11Screen {
        number: 0,
        root: 0x100,
        colormap: 0x20,
        white_pixel: u32::MAX,
        black_pixel: 0,
        input_masks: 0,
        width: 1280,
        height: 720,
        width_mm: 340,
        height_mm: 190,
        min_installed_maps: 1,
        max_installed_maps: 1,
        root_visual: 0x21,
        backing_stores: 0,
        save_unders: false,
        root_depth: 24,
        depths: vec![],
    }
}

fn setup_packet() -> Vec<u8> {
    encode_setup_success(
        0x0200_0000,
        0x001f_ffff,
        "KaniMock",
        &[screen()],
        &[X11PixmapFormat {
            depth: 24,
            bits_per_pixel: 32,
            scanline_pad: 32,
        }],
    )
}

#[test]
fn live_x11_worker_pumps_window_events_and_actions_into_runtime() {
    let mut input = setup_packet();
    let mut map = encode_map_notify_event(0x100, 0x2000_001, false);
    map[2..4].copy_from_slice(&1u16.to_le_bytes());
    input.extend_from_slice(&map);
    let written = Arc::new(Mutex::new(Vec::new()));
    let transport = MockX11Transport {
        input,
        written: written.clone(),
        closed: false,
    };

    let screens = vec![ScreenInfo::new("DP-1", 1280, 720, 1.0).primary()];
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens);
    host.load_str(
        r#"
        import QtQuick
        import Quickshell
        import Quickshell.X11
        ShellRoot {
            id: root
            property int added: 0
            X11Connection {
                id: conn
                display: ":1"
                onWindowAdded: root.added += 1
            }
        }
        "#,
    )
    .unwrap();
    assert!(host.runtime().runtime().diagnostics().is_empty());
    assert!(host.start_x11_live_transport(Box::new(transport), X11LiveConfig::headless()));

    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        host.poll_x11_live();
        if host.x11_backend().connected && host.x11_backend().windows.contains_key(&0x2000_001) {
            break;
        }
        assert!(Instant::now() < deadline, "live X11 snapshot never arrived");
        std::thread::sleep(Duration::from_millis(5));
    }
    let state = host.x11_backend();
    assert_eq!(state.display, "<transport>");
    let window = state.window(0x2000_001).expect("mapped event created window");
    assert!(window.mapped);
    assert_eq!(window.width, 0);
    assert_eq!(window.height, 0);
    assert_eq!(state.active_window, Some(0x2000_001));
    drop(state);
    let status = host.x11_live_status().unwrap();
    assert!(status.connected || status.reconnect_attempts == 0);
    let conn = host
        .runtime()
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            host.runtime()
                .engine()
                .object(*id)
                .and_then(|object| object.id_name.as_deref())
                == Some("conn")
        })
        .unwrap();
    assert_eq!(
        host.runtime()
            .engine()
            .get_property(conn, "connected")
            .unwrap()
            .is_truthy(),
        true
    );

    // The runtime action log reaches the X11 session thread and emits a
    // ConfigureWindow request with the expected geometry.
    {
        let mut backend = host.runtime_mut().runtime().x11_backend_mut();
        assert!(backend.configure_window(0x2000_001, 5, 6, 640, 480));
        assert!(backend
            .take_actions()
            .iter()
            .any(|action| matches!(action, X11HeadlessAction::ConfigureWindow { .. })));
        // Re-run configure so the action remains queued for the pump.
        assert!(backend.configure_window(0x2000_001, 5, 6, 640, 480));
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        host.poll_x11_live();
        let bytes = written.lock().unwrap();
        // The setup request is 12 bytes (no auth); the next request starts
        // with ConfigureWindow's opcode (12).
        if bytes.len() >= 40 && bytes[12] == OP_CONFIGURE_WINDOW {
            let request = &bytes[12..40];
            assert_eq!(u32::from_le_bytes(request[4..8].try_into().unwrap()), 0x2000_001);
            assert_eq!(
                u16::from_le_bytes(request[8..10].try_into().unwrap()),
                0x000f
            );
            assert_eq!(u32::from_le_bytes(request[12..16].try_into().unwrap()), 5);
            assert_eq!(u32::from_le_bytes(request[16..20].try_into().unwrap()), 6);
            assert_eq!(u32::from_le_bytes(request[20..24].try_into().unwrap()), 640);
            assert_eq!(u32::from_le_bytes(request[24..28].try_into().unwrap()), 480);
            break;
        }
        drop(bytes);
        assert!(Instant::now() < deadline, "ConfigureWindow action was not sent");
        std::thread::sleep(Duration::from_millis(5));
    }

    // Clean shutdown joins the background reader thread.
    host.shutdown().unwrap();
    assert!(!host.has_x11_live());
}

#[test]
fn live_x11_worker_reports_connection_failure_without_touching_display() {
    // A transport that fails the setup handshake immediately.
    let transport = MockX11Transport {
        input: Vec::new(),
        written: Arc::new(Mutex::new(Vec::new())),
        closed: false,
    };
    let mut host = HeadlessShell::new(
        RuntimeConfig::isolated(),
        vec![ScreenInfo::new("DP-1", 1280, 720, 1.0).primary()],
    );
    host.load_str(
        r#"
        import QtQuick
        import Quickshell
        import Quickshell.X11
        ShellRoot { X11Connection { display: ":99" } }
        "#,
    )
    .unwrap();
    host.start_x11_live_transport(Box::new(transport), X11LiveConfig::headless());
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        host.poll_x11_live();
        if !host.x11_backend().error.is_empty() {
            break;
        }
        assert!(Instant::now() < deadline, "no disconnected diagnostic");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!host.x11_backend().connected);
    assert!(!host.x11_backend().error.is_empty());
    host.shutdown().unwrap();
}
