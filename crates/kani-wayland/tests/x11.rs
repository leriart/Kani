use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kani_wayland::x11::*;

fn sample_screen() -> X11Screen {
    X11Screen {
        number: 0,
        root: 0x100,
        colormap: 0x20,
        white_pixel: 0xffff_ffff,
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
        depths: vec![X11Depth {
            depth: 24,
            visuals: vec![X11Visual {
                id: 0x21,
                class: 4,
                bits_per_rgb: 8,
                colormap_entries: 256,
                red_mask: 0xff0000,
                green_mask: 0x00ff00,
                blue_mask: 0x0000ff,
            }],
        }],
    }
}

fn sample_setup() -> X11Setup {
    X11Setup {
        protocol_major: 11,
        protocol_minor: 0,
        release: 1_200_000,
        resource_id_base: 0x0200_0000,
        resource_id_mask: 0x001f_ffff,
        motion_buffer_size: 1_048_576,
        vendor: "KaniMock".into(),
        max_request_length: 65535,
        image_byte_order: 0,
        bitmap_format_bit_order: 0,
        bitmap_scanline_unit: 32,
        bitmap_scanline_pad: 32,
        min_keycode: 8,
        max_keycode: 255,
        screens: vec![sample_screen()],
        formats: vec![X11PixmapFormat {
            depth: 24,
            bits_per_pixel: 32,
            scanline_pad: 32,
        }],
    }
}

#[test]
fn display_parse_supports_unix_tcp_and_rejects_bogus_values() {
    let local = DisplayTarget::parse(":0").unwrap();
    assert_eq!(local.host, DisplayHost::Unix);
    assert_eq!(local.display, 0);
    assert_eq!(local.screen, 0);
    assert_eq!(local.unix_path(), PathBuf::from("/tmp/.X11-unix/X0"));
    assert_eq!(local.tcp_port(), 6000);

    let remote = DisplayTarget::parse("localhost:12.2").unwrap();
    assert_eq!(remote.host, DisplayHost::Tcp("localhost".into()));
    assert_eq!(remote.display, 12);
    assert_eq!(remote.screen, 2);
    assert_eq!(remote.tcp_port(), 6012);

    let ipv6 = DisplayTarget::parse("[::1]:3.1").unwrap();
    assert_eq!(ipv6.host, DisplayHost::Tcp("::1".into()));
    assert_eq!(ipv6.display, 3);

    for bad in ["", "0", ":abc", ":1.bad", "host:", ":99999999"] {
        assert!(DisplayTarget::parse(bad).is_err(), "accepted {bad:?}");
    }
}

#[test]
fn auth_and_setup_encoding_parsing_validate_lengths() {
    let auth = X11Auth {
        name: "MIT-MAGIC-COOKIE-1".into(),
        data: vec![1, 2, 3, 4, 5, 6, 7, 8],
    };
    let request = encode_setup_request(Some(&auth));
    assert_eq!(request[0], b'l');
    assert_eq!(u16::from_le_bytes([request[2], request[3]]), 11);
    let name_len = u16::from_le_bytes([request[6], request[7]]) as usize;
    let data_len = u16::from_le_bytes([request[8], request[9]]) as usize;
    assert_eq!(name_len, auth.name.len());
    assert_eq!(data_len, auth.data.len());
    assert_eq!(request.len() % 4, 0);

    // Binary Xauthority entry.
    let mut authority = Vec::new();
    authority.extend_from_slice(&256u16.to_be_bytes());
    authority.extend_from_slice(&4u16.to_be_bytes());
    authority.extend_from_slice(b"host");
    authority.extend_from_slice(&1u16.to_be_bytes());
    authority.extend_from_slice(b"0");
    authority.extend_from_slice(&(auth.name.len() as u16).to_be_bytes());
    authority.extend_from_slice(auth.name.as_bytes());
    authority.extend_from_slice(&(auth.data.len() as u16).to_be_bytes());
    authority.extend_from_slice(&auth.data);
    let entries = parse_xauthority(&authority).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].display, "0");
    assert_eq!(entries[0].name, "MIT-MAGIC-COOKIE-1");
    assert_eq!(entries[0].data, auth.data);
    assert!(parse_xauthority(&authority[..authority.len() - 2]).is_err());

    // Setup success builder round-trips through the real parser.
    let screen = sample_screen();
    let packet = encode_setup_success(
        0x0200_0000,
        0x001f_ffff,
        "KaniMock",
        &[screen],
        &[X11PixmapFormat {
            depth: 24,
            bits_per_pixel: 32,
            scanline_pad: 32,
        }],
    );
    let setup = parse_setup_reply(&packet).unwrap();
    assert_eq!(setup.protocol_major, 11);
    assert_eq!(setup.release, 1_200_000);
    assert_eq!(setup.resource_id_base, 0x0200_0000);
    assert_eq!(setup.resource_id_mask, 0x001f_ffff);
    assert_eq!(setup.vendor, "KaniMock");
    assert_eq!(setup.screens.len(), 1);
    assert_eq!(setup.screens[0].root, 0x100);
    assert_eq!(setup.screens[0].width, 1280);
    assert_eq!(setup.screens[0].depths[0].visuals[0].red_mask, 0xff0000);
    assert_eq!(setup.formats[0].bits_per_pixel, 32);

    let failed = encode_setup_failed(0, "no matching authority");
    match parse_setup_reply(&failed) {
        Err(X11Error::SetupFailed(reason)) => assert!(reason.contains("no matching authority")),
        other => panic!("unexpected setup result: {other:?}"),
    }
    // Truncated setup is rejected.
    assert!(parse_setup_reply(&packet[..packet.len() - 2]).is_err());
}

