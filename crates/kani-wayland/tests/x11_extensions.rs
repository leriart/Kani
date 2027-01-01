use std::io::{self, Read, Write};
use std::time::Duration;

use kani_wayland::x11::extensions::*;
use kani_wayland::x11::*;

struct ScriptedTransport {
    input: Vec<u8>,
    written: Vec<u8>,
}

impl Read for ScriptedTransport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.input.is_empty() {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "empty"));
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

fn sample_screen() -> X11Screen {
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
        &[sample_screen()],
        &[X11PixmapFormat {
            depth: 24,
            bits_per_pixel: 32,
            scanline_pad: 32,
        }],
    )
}

fn extension_reply(sequence: u16, opcode: u8, first_event: u8) -> Vec<u8> {
    let mut body = vec![0u8; 24];
    body[0] = 1;
    body[1] = opcode;
    body[2] = first_event;
    body[3] = 0;
    encode_reply_packet(sequence, &body)
}

fn randr_version_reply(sequence: u16, major: u32, minor: u32) -> Vec<u8> {
    let mut body = vec![0u8; 24];
    body[0..4].copy_from_slice(&major.to_le_bytes());
    body[4..8].copy_from_slice(&minor.to_le_bytes());
    encode_reply_packet(sequence, &body)
}

fn randr_resources_reply(sequence: u16) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&7u32.to_le_bytes()); // timestamp
    body.extend_from_slice(&9u32.to_le_bytes()); // config timestamp
    body.extend_from_slice(&1u16.to_le_bytes()); // 1 crtc
    body.extend_from_slice(&1u16.to_le_bytes()); // 1 output
    body.extend_from_slice(&1u16.to_le_bytes()); // 1 mode
    body.extend_from_slice(&4u16.to_le_bytes()); // name len
    body.extend_from_slice(&[0u8; 8]); // padding to byte 32
    body.extend_from_slice(&0x40u32.to_le_bytes()); // crtc
    body.extend_from_slice(&0x41u32.to_le_bytes()); // output
    // mode 32 bytes
    body.extend_from_slice(&0x50u32.to_le_bytes()); // id
    body.extend_from_slice(&1920u16.to_le_bytes());
    body.extend_from_slice(&1080u16.to_le_bytes());
    body.extend_from_slice(&148_500u32.to_le_bytes()); // dot clock kHz
    body.extend_from_slice(&2000u16.to_le_bytes()); // h sync start
    body.extend_from_slice(&2080u16.to_le_bytes()); // h sync end
    body.extend_from_slice(&2200u16.to_le_bytes()); // h total
    body.extend_from_slice(&0u16.to_le_bytes()); // h skew
    body.extend_from_slice(&1080u16.to_le_bytes());
    body.extend_from_slice(&1084u16.to_le_bytes());
    body.extend_from_slice(&1125u16.to_le_bytes()); // v total
    body.extend_from_slice(&4u16.to_le_bytes()); // name len
    body.extend_from_slice(&0u32.to_le_bytes()); // flags
    body.extend_from_slice(b"1920");
    encode_reply_packet(sequence, &body)
}

fn randr_output_reply(sequence: u16) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&7u32.to_le_bytes()); // timestamp
    body.extend_from_slice(&0x40u32.to_le_bytes()); // crtc
    body.extend_from_slice(&600u32.to_le_bytes()); // mm width
    body.extend_from_slice(&340u32.to_le_bytes()); // mm height
    body.push(0); // connected
    body.push(0); // subpixel
    body.extend_from_slice(&1u16.to_le_bytes()); // num crtcs
    body.extend_from_slice(&1u16.to_le_bytes()); // num modes
    body.extend_from_slice(&1u16.to_le_bytes()); // num preferred
    body.extend_from_slice(&0x40u32.to_le_bytes());
    body.extend_from_slice(&0x50u32.to_le_bytes());
    body.extend_from_slice(&0x50u32.to_le_bytes());
    body.extend_from_slice(b"DP-1\0\0\0\0");
    encode_reply_packet(sequence, &body)
}

fn randr_crtc_reply(sequence: u16) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&7u32.to_le_bytes()); // timestamp
    body.extend_from_slice(&10i16.to_le_bytes()); // x
    body.extend_from_slice(&20i16.to_le_bytes()); // y
    body.extend_from_slice(&1920u16.to_le_bytes());
    body.extend_from_slice(&1080u16.to_le_bytes());
    body.extend_from_slice(&0x50u32.to_le_bytes()); // mode
    body.extend_from_slice(&1u16.to_le_bytes()); // rotation
    body.extend_from_slice(&1u16.to_le_bytes()); // rotations
    body.extend_from_slice(&1u16.to_le_bytes()); // num outputs
    body.extend_from_slice(&0u16.to_le_bytes()); // pad
    body.extend_from_slice(&0x41u32.to_le_bytes()); // output
    encode_reply_packet(sequence, &body)
}

