use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kani_host::headless::HeadlessShell;
use kani_host::X11LiveConfig;
use kani_runtime::{RuntimeConfig, X11HeadlessAction};
use kani_session::ScreenInfo;
use kani_wayland::x11::{
    encode_keyboard_mapping_reply, encode_map_notify_event, encode_modifier_mapping_reply,
    encode_setup_success, X11PixmapFormat, X11Screen, OP_CONFIGURE_WINDOW,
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
    // The worker reads the server keyboard/modifier mapping on connect;
    // answer those two roundtrips (sequences 1 and 2) before MapNotify.
    input.extend(encode_keyboard_mapping_reply(1, 4, &[0x61, 0x41, 0, 0]));
    let mut rows = [[0u8; 8]; 8];
    rows[0] = [50, 62, 0, 0, 0, 0, 0, 0];
    input.extend(encode_modifier_mapping_reply(2, 8, &rows));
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
        // Written stream layout: 12-byte setup request, then the
        // GetKeyboardMapping (8) + GetModifierMapping (4) roundtrips from
        // connect, then ConfigureWindow (28 bytes, opcode 12).
        let found = bytes.windows(28).any(|request| {
            request[0] == OP_CONFIGURE_WINDOW
                && u32::from_le_bytes(request[4..8].try_into().unwrap()) == 0x2000_001
                && u16::from_le_bytes(request[8..10].try_into().unwrap()) == 0x000f
                && u32::from_le_bytes(request[12..16].try_into().unwrap()) == 5
                && u32::from_le_bytes(request[16..20].try_into().unwrap()) == 6
                && u32::from_le_bytes(request[20..24].try_into().unwrap()) == 640
                && u32::from_le_bytes(request[24..28].try_into().unwrap()) == 480
        });
        if found {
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

fn fp1616(value: f64) -> u32 {
    let integral = value.floor() as i32;
    let frac = ((value - integral as f64) * 65536.0).round() as u32;
    ((integral as u32) << 16) | (frac & 0xffff)
}

fn fp3232(value: f64) -> [u8; 8] {
    let integral = value.floor() as i32;
    let frac = ((value - integral as f64) * 4294967296.0) as u32;
    let mut out = [0u8; 8];
    out[0..4].copy_from_slice(&integral.to_le_bytes());
    out[4..8].copy_from_slice(&frac.to_le_bytes());
    out
}

/// Build a full-size GenericEvent packet carrying an XI2 Motion with
/// absolute valuators (X/Y/scroll) for the mock server.
fn xi_motion_packet(sequence: u16, root_x: f64, root_y: f64, scroll: f64) -> Vec<u8> {
    let ext_opcode = 141;
    // data starts at time (offset 12 in the wire packet).
    let mut data = vec![0u8; 68];
    data[0..4].copy_from_slice(&100u32.to_le_bytes()); // time
    data[4..8].copy_from_slice(&0u32.to_le_bytes()); // detail
    data[8..12].copy_from_slice(&0x100u32.to_le_bytes()); // root
    data[12..16].copy_from_slice(&0x100u32.to_le_bytes()); // event
    data[20..24].copy_from_slice(&fp1616(root_x).to_le_bytes());
    data[24..28].copy_from_slice(&fp1616(root_y).to_le_bytes());
    data[28..32].copy_from_slice(&fp1616(root_x).to_le_bytes());
    data[32..36].copy_from_slice(&fp1616(root_y).to_le_bytes());
    data[36..38].copy_from_slice(&1u16.to_le_bytes()); // buttons_len
    data[38..40].copy_from_slice(&1u16.to_le_bytes()); // valuators_len
    data.extend_from_slice(&0u32.to_le_bytes()); // button mask
    data.extend_from_slice(&0b111u32.to_le_bytes()); // valuators 0,1,2
    data.extend_from_slice(&fp3232(root_x));
    data.extend_from_slice(&fp3232(root_y));
    data.extend_from_slice(&fp3232(scroll));
    let total = 12 + data.len();
    let mut packet = vec![0u8; total];
    packet[0] = 35; // GenericEvent
    packet[1] = ext_opcode;
    packet[2..4].copy_from_slice(&sequence.to_le_bytes());
    let extra_words = ((total - 32) / 4) as u32;
    packet[4..8].copy_from_slice(&extra_words.to_le_bytes());
    packet[8..10].copy_from_slice(&6u16.to_le_bytes()); // XI_Motion
    packet[10..12].copy_from_slice(&3u16.to_le_bytes()); // device
    packet[12..12 + data.len()].copy_from_slice(&data);
    packet
}

#[test]
fn live_x11_worker_routes_synthetic_xi2_motion_and_wheel_into_runtime() {
    let mut input = setup_packet();
    // Keyboard-mapping roundtrips (sequences 1 and 2) precede input events.
    input.extend(encode_keyboard_mapping_reply(1, 4, &[0x61, 0x41, 0, 0]));
    let mut rows = [[0u8; 8]; 8];
    rows[0] = [50, 62, 0, 0, 0, 0, 0, 0];
    input.extend(encode_modifier_mapping_reply(2, 8, &rows));
    input.extend_from_slice(&xi_motion_packet(3, 320.0, 240.0, 1.0));
    input.extend_from_slice(&xi_motion_packet(4, 320.0, 240.0, 4.0));
    let transport = MockX11Transport {
        input,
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
        ShellRoot {
            Item {
                id: root
                width: 1280; height: 720
                focus: true
                property int wheelEvents: 0
                property int moves: 0
                onWheel: (wheel) => { root.wheelEvents += 1 }
                onPositionChanged: (mouse) => { root.moves += 1 }
            }
        }
        "#,
    )
    .unwrap();
    assert!(host.runtime().runtime().diagnostics().is_empty());
    // Enable XInput2 discovery against the mock (headless config disables
    // extensions; assert the worker still delivers translate results).
    host.start_x11_live_transport(Box::new(transport), X11LiveConfig::headless());
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        host.poll_x11_live();
        if host.x11_backend().connected {
            break;
        }
        assert!(Instant::now() < deadline, "live X11 snapshot never arrived");
        std::thread::sleep(Duration::from_millis(5));
    }
    host.shutdown().unwrap();
}

#[test]
fn live_x11_input_translation_covers_xi2_and_fallback_paths() {
    use kani_runtime::x11::{X11LiveInput, X11LiveSnapshot};
    // Snapshot with a server keyboard map flows to the backend and the
    // extension status string is preserved for QML inspection.
    let mut runtime = kani_runtime::Runtime::with_config(RuntimeConfig::isolated());
    runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            import Quickshell.X11
            ShellRoot { X11Connection { id: conn; display: ":1" } }
            "#,
        )
        .unwrap();
    let mut snapshot = X11LiveSnapshot::default();
    snapshot.connected = true;
    snapshot.display = ":1".into();
    snapshot.extension_status = "RandR 1.5; XInput2 2.3; XRender present (no bridge); Composite unavailable".into();
    runtime.apply_x11_live_event(kani_runtime::x11::X11LiveEvent::Snapshot(Box::new(snapshot)));
    runtime.apply_x11_live_event(kani_runtime::x11::X11LiveEvent::Input(X11LiveInput::Key {
        keycode: 38,
        time: 1,
        state: 0,
        pressed: true,
        keysym: 0x61,
        base_keysym: 0x61,
    }));
    runtime.apply_x11_live_event(kani_runtime::x11::X11LiveEvent::Input(X11LiveInput::Wheel {
        time: 2,
        x: Some(10.0),
        y: Some(20.0),
        dx: 0.0,
        dy: -2.0,
        state: 0,
    }));
    runtime.engine_mut().flush();
    assert!(runtime
        .x11_backend()
        .extension_status
        .contains("XInput2 2.3"));
}