#[test]
fn core_request_encoders_validate_masks_and_write_expected_headers() {
    let create = CreateWindow {
        parent: 0x100,
        window: 0x0200_0001,
        depth: 0,
        x: -4,
        y: 8,
        width: 320,
        height: 40,
        border_width: 0,
        class: WindowClass::InputOutput.as_u16(),
        visual: 0,
        value_mask: CW_BACK_PIXEL | CW_EVENT_MASK,
        values: vec![0, EVENT_MASK_SHELL_WINDOW],
    };
    let bytes = create.encode().unwrap();
    assert_eq!(bytes[0], OP_CREATE_WINDOW);
    assert_eq!(
        u16::from_le_bytes([bytes[2], bytes[3]]) as usize * 4,
        bytes.len()
    );
    assert_eq!(
        u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
        0x0200_0001
    );
    assert_eq!(i16::from_le_bytes(bytes[12..14].try_into().unwrap()), -4);

    let bad = CreateWindow {
        values: vec![0],
        ..create.clone()
    };
    assert!(bad.encode().is_err());

    let configure = ConfigureWindow::geometry(7, 10, -2, 640, 480);
    let bytes = configure.encode().unwrap();
    assert_eq!(bytes[0], OP_CONFIGURE_WINDOW);
    assert_eq!(
        u16::from_le_bytes(bytes[8..10].try_into().unwrap()),
        CONFIG_X | CONFIG_Y | CONFIG_WIDTH | CONFIG_HEIGHT
    );
    assert_eq!(u16::from_le_bytes(bytes[12..14].try_into().unwrap()), 10);
    assert_eq!(
        u16::from_le_bytes(bytes[16..18].try_into().unwrap()),
        0xfffe
    );

    let map = SimpleRequest {
        opcode: OP_MAP_WINDOW,
        window: 5,
    }
    .encode()
    .unwrap();
    assert_eq!(map, vec![8, 0, 2, 0, 5, 0, 0, 0]);
    let intern = InternAtom {
        name: "ABC".into(),
        only_if_exists: false,
    }
    .encode()
    .unwrap();
    assert_eq!(intern[0], OP_INTERN_ATOM);
    assert_eq!(intern.len(), 12);
    assert_eq!(&intern[8..11], b"ABC");
    let get_prop = GetProperty {
        window: 1,
        property: 2,
        type_: 0,
        delete: false,
        long_offset: 0,
        long_length: 1024,
    }
    .encode()
    .unwrap();
    assert_eq!(u16::from_le_bytes([get_prop[2], get_prop[3]]), 6);
    assert_eq!(
        u32::from_le_bytes(get_prop[20..24].try_into().unwrap()),
        1024
    );

    let change = ChangeProperty::string(1, 2, 3, PropertyMode::Replace, "hi")
        .encode()
        .unwrap();
    assert_eq!(change[0], OP_CHANGE_PROPERTY);
    assert_eq!(change[16], 8);
    assert_eq!(u32::from_le_bytes(change[20..24].try_into().unwrap()), 2);
    assert_eq!(&change[24..26], b"hi");
    let bad_prop = ChangeProperty {
        window: 1,
        property: 2,
        type_: 3,
        format: 16,
        mode: PropertyMode::Replace,
        data: vec![1, 2, 3],
    };
    assert!(bad_prop.encode().is_err());

    let send = SendEvent {
        destination: 0x100,
        event_mask: 0x0008_0000,
        propagate: false,
        event: [0u8; 32],
    }
    .encode()
    .unwrap();
    assert_eq!(send.len(), 44);
    assert_eq!(u16::from_le_bytes([send[2], send[3]]), 11);
    assert_eq!(send[0], OP_SEND_EVENT);
}

#[test]
fn event_and_error_packets_decode_roundtrip_and_reject_malformed() {
    let configure =
        event_packet_with_sequence(encode_configure_notify_event(0x100, 42, -3, 4, 800, 41), 7);
    match decode_packet(&configure).unwrap() {
        X11Packet::Event {
            sequence, event, ..
        } => {
            assert_eq!(sequence, 7);
            match event {
                X11Event::ConfigureNotify {
                    window,
                    x,
                    y,
                    width,
                    height,
                    ..
                } => {
                    assert_eq!(window, 42);
                    assert_eq!((x, y, width, height), (-3, 4, 800, 41));
                }
                other => panic!("unexpected event {other:?}"),
            }
        }
        other => panic!("unexpected packet {other:?}"),
    }

    let map = event_packet_with_sequence(encode_map_notify_event(42, 42, true), 1);
    assert!(matches!(
        decode_packet(&map).unwrap(),
        X11Packet::Event {
            event: X11Event::MapNotify {
                window: 42,
                override_redirect: true,
                ..
            },
            ..
        }
    ));
    let unmap = event_packet_with_sequence(encode_unmap_notify_event(42, 42, false), 2);
    assert!(matches!(
        decode_packet(&unmap).unwrap(),
        X11Packet::Event {
            event: X11Event::UnmapNotify {
                window: 42,
                from_configure: false,
                ..
            },
            ..
        }
    ));
    let destroy = event_packet_with_sequence(encode_destroy_notify_event(42, 42), 3);
    assert!(matches!(
        decode_packet(&destroy).unwrap(),
        X11Packet::Event {
            event: X11Event::DestroyNotify { window: 42, .. },
            ..
        }
    ));
    let property = event_packet_with_sequence(encode_property_notify_event(42, 99, 123, true), 4);
    match decode_packet(&property).unwrap() {
        X11Packet::Event {
            event:
                X11Event::PropertyNotify {
                    window,
                    atom,
                    time,
                    state,
                },
            ..
        } => {
            assert_eq!((window, atom, time), (42, 99, 123));
            assert_eq!(state, PropertyState::Delete);
        }
        other => panic!("unexpected {other:?}"),
    }
    let expose = event_packet_with_sequence(encode_expose_event(42, 1, 2, 3, 4, 5), 5);
    assert!(matches!(
        decode_packet(&expose).unwrap(),
        X11Packet::Event {
            event: X11Event::Expose {
                window: 42,
                count: 5,
                ..
            },
            ..
        }
    ));
    let message =
        event_packet_with_sequence(encode_client_message_longs(42, 77, [1, 2, 3, 4, 5]), 6);
    match decode_packet(&message).unwrap() {
        X11Packet::Event { event, .. } => {
            let cm = event.as_client_message().unwrap();
            assert_eq!(cm.window, 42);
            assert_eq!(cm.message_type, 77);
            assert_eq!(cm.format, 32);
            assert_eq!([cm.long(0), cm.long(1), cm.long(4)], [1, 2, 5]);
        }
        other => panic!("unexpected {other:?}"),
    }
    let key = event_packet_with_sequence(
        encode_key_event(true, 38, 10, 0x100, 42, 5, 6, 7, 8, 0x10),
        7,
    );
    match decode_packet(&key).unwrap() {
        X11Packet::Event {
            event:
                X11Event::KeyPress {
                    keycode,
                    event,
                    state,
                    time,
                    ..
                },
            ..
        } => {
            assert_eq!((keycode, event, state, time), (38, 42, 0x10, 10));
        }
        other => panic!("unexpected {other:?}"),
    }

    let error = encode_error_packet(3, 9, 0x0200_0001, OP_GET_GEOMETRY, 0);
    match decode_packet(&error).unwrap() {
        X11Packet::Error { sequence, error } => {
            assert_eq!(sequence, 9);
            assert_eq!(error.code, 3);
            assert_eq!(error.name(), "BadWindow");
            assert_eq!(error.resource_id, 0x0200_0001);
        }
        other => panic!("unexpected {other:?}"),
    }
    // Event packets have no length field: bytes 2..4 are the sequence and
    // must not be interpreted as a body length.
    assert!(decode_packet(&configure[..31]).is_err());
    let mut bad_reply = encode_intern_atom_reply(1, 100);
    bad_reply[4..8].copy_from_slice(&3u32.to_le_bytes());
    assert!(decode_packet(&bad_reply).is_err());

    let reply = encode_get_property_reply(11, 12, 8, 0, b"hello");
    match decode_packet(&reply).unwrap() {
        X11Packet::Reply { sequence, data } => {
            assert_eq!(sequence, 11);
            let parsed = parse_get_property_reply(&data).unwrap();
            assert_eq!(parsed.type_, 12);
            assert_eq!(parsed.format, 8);
            assert_eq!(parsed.value, b"hello");
        }
        other => panic!("unexpected {other:?}"),
    }
    let atom_reply = encode_get_atom_name_reply(4, "WM_NAME");
    let parsed = parse_get_atom_name_reply(&atom_reply).unwrap();
    assert_eq!(parsed.name, "WM_NAME");
    let geom = parse_geometry_reply(&encode_geometry_reply(
        3,
        GeometryReply {
            depth: 24,
            root: 0x100,
            x: 1,
            y: 2,
            width: 3,
            height: 4,
            border_width: 0,
        },
    ))
    .unwrap();
    assert_eq!((geom.root, geom.x, geom.width), (0x100, 1, 3));
}