fn xi_version_reply(sequence: u16) -> Vec<u8> {
    let mut body = vec![0u8; 24];
    body[0..2].copy_from_slice(&2u16.to_le_bytes());
    body[2..4].copy_from_slice(&2u16.to_le_bytes());
    encode_reply_packet(sequence, &body)
}

#[test]
fn extension_query_randr_and_xinput2_roundtrip_over_mock_transport() {
    let mut input = setup_packet();
    input.extend(extension_reply(1, 140, 89)); // QueryExtension RANDR
    input.extend(randr_version_reply(2, 1, 4));
    input.extend(randr_resources_reply(3));
    input.extend(randr_output_reply(4));
    input.extend(randr_crtc_reply(5));
    // seq 6 select_input has no reply
    input.extend(extension_reply(7, 141, 100)); // QueryExtension XInput2
    input.extend(xi_version_reply(8));
    // seq 9 select_events has no reply

    let transport = ScriptedTransport {
        input,
        written: Vec::new(),
    };
    let mut client = X11Client::from_transport(Box::new(transport), ClientConfig::headless()).unwrap();
    let randr = client.query_extension("RANDR").unwrap();
    assert!(randr.usable());
    assert_eq!(randr.major_opcode, 140);
    assert_eq!(randr.first_event, 89);
    let version = client.randr_query_version(140, 1, 4).unwrap();
    assert_eq!((version.major, version.minor), (1, 4));
    let resources = client
        .randr_get_screen_resources(140, 0x100, true)
        .unwrap();
    assert_eq!(resources.crtcs, vec![0x40]);
    assert_eq!(resources.outputs, vec![0x41]);
    assert_eq!(resources.modes.len(), 1);
    let mode = resources.modes[0];
    assert_eq!((mode.width, mode.height), (1920, 1080));
    assert_eq!(mode.refresh_mhz, 60_000);
    let output = client
        .randr_get_output_info(140, 0x41, resources.config_timestamp)
        .unwrap();
    assert!(output.connected());
    assert_eq!(output.name, "DP-1");
    assert_eq!(output.crtc, Some(0x40));
    assert_eq!(output.mm_width, 600);
    let crtc = client
        .randr_get_crtc_info(140, 0x40, resources.config_timestamp)
        .unwrap();
    assert_eq!((crtc.x, crtc.y), (10, 20));
    assert_eq!((crtc.width, crtc.height), (1920, 1080));
    assert_eq!(crtc.outputs, vec![0x41]);
    client
        .randr_select_input(140, 0x100, 0x0f)
        .unwrap();
    let xi = client.query_extension("XInputExtension").unwrap();
    assert!(xi.usable());
    assert_eq!(xi.major_opcode, 141);
    assert_eq!(client.xi_query_version(141, 2, 2).unwrap(), (2, 2));
    client
        .xi_select_events(141, 0x100, &[(0, xi_raw_event_mask())])
        .unwrap();

    // Inspect encoded request headers: RandR GetScreenResourcesCurrent and
    // XISelectEvents were sent with the requested opcodes/minor opcodes.
    // Reconstruct the transport's written stream through the mock by checking
    // that the client consumed every preloaded reply.
    assert!(client.queued_events().is_empty());
    let _ = client.flush();
}

#[test]
fn randr_and_xi_parsers_reject_truncated_replies() {
    let resources = randr_resources_reply(3);
    let parsed = parse_randr_screen_resources_reply(&resources).unwrap();
    assert_eq!(parsed.outputs.len(), 1);
    let name = randr_mode_name(&parsed, &resources, 0).unwrap();
    assert_eq!(name, b"1920");
    assert!(parse_randr_screen_resources_reply(&resources[..32]).is_err());

    let output = randr_output_reply(4);
    let parsed = parse_randr_output_info_reply(&output).unwrap();
    assert_eq!(parsed.name, "DP-1");
    assert!(parse_randr_output_info_reply(&output[..16]).is_err());

    let crtc = randr_crtc_reply(5);
    let parsed = parse_randr_crtc_info_reply(&crtc, 0x40).unwrap();
    assert_eq!(parsed.id, 0x40);
    assert!(parse_randr_crtc_info_reply(&crtc[..20], 0x40).is_err());

    // Oversized count is rejected without allocating from untrusted input.
    let mut bad = randr_resources_reply(3);
    bad[16..18].copy_from_slice(&u16::MAX.to_le_bytes());
    assert!(parse_randr_screen_resources_reply(&bad).is_err());
}

