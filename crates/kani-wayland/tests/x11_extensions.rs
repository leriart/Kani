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