// ---------------------------------------------------------------------------
// Private Unix-socket mock X11 server
// ---------------------------------------------------------------------------

#[derive(Default)]
struct ServerLog {
    setup_requests: Vec<Vec<u8>>,
    opcodes: Vec<u8>,
    properties: BTreeMap<(Window, Atom), (Atom, u8, Vec<u8>)>,
    geometry: BTreeMap<Window, X11Geometry>,
    atoms: BTreeMap<String, Atom>,
    atom_names: BTreeMap<Atom, String>,
    next_atom: Atom,
    sent_events: Vec<[u8; 32]>,
    seq: u16,
}

impl ServerLog {
    fn new() -> Self {
        Self {
            next_atom: 100,
            ..Self::default()
        }
    }

    fn atom_for(&mut self, name: &str) -> Atom {
        if let Some(atom) = self.atoms.get(name) {
            return *atom;
        }
        let atom = self.next_atom;
        self.next_atom += 1;
        self.atoms.insert(name.to_string(), atom);
        self.atom_names.insert(atom, name.to_string());
        atom
    }
}

struct MockServer {
    path: PathBuf,
    log: Arc<Mutex<ServerLog>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockServer {
    fn start(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "kani-x11-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("x11.sock");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let log = Arc::new(Mutex::new(ServerLog::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let log_thread = log.clone();
        let stop_thread = stop.clone();
        let handle = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break Some(stream),
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                        if stop_thread.load(Ordering::SeqCst) || Instant::now() >= deadline {
                            break None;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break None,
                }
            };
            let Some(mut stream) = stream.take() else {
                return;
            };
            stream
                .set_read_timeout(Some(Duration::from_millis(100)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            if serve_connection(&mut stream, &log_thread, &stop_thread).is_err() {
                return;
            }
            drop(stream);
            let _ = std::fs::remove_dir_all(&dir);
        });
        Self {
            path,
            log,
            stop,
            handle: Some(handle),
        }
    }

    fn connect(&self) -> UnixStream {
        // Give the listener thread a moment to start accepting.
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match UnixStream::connect(&self.path) {
                Ok(stream) => {
                    stream
                        .set_read_timeout(Some(Duration::from_secs(2)))
                        .unwrap();
                    stream
                        .set_write_timeout(Some(Duration::from_secs(2)))
                        .unwrap();
                    return stream;
                }
                Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(2)),
                Err(err) => panic!("mock server connect failed: {err}"),
            }
        }
    }

    fn finish(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        let _ = std::fs::remove_dir_all(self.path.parent().unwrap());
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        let _ = std::fs::remove_dir_all(self.path.parent().unwrap());
    }
}