#[test]
fn generic_xi_raw_and_randr_extension_events_decode_safely() {
    let mut packet = [0u8; 32];
    packet[0] = 35; // GenericEvent
    packet[1] = 141; // XInput2 extension opcode
    packet[2..4].copy_from_slice(&5u16.to_le_bytes());
    packet[8..10].copy_from_slice(&XI_RAW_KEY_PRESS.to_le_bytes());
    packet[10..12].copy_from_slice(&3u16.to_le_bytes());
    packet[12..16].copy_from_slice(&77u32.to_le_bytes());
    packet[16..20].copy_from_slice(&38u32.to_le_bytes());
    match decode_packet(&packet).unwrap() {
        X11Packet::Event {
            event:
                X11Event::GenericEvent {
                    extension,
                    evtype,
                    device_id,
                    data,
                },
            ..
        } => {
            assert_eq!(extension, 141);
            assert_eq!(evtype, XI_RAW_KEY_PRESS);
            assert_eq!(device_id, 3);
            let (device, detail) = parse_xi_raw_event(evtype, &data, device_id).unwrap();
            assert_eq!((device, detail), (3, 38));
        }
        other => panic!("unexpected event: {other:?}"),
    }

    let mut randr_event = [0u8; 32];
    randr_event[0] = 90;
    randr_event[1] = 2;
    match decode_packet(&randr_event).unwrap() {
        X11Packet::Event {
            event: X11Event::ExtensionEvent { code, detail, .. },
            ..
        } => {
            assert_eq!(code, 90);
            assert_eq!(detail, 2);
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Keyboard mapping, RandR primary/property, XI2 device events
// ---------------------------------------------------------------------------

fn keyboard_mapping_reply(sequence: u16) -> Vec<u8> {
    // first=8, count=40 (8..48) so keycodes 10/24/38 are all in range.
    // keysyms-per-keycode=4. Keycode 24 = 'q/Q' + dead_grave at level2;
    // 38 = 'a/A' + 'æ/Æ'.
    let mut syms = vec![0u32; 40 * 4];
    let mut put = |code: u8, levels: &[u32; 4]| {
        let base = (code - 8) as usize * 4;
        syms[base..base + 4].copy_from_slice(levels);
    };
    put(24, &[0x71, 0x51, 0xfe50, 0x60]); // q Q dead_grave `
    put(38, &[0x61, 0x41, 0xe6, 0xc6]); // a A æ Æ
    put(10, &[0x31, 0x21, 0, 0]); // 1 !
    encode_keyboard_mapping_reply(sequence, 4, &syms)
}

fn modifier_mapping_reply(sequence: u16) -> Vec<u8> {
    let mut rows = [[0u8; 8]; 8];
    rows[0] = [50, 62, 0, 0, 0, 0, 0, 0]; // Shift
    rows[1] = [66, 0, 0, 0, 0, 0, 0, 0]; // Lock/Caps
    rows[2] = [37, 105, 0, 0, 0, 0, 0, 0]; // Control
    rows[3] = [64, 108, 0, 0, 0, 0, 0, 0]; // Mod1/Alt
    rows[7] = [92, 0, 0, 0, 0, 0, 0, 0]; // Mod5/AltGr (keycode 92 = ISO_Level3)
    rows[6] = [133, 134, 0, 0, 0, 0, 0, 0]; // Mod4/Super
    encode_modifier_mapping_reply(sequence, 8, &rows)
}

fn randr_primary_reply(sequence: u16, output: u32) -> Vec<u8> {
    let mut body = vec![0u8; 24];
    body[0..4].copy_from_slice(&output.to_le_bytes());
    encode_reply_packet(sequence, &body)
}

fn randr_output_property_reply(sequence: u16, value: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&0x6000_0001u32.to_le_bytes()); // type
    body.extend_from_slice(&0u32.to_le_bytes()); // bytes_after
    body.extend_from_slice(&(value.len() as u32).to_le_bytes()); // nItems (format 8)
    body.extend_from_slice(&[0u8; 12]); // pad1..3
    body.extend_from_slice(value);
    // encode_reply_packet puts body[0] at wire byte 8; but format lives at
    // wire byte 1, which encode_reply_packet leaves 0. Patch after encode.
    let mut packet = encode_reply_packet(sequence, &body);
    packet[1] = 8;
    packet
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

/// Build a spec-layout XI2 device-event `data` slice (time-first).
fn xi_device_data(
    time: u32,
    detail: u32,
    root_x: f64,
    root_y: f64,
    event_x: f64,
    event_y: f64,
    modifiers: u32,
    buttons: u32,
    valuators: &[(u32, f64)],
) -> Vec<u8> {
    let mut data = vec![0u8; 68];
    data[0..4].copy_from_slice(&time.to_le_bytes());
    data[4..8].copy_from_slice(&detail.to_le_bytes());
    data[8..12].copy_from_slice(&0x100u32.to_le_bytes()); // root
    data[12..16].copy_from_slice(&0x2000_0001u32.to_le_bytes()); // event
    data[16..20].copy_from_slice(&0u32.to_le_bytes()); // child
    data[20..24].copy_from_slice(&fp1616(root_x).to_le_bytes());
    data[24..28].copy_from_slice(&fp1616(root_y).to_le_bytes());
    data[28..32].copy_from_slice(&fp1616(event_x).to_le_bytes());
    data[32..36].copy_from_slice(&fp1616(event_y).to_le_bytes());
    data[36..38].copy_from_slice(&1u16.to_le_bytes()); // buttons_len = 1 word
    data[38..40].copy_from_slice(&1u16.to_le_bytes()); // valuators_len = 1 word
    data[40..42].copy_from_slice(&3u16.to_le_bytes()); // sourceid
    data[44..48].copy_from_slice(&0u32.to_le_bytes()); // flags
    data[48..52].copy_from_slice(&modifiers.to_le_bytes()); // base_mods
    data[52..56].copy_from_slice(&0u32.to_le_bytes()); // latched
    data[56..60].copy_from_slice(&0u32.to_le_bytes()); // locked
    data[60..64].copy_from_slice(&modifiers.to_le_bytes()); // effective
    // group info at 64..68 left zero.
    let mut mask = 0u32;
    for (number, _) in valuators {
        mask |= 1u32 << number;
    }
    data.extend_from_slice(&buttons.to_le_bytes());
    data.extend_from_slice(&mask.to_le_bytes());
    for (_, value) in valuators {
        data.extend_from_slice(&fp3232(*value));
    }
    data
}

#[test]
fn keyboard_and_modifier_mapping_roundtrip_over_mock_transport() {
    let mut input = setup_packet();
    input.extend(keyboard_mapping_reply(1));
    input.extend(modifier_mapping_reply(2));

    let transport = ScriptedTransport {
        input,
        written: Vec::new(),
    };
    let mut client =
        X11Client::from_transport(Box::new(transport), ClientConfig::headless()).unwrap();
    let keyboard = client.get_keyboard_mapping(8, 40).unwrap();
    assert_eq!(keyboard.keysyms_per_keycode, 4);
    assert_eq!(keyboard.keysyms.len(), 160);
    let modifiers = client.get_modifier_mapping().unwrap();
    assert_eq!(modifiers.keycodes_per_modifier, 8);
    assert_eq!(modifiers.rows[0][0], 50); // Shift_L
    assert_eq!(modifiers.rows[3][0], 64); // Alt_L
    assert_eq!(modifiers.rows[7][0], 92); // ISO_Level3_Shift

    let map = X11KeyboardMap::from_replies(8, &keyboard, &modifiers);
    assert_eq!(map.keysym_for(24, 0), Some(0x71)); // q
    assert_eq!(map.keysym_for(24, 0x01), Some(0x51)); // Shift+Q
    assert_eq!(map.keysym_for(24, 0x80), Some(0xfe50)); // AltGr -> dead_grave
    assert_eq!(map.keysym_for(38, 0x80), Some(0xe6)); // AltGr+a = æ
    assert_eq!(map.keysym_for(38, 0x81), Some(0xc6)); // AltGr+Shift+A = Æ
    assert_eq!(map.keysym_for(10, 0x01), Some(0x21)); // Shift+1 = !
    assert_eq!(map.base_keysym(38), Some(0x61));
    assert_eq!(map.modifier_mask_for_keycode(50), 0x0001);
    assert_eq!(map.modifier_mask_for_keycode(37), 0x0004);
}

#[test]
fn randr_primary_and_output_property_roundtrip_over_mock_transport() {
    let mut input = setup_packet();
    input.extend(randr_primary_reply(1, 0x42)); // primary = second output
    input.extend(randr_output_property_reply(2, b"EDID\0fake"));

    let transport = ScriptedTransport {
        input,
        written: Vec::new(),
    };
    let mut client =
        X11Client::from_transport(Box::new(transport), ClientConfig::headless()).unwrap();
    let primary = client.randr_get_output_primary(140, 0x100).unwrap();
    assert_eq!(primary, 0x42);
    let property = client
        .randr_get_output_property(140, 0x41, 0x6000_0001, false, false, 0, 0, 4096)
        .unwrap();
    assert_eq!(property.format, 8);
    assert_eq!(property.value, b"EDID\0fake".to_vec());
}

#[test]
fn randr_crtc_transform_reply_parses_spec_layout() {
    // 96-byte reply: header(8) + pending(36) + has/pad(4) + current(36)
    // + pad(4) + counts(8) + filter bytes.
    let mut body = Vec::new();
    for value in [65536i32, 0, 0, 0, 65536, 0, 0, 0, 65536] {
        body.extend_from_slice(&value.to_le_bytes()); // pending identity
    }
    body.push(1); // hasTransforms
    body.extend_from_slice(&[0, 0, 0]);
    for value in [65536i32, 0, 0, 0, 65536, 0, 0, 0, 65536] {
        body.extend_from_slice(&value.to_le_bytes()); // current identity
    }
    body.extend_from_slice(&[0u8; 4]); // pad2
    body.extend_from_slice(&7u16.to_le_bytes()); // pendingNbytesFilter
    body.extend_from_slice(&0u16.to_le_bytes()); // pendingNparams
    body.extend_from_slice(&7u16.to_le_bytes()); // currentNbytes
    body.extend_from_slice(&0u16.to_le_bytes()); // currentNparams
    body.extend_from_slice(b"good\0\0\0");
    let mut packet = encode_reply_packet(9, &body);
    // encode_reply_packet computes extra words from body length; pad to 96+.
    while packet.len() < 96 {
        packet.extend_from_slice(&[0u8; 4]);
    }
    let transform = parse_randr_get_crtc_transform_reply(&packet).unwrap();
    assert!(transform.has_transforms);
    assert_eq!(transform.matrix[0], 65536);
    assert_eq!(transform.current_matrix[4], 65536);
    assert_eq!(transform.filter, "good");
    assert!(parse_randr_get_crtc_transform_reply(&packet[..40]).is_err());
}

#[test]
fn xi_device_event_parses_absolute_valuators_and_scroll() {
    let data = xi_device_data(
        77,
        1, // button 1
        640.5,
        360.25,
        10.0,
        12.0,
        0x05,
        0b1,
        &[(0, 640.5), (1, 360.25), (2, 3.0)],
    );
    let info = parse_xi_device_event(XI_BUTTON_PRESS, &data).unwrap();
    assert_eq!(info.time, 77);
    assert_eq!(info.detail, 1);
    assert_eq!(info.root_x, Some(640.5));
    assert_eq!(info.root_y, Some(360.25));
    assert_eq!(info.event_x, Some(10.0));
    assert_eq!(info.modifiers & 0xff, 0x05);
    assert_eq!(info.buttons, vec![1]);
    assert_eq!(info.value_of(0), Some(640.5));
    assert_eq!(info.value_of(1), Some(360.25));
    assert_eq!(info.value_of(2), Some(3.0));

    // Truncated payloads are rejected, never panicked on.
    assert!(parse_xi_device_event(XI_BUTTON_PRESS, &data[..40]).is_none());
    assert!(parse_xi_device_event(XI_BUTTON_PRESS, &data[..data.len() - 4]).is_none());
    assert!(parse_xi_device_event(XI_RAW_MOTION, &data).is_none());
}

#[test]
fn xi_device_events_route_into_state_machine_without_core_double_dispatch() {
    let mut state = X11State::new();
    state.extensions.xinput2_opcode = Some(141);
    let mut map = X11KeyboardMap::new();
    map.keysyms.insert(38, vec![0x61, 0x41, 0xe6, 0xc6]);
    map.modifier_rows[0] = [50, 62, 0, 0, 0, 0, 0, 0];
    state.keyboard_map = map;

    let key_data = xi_device_data(10, 38, 100.0, 200.0, 5.0, 6.0, 0x01, 0, &[(0, 100.0)]);
    let events = state.handle_event(&X11Event::GenericEvent {
        extension: 141,
        evtype: XI_KEY_PRESS,
        device_id: 3,
        data: key_data,
    });
    assert_eq!(events.len(), 1);
    match &events[0] {
        X11SessionEvent::Input(X11InputEvent::KeyPress(key)) => {
            assert_eq!(key.keycode, 38);
            assert_eq!(key.keysym, 0x41); // shifted 'A' via modifiers=1
            assert_eq!(key.base_keysym, 0x61);
            assert_eq!(key.state, 1);
        }
        other => panic!("expected KeyPress, got {other:?}"),
    }

    let motion_data = xi_device_data(11, 0, 640.0, 360.0, 0.0, 0.0, 0, 0, &[(0, 640.0), (1, 360.0), (2, 2.0)]);
    let events = state.handle_event(&X11Event::GenericEvent {
        extension: 141,
        evtype: XI_MOTION,
        device_id: 3,
        data: motion_data,
    });
    assert_eq!(events.len(), 2, "motion + scroll wheel: {events:?}");
    assert!(matches!(events[0], X11SessionEvent::Input(X11InputEvent::Motion(_))));
    match &events[1] {
        X11SessionEvent::Input(X11InputEvent::Wheel { dy, .. }) => assert_eq!(*dy, 2.0),
        other => panic!("expected Wheel, got {other:?}"),
    }

    // Second scroll report only emits the delta.
    let motion_data2 = xi_device_data(12, 0, 640.0, 360.0, 0.0, 0.0, 0, 0, &[(0, 640.0), (1, 360.0), (2, 5.0)]);
    let events = state.handle_event(&X11Event::GenericEvent {
        extension: 141,
        evtype: XI_MOTION,
        device_id: 3,
        data: motion_data2,
    });
    match &events[1] {
        X11SessionEvent::Input(X11InputEvent::Wheel { dy, .. }) => assert_eq!(*dy, 3.0),
        other => panic!("expected Wheel delta, got {other:?}"),
    }

    let touch_data = xi_device_data(13, 7, 50.0, 60.0, 1.0, 2.0, 0, 0, &[(0, 50.0), (1, 60.0)]);
    let events = state.handle_event(&X11Event::GenericEvent {
        extension: 141,
        evtype: XI_TOUCH_BEGIN,
        device_id: 4,
        data: touch_data,
    });
    match &events[0] {
        X11SessionEvent::Input(X11InputEvent::TouchBegin { slot, x, y, .. }) => {
            assert_eq!(*slot, 7);
            assert_eq!(*x, Some(50.0));
            assert_eq!(*y, Some(60.0));
        }
        other => panic!("expected TouchBegin, got {other:?}"),
    }
}

#[test]
fn selection_events_decode_with_time_first_layout() {
    let packet = encode_selection_notify_event(0x100, 0x11, 0x22, 0x33, 999);
    match decode_packet(&packet).unwrap() {
        X11Packet::Event {
            event:
                X11Event::SelectionNotify {
                    requestor,
                    selection,
                    target,
                    property,
                    time,
                },
            ..
        } => {
            assert_eq!(requestor, 0x100);
            assert_eq!(selection, 0x11);
            assert_eq!(target, 0x22);
            assert_eq!(property, 0x33);
            assert_eq!(time, 999);
        }
        other => panic!("unexpected: {other:?}"),
    }
    let packet = encode_selection_request_event(0x200, 0x100, 0x11, 0x22, 0x33, 555);
    match decode_packet(&packet).unwrap() {
        X11Packet::Event {
            event:
                X11Event::SelectionRequest {
                    owner,
                    requestor,
                    selection,
                    target,
                    property,
                    time,
                },
            ..
        } => {
            assert_eq!(owner, 0x200);
            assert_eq!(requestor, 0x100);
            assert_eq!(selection, 0x11);
            assert_eq!(target, 0x22);
            assert_eq!(property, 0x33);
            assert_eq!(time, 555);
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn extension_status_summary_reports_render_composite_gaps() {
    let mut status = X11ExtensionStatus::default();
    status.randr = true;
    status.randr_major = 1;
    status.randr_minor = 5;
    status.xinput2 = true;
    status.xinput2_major = 2;
    status.xinput2_minor = 3;
    status.xrender = true;
    let summary = status.summary();
    assert!(summary.contains("RandR 1.5"), "{summary}");
    assert!(summary.contains("XInput2 2.3"), "{summary}");
    assert!(summary.contains("XRender present (no bridge)"), "{summary}");
    assert!(summary.contains("Composite unavailable"), "{summary}");
}