fn read_exact_retry(
    stream: &mut UnixStream,
    buf: &mut [u8],
    stop: &AtomicBool,
) -> io::Result<bool> {
    let mut filled = 0;
    while filled < buf.len() {
        match stream.read(&mut buf[filled..]) {
            Ok(0) => return Ok(false),
            Ok(n) => filled += n,
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                if stop.load(Ordering::SeqCst) {
                    return Ok(false);
                }
                continue;
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(true)
}

fn send_packet(stream: &mut UnixStream, bytes: &[u8]) -> io::Result<()> {
    stream.write_all(bytes)?;
    stream.flush()
}

fn serve_connection(
    stream: &mut UnixStream,
    log: &Arc<Mutex<ServerLog>>,
    stop: &AtomicBool,
) -> io::Result<()> {
    let mut header = [0u8; 12];
    if !read_exact_retry(stream, &mut header, stop)? {
        return Ok(());
    }
    let name_len = u16::from_le_bytes([header[6], header[7]]) as usize;
    let data_len = u16::from_le_bytes([header[8], header[9]]) as usize;
    let pad = |n: usize| (4 - n % 4) % 4;
    let rest_len = pad(name_len) + data_len + pad(data_len);
    let mut rest = vec![0u8; rest_len];
    if rest_len > 0 && !read_exact_retry(stream, &mut rest, stop)? {
        return Ok(());
    }
    let mut setup_request = header.to_vec();
    setup_request.extend_from_slice(&rest);
    {
        let mut state = log.lock().unwrap();
        state.setup_requests.push(setup_request);
    }
    let screen = sample_screen();
    let setup = encode_setup_success(
        0x0210_0000,
        0x001f_ffff,
        "KaniMock",
        &[screen],
        &[X11PixmapFormat {
            depth: 24,
            bits_per_pixel: 32,
            scanline_pad: 32,
        }],
    );
    send_packet(stream, &setup)?;

    loop {
        let mut header = [0u8; 4];
        if !read_exact_retry(stream, &mut header, stop)? {
            break;
        }
        let len_words = u16::from_le_bytes([header[2], header[3]]) as usize;
        if len_words == 0 {
            break;
        }
        let total = len_words * 4;
        if total < 4 || total > 1_048_576 {
            break;
        }
        let mut request = vec![0u8; total];
        request[..4].copy_from_slice(&header);
        if !read_exact_retry(stream, &mut request[4..], stop)? {
            break;
        }
        let seq = {
            let mut state = log.lock().unwrap();
            state.seq = state.seq.wrapping_add(1);
            state.opcodes.push(request[0]);
            state.seq
        };
        handle_request(&request, seq, stream, log)?;
    }
    Ok(())
}

fn send_event(
    stream: &mut UnixStream,
    log: &Arc<Mutex<ServerLog>>,
    seq: u16,
    event: [u8; 32],
) -> io::Result<()> {
    let packet = event_packet_with_sequence(event, seq);
    {
        let mut state = log.lock().unwrap();
        state.sent_events.push(packet);
    }
    send_packet(stream, &packet)
}

fn send_error(
    stream: &mut UnixStream,
    seq: u16,
    code: u8,
    resource: u32,
    major: u8,
) -> io::Result<()> {
    let packet = encode_error_packet(code, seq, resource, major, 0);
    send_packet(stream, &packet)
}

fn handle_request(
    request: &[u8],
    seq: u16,
    stream: &mut UnixStream,
    log: &Arc<Mutex<ServerLog>>,
) -> io::Result<()> {
    let opcode = request[0];
    match opcode {
        OP_CREATE_WINDOW => {
            let mut state = log.lock().unwrap();
            let window = u32::from_le_bytes(request[4..8].try_into().unwrap());
            let x = i16::from_le_bytes(request[12..14].try_into().unwrap());
            let y = i16::from_le_bytes(request[14..16].try_into().unwrap());
            let width = u16::from_le_bytes(request[16..18].try_into().unwrap());
            let height = u16::from_le_bytes(request[18..20].try_into().unwrap());
            let border_width = u16::from_le_bytes(request[20..22].try_into().unwrap());
            state.geometry.insert(
                window,
                X11Geometry {
                    x,
                    y,
                    width,
                    height,
                    border_width,
                },
            );
        }
        OP_CHANGE_WINDOW_ATTRIBUTES => {}
        OP_MAP_WINDOW => {
            let window = u32::from_le_bytes(request[4..8].try_into().unwrap());
            send_event(
                stream,
                log,
                seq,
                encode_map_notify_event(window, window, false),
            )?;
            send_event(
                stream,
                log,
                seq,
                encode_expose_event(window, 0, 0, 1280, 32, 0),
            )?;
        }
        OP_UNMAP_WINDOW => {
            let window = u32::from_le_bytes(request[4..8].try_into().unwrap());
            send_event(
                stream,
                log,
                seq,
                encode_unmap_notify_event(window, window, false),
            )?;
        }
        OP_DESTROY_WINDOW => {
            let window = u32::from_le_bytes(request[4..8].try_into().unwrap());
            {
                let mut state = log.lock().unwrap();
                state.geometry.remove(&window);
                state.properties.retain(|(w, _), _| *w != window);
            }
            send_event(
                stream,
                log,
                seq,
                encode_destroy_notify_event(window, window),
            )?;
        }
        OP_CONFIGURE_WINDOW => {
            let window = u32::from_le_bytes(request[4..8].try_into().unwrap());
            let mask = u16::from_le_bytes(request[8..10].try_into().unwrap());
            let mut values = Vec::new();
            let mut offset = 12;
            for bit in 0..7u16 {
                if mask & (1 << bit) != 0 {
                    values.push(u32::from_le_bytes(
                        request[offset..offset + 4].try_into().unwrap(),
                    ));
                    offset += 4;
                }
            }
            let mut state = log.lock().unwrap();
            let geom = state.geometry.entry(window).or_insert_with(|| X11Geometry {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
                border_width: 0,
            });
            let mut idx = 0;
            if mask & CONFIG_X != 0 {
                geom.x = values[idx] as u16 as i16;
                idx += 1;
            }
            if mask & CONFIG_Y != 0 {
                geom.y = values[idx] as u16 as i16;
                idx += 1;
            }
            if mask & CONFIG_WIDTH != 0 {
                geom.width = values[idx] as u16;
                idx += 1;
            }
            if mask & CONFIG_HEIGHT != 0 {
                geom.height = values[idx] as u16;
                idx += 1;
            }
            if mask & CONFIG_BORDER_WIDTH != 0 {
                geom.border_width = values[idx] as u16;
            }
            let geom = *geom;
            drop(state);
            send_event(
                stream,
                log,
                seq,
                encode_configure_notify_event(
                    window,
                    window,
                    geom.x,
                    geom.y,
                    geom.width,
                    geom.height,
                ),
            )?;
        }
        OP_GET_GEOMETRY => {
            let drawable = u32::from_le_bytes(request[4..8].try_into().unwrap());
            let geom = { log.lock().unwrap().geometry.get(&drawable).copied() };
            match geom {
                Some(geom) => {
                    let reply = encode_geometry_reply(
                        seq,
                        GeometryReply {
                            depth: 24,
                            root: 0x100,
                            x: geom.x,
                            y: geom.y,
                            width: geom.width,
                            height: geom.height,
                            border_width: geom.border_width,
                        },
                    );
                    send_packet(stream, &reply)?;
                }
                None => send_error(stream, seq, 3, drawable, opcode)?,
            }
        }
        OP_INTERN_ATOM => {
            let name_len = u16::from_le_bytes([request[4], request[5]]) as usize;
            let name = String::from_utf8_lossy(&request[8..8 + name_len]).into_owned();
            let atom = log.lock().unwrap().atom_for(&name);
            send_packet(stream, &encode_intern_atom_reply(seq, atom))?;
        }
        OP_GET_ATOM_NAME => {
            let atom = u32::from_le_bytes(request[4..8].try_into().unwrap());
            let name = { log.lock().unwrap().atom_names.get(&atom).cloned() };
            match name {
                Some(name) => send_packet(stream, &encode_get_atom_name_reply(seq, &name))?,
                None => send_error(stream, seq, 5, atom, opcode)?,
            }
        }
        OP_CHANGE_PROPERTY => {
            let mode = request[1];
            let window = u32::from_le_bytes(request[4..8].try_into().unwrap());
            let property = u32::from_le_bytes(request[8..12].try_into().unwrap());
            let type_ = u32::from_le_bytes(request[12..16].try_into().unwrap());
            let format = request[16];
            let data_len = u32::from_le_bytes(request[20..24].try_into().unwrap()) as usize;
            let byte_len = data_len * (format as usize / 8);
            let data = request[24..24 + byte_len].to_vec();
            {
                let mut state = log.lock().unwrap();
                let entry = state
                    .properties
                    .entry((window, property))
                    .or_insert_with(|| (type_, format, Vec::new()));
                entry.0 = type_;
                entry.1 = format;
                match mode {
                    0 => entry.2 = data,
                    1 => {
                        let mut merged = data;
                        merged.extend_from_slice(&entry.2);
                        entry.2 = merged;
                    }
                    _ => entry.2.extend_from_slice(&data),
                }
            }
            let atom_name = log.lock().unwrap().atom_names.get(&property).cloned();
            let _ = atom_name;
            send_event(
                stream,
                log,
                seq,
                encode_property_notify_event(window, property, 0, false),
            )?;
        }
        OP_GET_PROPERTY => {
            let window = u32::from_le_bytes(request[4..8].try_into().unwrap());
            let property = u32::from_le_bytes(request[8..12].try_into().unwrap());
            let entry = {
                log.lock()
                    .unwrap()
                    .properties
                    .get(&(window, property))
                    .cloned()
            };
            let reply = match entry {
                Some((type_, format, data)) => {
                    encode_get_property_reply(seq, type_, format, 0, &data)
                }
                None => encode_get_property_reply(seq, 0, 0, 0, &[]),
            };
            send_packet(stream, &reply)?;
        }
        OP_SEND_EVENT => {
            // Store the 32-byte event payload for assertions.
            let event: [u8; 32] = request[12..44].try_into().unwrap();
            log.lock().unwrap().sent_events.push(event);
        }
        OP_GET_INPUT_FOCUS => {
            send_packet(stream, &encode_reply_packet(seq, &[0u8; 24]))?;
        }
        OP_SET_SELECTION_OWNER => {}
        OP_GET_SELECTION_OWNER => {
            send_packet(stream, &encode_reply_packet(seq, &[0u8; 24]))?;
        }
        _ => send_error(stream, seq, 1, 0, opcode)?,
    }
    let _ = &request;
    Ok(())
}

#[test]
fn mock_server_handshake_create_map_configure_property_events_error() {
    let server = MockServer::start("session");
    let stream = server.connect();
    let mut session =
        X11Session::from_transport(Box::new(stream), ClientConfig::headless()).unwrap();
    let connected = session.take_events();
    assert_eq!(connected, vec![X11SessionEvent::Connected]);
    assert!(session.is_connected());
    assert_eq!(session.state().root_window(), Some(0x100));
    assert_eq!(session.state().outputs.len(), 1);
    assert_eq!(session.state().outputs[0].geometry.width, 1280);
    assert_eq!(session.state().outputs[0].geometry.height, 720);
    let setup = session.client().unwrap().setup();
    assert_eq!(setup.resource_id_base, 0x0210_0000);
    assert_eq!(setup.resource_id_mask, 0x001f_ffff);
    assert_eq!(setup.vendor, "KaniMock");
    assert_eq!(setup.formats.len(), 1);
    assert_eq!(setup.screens[0].root, 0x100);

    // The setup request carried no auth (headless config).
    {
        let log = server.log.lock().unwrap();
        assert_eq!(log.setup_requests.len(), 1);
        assert_eq!(log.setup_requests[0][0], b'l');
        assert_eq!(
            u16::from_le_bytes([log.setup_requests[0][6], log.setup_requests[0][7]]),
            0
        );
    }

    let spec = X11WindowSpec::panel(1280, 32)
        .with_position(0, 0)
        .with_title("Kani Panel")
        .with_class("kani", "KaniPanel");
    let window = session.create_window(&spec).unwrap();
    let events = session.take_events();
    assert!(events.contains(&X11SessionEvent::WindowCreated { window }));
    assert!(events.contains(&X11SessionEvent::WindowTitleChanged {
        window,
        title: "Kani Panel".into()
    }));
    assert!(events.contains(&X11SessionEvent::WindowClassChanged {
        window,
        instance_name: "kani".into(),
        class_name: "KaniPanel".into(),
    }));
    let state_window = session.state().window(window).unwrap();
    assert_eq!(state_window.geometry.width, 1280);
    assert_eq!(state_window.geometry.height, 32);
    assert_eq!(state_window.title, "Kani Panel");
    assert_eq!(state_window.class_name, "KaniPanel");
    assert_eq!(state_window.window_type, WindowType::Dock);
    assert!(!state_window.mapped);

    session.map_window(window).unwrap();
    let events = session.take_events();
    assert!(events.contains(&X11SessionEvent::WindowMapped { window }));
    assert!(session.state().window(window).unwrap().mapped);
    // Server sent MapNotify + Expose; poll drains them without errors.
    let polled = session.poll_events(Duration::from_millis(200)).unwrap();
    assert!(
        polled.iter().any(|event| matches!(
            event,
            X11SessionEvent::Exposed { window: w, width: 1280, height: 32, .. } if *w == window
        )),
        "{polled:?}"
    );

    session.configure_window(window, 0, 24, 1280, 40).unwrap();
    // ConfigureNotify confirms the same geometry (no duplicate event) and
    // server geometry is updated.
    let _ = session.poll_events(Duration::from_millis(100)).unwrap();
    let geom = session.get_geometry(window).unwrap();
    assert_eq!(geom.width, 1280);
    assert_eq!(geom.height, 40);
    assert_eq!(geom.y, 24);
    assert_eq!(session.state().window(window).unwrap().geometry.height, 40);

    // External property change arrives as PropertyNotify, the session queues
    // GetProperty and applies the title.
    let net_wm_name = session.intern_atom("_NET_WM_NAME", false).unwrap();
    let utf8 = session.intern_atom("UTF8_STRING", false).unwrap();
    {
        let client = session.client_mut().unwrap();
        let req = ChangeProperty::string(
            window,
            net_wm_name,
            utf8,
            PropertyMode::Replace,
            "External Title",
        );
        client.change_property(&req).unwrap();
    }
    let events = session.poll_events(Duration::from_millis(500)).unwrap();
    assert!(
        events.iter().any(|event| matches!(
            event,
            X11SessionEvent::WindowTitleChanged { window: w, title } if *w == window && title == "External Title"
        )),
        "expected title update, got {events:?}"
    );
    assert_eq!(
        session.state().window(window).unwrap().title,
        "External Title"
    );

    // EWMH root property tracking via injected GetProperty result and action.
    let client_list_atom = session.intern_atom("_NET_CLIENT_LIST", false).unwrap();
    let root = session.state().root_window().unwrap();
    let mut list_value = window.to_le_bytes().to_vec();
    list_value.extend_from_slice(&(window + 1).to_le_bytes());
    let reply = PropertyReply {
        type_: session.intern_atom("WINDOW", false).unwrap(),
        format: 32,
        bytes_after: 0,
        value: list_value,
    };
    let events = session
        .state_mut()
        .apply_property_reply(root, client_list_atom, &reply);
    assert!(events.iter().any(|event| matches!(
        event,
        X11SessionEvent::ClientListChanged { windows } if windows == &vec![window, window + 1]
    )));

    // BadWindow error packet surfaces as ServerError.
    match session.get_geometry(0xdead_beef) {
        Err(X11Error::ServerError(error)) => {
            assert_eq!(error.code, 3);
            assert_eq!(error.name(), "BadWindow");
            assert_eq!(error.major_opcode, OP_GET_GEOMETRY);
        }
        other => panic!("expected BadWindow error, got {other:?}"),
    }
    // The connection is still usable after a protocol error.
    assert_eq!(session.get_geometry(root).is_ok(), false); // root not in server geometry map
    assert!(session.get_geometry(window).is_ok());

    session.destroy_window(window).unwrap();
    let events = session.take_events();
    assert!(events.contains(&X11SessionEvent::WindowDestroyed { window }));
    assert!(session.state().window(window).is_none());
    let _ = session.poll_events(Duration::from_millis(100)).unwrap();
    drop(session);
    server.finish();
}

#[test]
fn session_reconnect_with_injected_transport_resets_connection_state() {
    let server1 = MockServer::start("reconnect1");
    let stream1 = server1.connect();
    let mut session =
        X11Session::from_transport(Box::new(stream1), ClientConfig::headless()).unwrap();
    let _ = session.take_events();
    let window = session
        .create_window(&X11WindowSpec::new(400, 300))
        .unwrap();
    session.map_window(window).unwrap();
    assert!(session.state().window(window).unwrap().mapped);

    // Simulate connection loss and explicitly mark disconnected.
    session.disconnect();
    let events = session.take_events();
    assert!(events.contains(&X11SessionEvent::Disconnected));
    assert!(!session.is_connected());
    let generation = session.state().generation;

    let server2 = MockServer::start("reconnect2");
    let stream2 = server2.connect();
    session
        .reconnect_with_transport(Box::new(stream2), ClientConfig::headless())
        .unwrap();
    let events = session.take_events();
    assert!(events.contains(&X11SessionEvent::Reconnected));
    assert!(session.is_connected());
    assert_eq!(session.state().reconnect_count, 1);
    assert_eq!(session.state().generation, generation + 1);
    assert!(session.state().windows.is_empty());
    let new_window = session
        .create_window(&X11WindowSpec::new(200, 100))
        .unwrap();
    assert!(session.state().window(new_window).is_some());
    assert!(!session.state().window(new_window).unwrap().mapped);
    session.map_window(new_window).unwrap();
    assert!(session.state().window(new_window).unwrap().mapped);
    drop(session);
    server1.finish();
    server2.finish();
}

#[test]
fn state_machine_window_lifecycle_ewmh_workspace_and_input() {
    let setup = sample_setup();
    let mut state = X11State::new();
    state.apply_setup(&setup);
    assert_eq!(state.phase, ConnectionPhase::Connected);
    assert_eq!(state.root_window(), Some(0x100));
    assert_eq!(state.outputs.len(), 1);
    assert!(state.outputs[0].primary);
    assert_eq!(state.generation, 1);

    // Populate the atom cache with standard atoms and enable EWMH.
    for (index, name) in STANDARD_ATOMS.iter().enumerate() {
        state.record_atom(*name, 1000 + index as u32);
    }
    state.initialize_ewmh();
    assert!(state.ewmh_enabled);
    assert!(state.atom_id("_NET_ACTIVE_WINDOW").is_some());
    let actions = state.drain_actions();
    assert!(actions.iter().any(|action| matches!(
        action,
        X11Action::ChangeProperty(req) if req.window == 0x100 && req.property == state.atom_id("_NET_CLIENT_LIST").unwrap()
    )));
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, X11Action::GetProperty(_)))
    );

    let spec = X11WindowSpec::new(800, 600).with_title("Terminal");
    let events = state.create_local_window(0x0200_0001, &spec, 0x100);
    assert!(events.contains(&X11SessionEvent::WindowCreated {
        window: 0x0200_0001
    }));
    assert!(!state.window(0x0200_0001).unwrap().mapped);
    let _ = state.drain_actions();

    // MapNotify drives mapping, workspace assignment, client list and focus.
    let map = event_packet_with_sequence(encode_map_notify_event(0x100, 0x0200_0001, false), 1);
    let event = match decode_packet(&map).unwrap() {
        X11Packet::Event { event, .. } => event,
        other => panic!("unexpected {other:?}"),
    };
    let events = state.handle_event(&event);
    assert!(events.contains(&X11SessionEvent::WindowMapped {
        window: 0x0200_0001
    }));
    assert!(events.contains(&X11SessionEvent::ClientListChanged {
        windows: vec![0x0200_0001]
    }));
    assert!(events.contains(&X11SessionEvent::ActiveWindowChanged {
        window: Some(0x0200_0001)
    }));
    assert!(events.contains(&X11SessionEvent::WindowWorkspaceChanged {
        window: 0x0200_0001,
        workspace: Some(0)
    }));
    assert_eq!(state.client_list, vec![0x0200_0001]);
    assert_eq!(state.active_window, Some(0x0200_0001));
    assert_eq!(state.window(0x0200_0001).unwrap().workspace, Some(0));
    assert_eq!(state.windows_on_workspace(0).len(), 1);
    let actions = state.drain_actions();
    assert!(actions.iter().any(|action| matches!(
        action,
        X11Action::ChangeProperty(req) if req.property == state.atom_id("_NET_ACTIVE_WINDOW").unwrap()
    )));

    // ConfigureNotify updates geometry.
    let configure = event_packet_with_sequence(
        encode_configure_notify_event(0x100, 0x0200_0001, 10, 20, 1024, 64),
        2,
    );
    let event = match decode_packet(&configure).unwrap() {
        X11Packet::Event { event, .. } => event,
        other => panic!("unexpected {other:?}"),
    };
    let events = state.handle_event(&event);
    assert!(events.iter().any(|event| matches!(
        event,
        X11SessionEvent::WindowConfigured { window: 0x0200_0001, geometry }
            if geometry.width == 1024 && geometry.height == 64 && geometry.x == 10 && geometry.y == 20
    )));

    // PropertyNotify queues GetProperty; applying replies updates tracked fields.
    let title_atom = state.atom_id("_NET_WM_NAME").unwrap();
    let events = state.apply_property_value(
        0x0200_0001,
        title_atom,
        state.atom_id("UTF8_STRING").unwrap(),
        8,
        b"Browser",
    );
    assert!(events.contains(&X11SessionEvent::WindowTitleChanged {
        window: 0x0200_0001,
        title: "Browser".into()
    }));
    let class_events = state.apply_property_value(
        0x0200_0001,
        state.atom_id("WM_CLASS").unwrap(),
        state.atom_id("STRING").unwrap(),
        8,
        b"firefox\0Firefox\0",
    );
    assert!(class_events.contains(&X11SessionEvent::WindowClassChanged {
        window: 0x0200_0001,
        instance_name: "firefox".into(),
        class_name: "Firefox".into()
    }));
    let type_atom = state.atom_id("_NET_WM_WINDOW_TYPE_DIALOG").unwrap();
    let type_events = state.apply_property_value(
        0x0200_0001,
        state.atom_id("_NET_WM_WINDOW_TYPE").unwrap(),
        state.atom_id("ATOM").unwrap(),
        32,
        &type_atom.to_le_bytes(),
    );
    assert!(type_events.contains(&X11SessionEvent::WindowTypeChanged {
        window: 0x0200_0001,
        window_type: WindowType::Dialog
    }));
    let workspace_atom = state.atom_id("_NET_WM_DESKTOP").unwrap();
    let ws_events = state.apply_property_value(
        0x0200_0001,
        workspace_atom,
        state.atom_id("CARDINAL").unwrap(),
        32,
        &2u32.to_le_bytes(),
    );
    assert!(
        ws_events.contains(&X11SessionEvent::WindowWorkspaceChanged {
            window: 0x0200_0001,
            workspace: Some(2)
        })
    );
    let prop = event_packet_with_sequence(
        encode_property_notify_event(0x0200_0001, title_atom, 1, false),
        3,
    );
    let event = match decode_packet(&prop).unwrap() {
        X11Packet::Event { event, .. } => event,
        other => panic!("unexpected {other:?}"),
    };
    let events = state.handle_event(&event);
    assert!(events.iter().any(|event| matches!(
        event,
        X11SessionEvent::WindowPropertyChanged { window: 0x0200_0001, atom, deleted: false }
            if *atom == title_atom
    )));
    assert!(state.drain_actions().iter().any(|action| matches!(
        action,
        X11Action::GetProperty(req) if req.window == 0x0200_0001
    )));

    // EWMH ClientMessages: activation, workspace switch, close request.
    let active_atom = state.atom_id("_NET_ACTIVE_WINDOW").unwrap();
    let cm = event_packet_with_sequence(
        encode_client_message_longs(0x0200_0001, active_atom, [1, 0, 0, 0, 0]),
        4,
    );
    let event = match decode_packet(&cm).unwrap() {
        X11Packet::Event { event, .. } => event,
        other => panic!("unexpected {other:?}"),
    };
    let _ = state.activate_window(0x0200_0001);
    state.active_window = None;
    let events = state.handle_event(&event);
    assert!(events.contains(&X11SessionEvent::ActiveWindowChanged {
        window: Some(0x0200_0001)
    }));
    let desktop_atom = state.atom_id("_NET_CURRENT_DESKTOP").unwrap();
    let cm = event_packet_with_sequence(
        encode_client_message_longs(0x100, desktop_atom, [3, 0, 0, 0, 0]),
        5,
    );
    let event = match decode_packet(&cm).unwrap() {
        X11Packet::Event { event, .. } => event,
        other => panic!("unexpected {other:?}"),
    };
    let events = state.handle_event(&event);
    assert!(events.contains(&X11SessionEvent::WorkspaceChanged { workspace: 3 }));
    assert_eq!(state.current_workspace, 3);

    let wm_protocols = state.atom_id("WM_PROTOCOLS").unwrap();
    let wm_delete = state.atom_id("WM_DELETE_WINDOW").unwrap();
    let cm = event_packet_with_sequence(
        encode_client_message_longs(0x0200_0001, wm_protocols, [wm_delete, 0, 0, 0, 0]),
        6,
    );
    let event = match decode_packet(&cm).unwrap() {
        X11Packet::Event { event, .. } => event,
        other => panic!("unexpected {other:?}"),
    };
    let events = state.handle_event(&event);
    assert!(events.contains(&X11SessionEvent::WindowCloseRequested {
        window: 0x0200_0001
    }));

    // Keyboard/pointer input state.
    let key = event_packet_with_sequence(
        encode_key_event(true, 38, 10, 0x100, 0x0200_0001, 5, 6, 7, 8, 0x4),
        7,
    );
    let event = match decode_packet(&key).unwrap() {
        X11Packet::Event { event, .. } => event,
        other => panic!("unexpected {other:?}"),
    };
    let events = state.handle_event(&event);
    assert!(matches!(
        events.first(),
        Some(X11SessionEvent::Input(X11InputEvent::KeyPress(key))) if key.keycode == 38
    ));
    assert!(state.input.keys_down.contains(&38));
    assert_eq!(state.input.modifiers, 0x4);
    let button = event_packet_with_sequence(
        encode_button_event(true, 1, 11, 0x100, 0x0200_0001, 5, 6, 7, 8, 0x4),
        8,
    );
    let event = match decode_packet(&button).unwrap() {
        X11Packet::Event { event, .. } => event,
        other => panic!("unexpected {other:?}"),
    };
    let _ = state.handle_event(&event);
    assert!(state.input.buttons_down.contains(&1));
    assert_eq!(state.input.pointer, (7, 8));
    let motion = event_packet_with_sequence(
        encode_motion_event(12, 0x100, 0x0200_0001, 20, 21, 22, 23, 0x4),
        9,
    );
    let event = match decode_packet(&motion).unwrap() {
        X11Packet::Event { event, .. } => event,
        other => panic!("unexpected {other:?}"),
    };
    let _ = state.handle_event(&event);
    assert_eq!(state.input.pointer, (22, 23));

    // Unmap and destroy lifecycle.
    let unmap =
        event_packet_with_sequence(encode_unmap_notify_event(0x100, 0x0200_0001, false), 10);
    let event = match decode_packet(&unmap).unwrap() {
        X11Packet::Event { event, .. } => event,
        other => panic!("unexpected {other:?}"),
    };
    let events = state.handle_event(&event);
    assert!(events.contains(&X11SessionEvent::WindowUnmapped {
        window: 0x0200_0001
    }));
    assert!(events.contains(&X11SessionEvent::ActiveWindowChanged { window: None }));
    let destroy = event_packet_with_sequence(encode_destroy_notify_event(0x100, 0x0200_0001), 11);
    let event = match decode_packet(&destroy).unwrap() {
        X11Packet::Event { event, .. } => event,
        other => panic!("unexpected {other:?}"),
    };
    let events = state.handle_event(&event);
    assert!(events.contains(&X11SessionEvent::WindowDestroyed {
        window: 0x0200_0001
    }));
    assert!(state.windows.is_empty());
    assert!(state.client_list.is_empty());

    // Reconnect resets windows and increments counters.
    let generation = state.generation;
    state.disconnect();
    assert_eq!(state.phase, ConnectionPhase::Disconnected);
    state.reconnect(&setup);
    assert_eq!(state.phase, ConnectionPhase::Connected);
    assert_eq!(state.reconnect_count, 1);
    assert_eq!(state.generation, generation + 1);
    assert!(state.windows.is_empty());
}

#[test]
fn bogus_displays_and_mock_auth_fail_cleanly_without_touching_live_session() {
    let config = ClientConfig::headless().with_timeout(Duration::from_millis(100));
    // Bogus display string fails locally.
    assert!(matches!(
        X11Client::connect_with_config("not-a-display", config.clone()),
        Err(X11Error::InvalidDisplay(_))
    ));
    // No socket in a private high display number: bounded failure, no hang.
    let started = Instant::now();
    let result = X11Client::connect_with_config(":65500", config);
    assert!(result.is_err());
    assert!(started.elapsed() < Duration::from_secs(2));

    // Authentication handshake failure is reported with the server reason.
    let server = MockServer::start("authfail");
    // The mock accepts any setup; use an invalid setup failure transport
    // through a tiny in-memory transport instead.
    drop(server);

    struct ScriptedTransport {
        input: Vec<u8>,
        written: Vec<u8>,
    }
    impl Read for ScriptedTransport {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.input.is_empty() {
                return Ok(0);
            }
            let n = buf.len().min(self.input.len());
            buf[..n].copy_from_slice(&self.input[..n]);
            self.input.drain(..n);
            Ok(n)
        }
    }
    impl Write for ScriptedTransport {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.written.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Transport for ScriptedTransport {
        fn set_read_timeout(&mut self, _timeout: Option<Duration>) -> io::Result<()> {
            Ok(())
        }
        fn set_write_timeout(&mut self, _timeout: Option<Duration>) -> io::Result<()> {
            Ok(())
        }
        fn shutdown(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let transport = ScriptedTransport {
        input: encode_setup_failed(0, "cookie mismatch"),
        written: Vec::new(),
    };
    match X11Client::from_transport(Box::new(transport), ClientConfig::headless()) {
        Err(X11Error::SetupFailed(reason)) => assert!(reason.contains("cookie mismatch")),
        Err(other) => panic!("expected setup failure, got {other}"),
        Ok(_) => panic!("expected setup failure, got a connected client"),
    }
}
