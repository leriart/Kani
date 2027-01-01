//! Minimal X11 extension queries (RandR / XInput2) and reply decoders.
//!
//! Only the subset needed by the shell runtime is implemented: extension
//! discovery, RandR screen resources / output / CRTC geometry and refresh
//! rate, and XInput2 raw event selection. Parsers are bounded and reject
//! truncated or oversized replies like the core protocol module.

use super::protocol::{Atom, Window};
use super::X11Error;

/// Core `QueryExtension` opcode.
pub const OP_QUERY_EXTENSION: u8 = 98;

/// RandR minor opcodes.
pub const RANDR_QUERY_VERSION: u8 = 0;
pub const RANDR_SELECT_INPUT: u8 = 4;
pub const RANDR_GET_SCREEN_RESOURCES: u8 = 8;
pub const RANDR_GET_OUTPUT_INFO: u8 = 9;
pub const RANDR_GET_CRTC_INFO: u8 = 20;
pub const RANDR_GET_SCREEN_RESOURCES_CURRENT: u8 = 25;

/// RandR select-input event mask bits.
pub const RANDR_SCREEN_CHANGE_NOTIFY_MASK: u32 = 1 << 0;
pub const RANDR_CRTC_CHANGE_NOTIFY_MASK: u32 = 1 << 1;
pub const RANDR_OUTPUT_CHANGE_NOTIFY_MASK: u32 = 1 << 2;
pub const RANDR_OUTPUT_PROPERTY_NOTIFY_MASK: u32 = 1 << 3;

/// XInput2 minor opcodes.
pub const XI_SELECT_EVENTS: u8 = 46;
pub const XI_QUERY_VERSION: u8 = 47;

/// XInput2 event types.
pub const XI_RAW_KEY_PRESS: u16 = 13;
pub const XI_RAW_KEY_RELEASE: u16 = 14;
pub const XI_RAW_BUTTON_PRESS: u16 = 15;
pub const XI_RAW_BUTTON_RELEASE: u16 = 16;
pub const XI_RAW_MOTION: u16 = 17;

/// XInput2 device ids.
pub const XI_ALL_DEVICES: u16 = 0;

/// Decoded `QueryExtension` reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExtensionInfo {
    pub present: bool,
    pub major_opcode: u8,
    pub first_event: u8,
    pub first_error: u8,
}

impl ExtensionInfo {
    pub fn usable(self) -> bool {
        self.present && self.major_opcode != 0
    }
}

fn finish(mut out: Vec<u8>) -> Result<Vec<u8>, X11Error> {
    if out.len() < 4 || out.len() % 4 != 0 {
        return Err(X11Error::InvalidProtocol(
            "extension request is not word aligned".into(),
        ));
    }
    let words = out.len() / 4;
    if words > u16::MAX as usize {
        return Err(X11Error::InvalidProtocol(
            "extension request exceeds X11 maximum length".into(),
        ));
    }
    out[2..4].copy_from_slice(&(words as u16).to_le_bytes());
    Ok(out)
}

pub fn encode_query_extension(name: &str) -> Result<Vec<u8>, X11Error> {
    let bytes = name.as_bytes();
    if bytes.len() > u16::MAX as usize {
        return Err(X11Error::InvalidProtocol(
            "extension name too long".into(),
        ));
    }
    let mut out = vec![OP_QUERY_EXTENSION, 0, 0, 0];
    out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(bytes);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    finish(out)
}

fn extension_request(opcode: u8, minor: u8, fields: &[u8]) -> Result<Vec<u8>, X11Error> {
    if opcode == 0 {
        return Err(X11Error::InvalidProtocol(
            "extension opcode is not available".into(),
        ));
    }
    let mut out = vec![opcode, minor, 0, 0];
    out.extend_from_slice(fields);
    finish(out)
}

pub fn encode_randr_query_version(
    opcode: u8,
    major: u32,
    minor: u32,
) -> Result<Vec<u8>, X11Error> {
    let mut fields = Vec::with_capacity(8);
    fields.extend_from_slice(&major.to_le_bytes());
    fields.extend_from_slice(&minor.to_le_bytes());
    extension_request(opcode, RANDR_QUERY_VERSION, &fields)
}

pub fn encode_randr_get_screen_resources(
    opcode: u8,
    window: Window,
    current: bool,
) -> Result<Vec<u8>, X11Error> {
    extension_request(
        opcode,
        if current {
            RANDR_GET_SCREEN_RESOURCES_CURRENT
        } else {
            RANDR_GET_SCREEN_RESOURCES
        },
        &window.to_le_bytes(),
    )
}

pub fn encode_randr_get_output_info(
    opcode: u8,
    output: u32,
    config_timestamp: u32,
) -> Result<Vec<u8>, X11Error> {
    let mut fields = Vec::with_capacity(8);
    fields.extend_from_slice(&output.to_le_bytes());
    fields.extend_from_slice(&config_timestamp.to_le_bytes());
    extension_request(opcode, RANDR_GET_OUTPUT_INFO, &fields)
}

pub fn encode_randr_get_crtc_info(
    opcode: u8,
    crtc: u32,
    config_timestamp: u32,
) -> Result<Vec<u8>, X11Error> {
    let mut fields = Vec::with_capacity(8);
    fields.extend_from_slice(&crtc.to_le_bytes());
    fields.extend_from_slice(&config_timestamp.to_le_bytes());
    extension_request(opcode, RANDR_GET_CRTC_INFO, &fields)
}

pub fn encode_randr_select_input(
    opcode: u8,
    window: Window,
    enable: u32,
) -> Result<Vec<u8>, X11Error> {
    let mut fields = Vec::with_capacity(8);
    fields.extend_from_slice(&window.to_le_bytes());
    fields.extend_from_slice(&(enable as u16).to_le_bytes());
    fields.extend_from_slice(&[0, 0]);
    extension_request(opcode, RANDR_SELECT_INPUT, &fields)
}

pub fn encode_xi_query_version(
    opcode: u8,
    major: u16,
    minor: u16,
) -> Result<Vec<u8>, X11Error> {
    let mut fields = Vec::with_capacity(4);
    fields.extend_from_slice(&major.to_le_bytes());
    fields.extend_from_slice(&minor.to_le_bytes());
    extension_request(opcode, XI_QUERY_VERSION, &fields)
}

/// `XISelectEvents` with `(device_id, event_mask_bits)` entries.
pub fn encode_xi_select_events(
    opcode: u8,
    window: Window,
    masks: &[(u16, u32)],
) -> Result<Vec<u8>, X11Error> {
    if masks.len() > u16::MAX as usize {
        return Err(X11Error::InvalidProtocol(
            "too many XInput2 event masks".into(),
        ));
    }
    let mut fields = Vec::new();
    fields.extend_from_slice(&window.to_le_bytes());
    fields.extend_from_slice(&(masks.len() as u16).to_le_bytes());
    fields.extend_from_slice(&[0, 0]);
    for (device, mask) in masks {
        fields.extend_from_slice(&device.to_le_bytes());
        fields.extend_from_slice(&1u16.to_le_bytes());
        fields.extend_from_slice(&mask.to_le_bytes());
    }
    extension_request(opcode, XI_SELECT_EVENTS, &fields)
}

/// Bitmask selecting XInput2 raw key/button/motion events.
pub fn xi_raw_event_mask() -> u32 {
    (1u32 << XI_RAW_KEY_PRESS)
        | (1u32 << XI_RAW_KEY_RELEASE)
        | (1u32 << XI_RAW_BUTTON_PRESS)
        | (1u32 << XI_RAW_BUTTON_RELEASE)
        | (1u32 << XI_RAW_MOTION)
}

// ---------------------------------------------------------------------------
// Reply parsers
// ---------------------------------------------------------------------------

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }
    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }
    fn take(&mut self, len: usize) -> Result<&'a [u8], X11Error> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| X11Error::InvalidProtocol("extension reply length overflow".into()))?;
        if end > self.bytes.len() {
            return Err(X11Error::InvalidProtocol(
                "extension reply truncated".into(),
            ));
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }
    fn u8(&mut self) -> Result<u8, X11Error> {
        Ok(self.take(1)?[0])
    }
    fn u16_le(&mut self) -> Result<u16, X11Error> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn i16_le(&mut self) -> Result<i16, X11Error> {
        let b = self.take(2)?;
        Ok(i16::from_le_bytes([b[0], b[1]]))
    }
    fn u32_le(&mut self) -> Result<u32, X11Error> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn skip(&mut self, len: usize) -> Result<(), X11Error> {
        let _ = self.take(len)?;
        Ok(())
    }
    fn string(&mut self, len: usize) -> Result<String, X11Error> {
        let b = self.take(len)?;
        Ok(String::from_utf8_lossy(b).into_owned())
    }
}

fn check_reply(packet: &[u8], min_len: usize) -> Result<(), X11Error> {
    if packet.len() < min_len {
        return Err(X11Error::InvalidProtocol(format!(
            "extension reply too short: {} bytes (minimum {min_len})",
            packet.len()
        )));
    }
    if packet[0] != 1 {
        return Err(X11Error::UnexpectedPacket(packet[0]));
    }
    Ok(())
}

pub fn parse_extension_reply(packet: &[u8]) -> Result<ExtensionInfo, X11Error> {
    check_reply(packet, 32)?;
    Ok(ExtensionInfo {
        present: packet[8] != 0,
        major_opcode: packet[9],
        first_event: packet[10],
        first_error: packet[11],
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RandrVersion {
    pub major: u32,
    pub minor: u32,
}

pub fn parse_randr_query_version_reply(packet: &[u8]) -> Result<RandrVersion, X11Error> {
    check_reply(packet, 32)?;
    let mut c = Cursor::new(&packet[8..32]);
    let major = c.u32_le()?;
    let minor = c.u32_le()?;
    Ok(RandrVersion { major, minor })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RandrMode {
    pub id: u32,
    pub width: u16,
    pub height: u16,
    pub dot_clock_khz: u32,
    pub h_total: u16,
    pub v_total: u16,
    pub name_len: u16,
    pub flags: u32,
    /// Refresh rate in milli-Hertz (0 when the mode has no timing).
    pub refresh_mhz: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RandrScreenResources {
    pub timestamp: u32,
    pub config_timestamp: u32,
    pub crtcs: Vec<u32>,
    pub outputs: Vec<u32>,
    pub modes: Vec<RandrMode>,
}

pub fn parse_randr_screen_resources_reply(
    packet: &[u8],
) -> Result<RandrScreenResources, X11Error> {
    check_reply(packet, 32)?;
    let mut c = Cursor::new(&packet[8..]);
    let timestamp = c.u32_le()?;
    let config_timestamp = c.u32_le()?;
    let num_crtcs = c.u16_le()? as usize;
    let num_outputs = c.u16_le()? as usize;
    let num_modes = c.u16_le()? as usize;
    let names_len = c.u16_le()? as usize;
    c.skip(8)?; // padding to byte 32 (cursor starts at reply byte 8)
    if num_crtcs > 4096 || num_outputs > 4096 || num_modes > 4096 || names_len > 1024 * 1024 {
        return Err(X11Error::InvalidProtocol(
            "RandR screen resources counts out of bounds".into(),
        ));
    }
    let mut crtcs = Vec::with_capacity(num_crtcs);
    for _ in 0..num_crtcs {
        crtcs.push(c.u32_le()?);
    }
    let mut outputs = Vec::with_capacity(num_outputs);
    for _ in 0..num_outputs {
        outputs.push(c.u32_le()?);
    }
    let mut modes = Vec::with_capacity(num_modes);
    for _ in 0..num_modes {
        let id = c.u32_le()?;
        let width = c.u16_le()?;
        let height = c.u16_le()?;
        let dot_clock_khz = c.u32_le()?;
        let h_sync_start = c.u16_le()?;
        let _h_sync_end = c.u16_le()?;
        let h_total = c.u16_le()?;
        let _h_skew = c.u16_le()?;
        let _v_sync_start = c.u16_le()?;
        let _v_sync_end = c.u16_le()?;
        let v_total = c.u16_le()?;
        let name_len = c.u16_le()?;
        let flags = c.u32_le()?;
        let _ = h_sync_start;
        let refresh_mhz = if h_total > 0 && v_total > 0 {
            (dot_clock_khz as u64)
                .saturating_mul(1_000_000)
                .checked_div((h_total as u64).saturating_mul(v_total as u64))
                .unwrap_or(0)
                .min(u32::MAX as u64) as u32
        } else {
            0
        };
        modes.push(RandrMode {
            id,
            width,
            height,
            dot_clock_khz,
            h_total,
            v_total,
            name_len,
            flags,
            refresh_mhz,
        });
    }
    let names = c.take(names_len)?;
    // Keep mode names bounded and decode on demand from the concatenated name
    // table; only validate that the table covers every mode's declared name.
    let total_name_len: usize = modes.iter().map(|m| m.name_len as usize).sum();
    if total_name_len > names.len() {
        return Err(X11Error::InvalidProtocol(
            "RandR mode names exceed reply payload".into(),
        ));
    }
    Ok(RandrScreenResources {
        timestamp,
        config_timestamp,
        crtcs,
        outputs,
        modes,
    })
}

/// Decode a mode name from the concatenated name table.
pub fn randr_mode_name<'a>(
    resources: &RandrScreenResources,
    packet: &'a [u8],
    mode_index: usize,
) -> Option<&'a [u8]> {
    let mode = resources.modes.get(mode_index)?;
    let names_start = 32usize
        .checked_add(resources.crtcs.len() * 4)?
        .checked_add(resources.outputs.len() * 4)?
        .checked_add(resources.modes.len() * 32)?;
    let offset: usize = resources.modes[..mode_index]
        .iter()
        .map(|m| m.name_len as usize)
        .sum();
    let start = names_start.checked_add(offset)?;
    let end = start.checked_add(mode.name_len as usize)?;
    packet.get(start..end)
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RandrOutputInfo {
    pub name: String,
    pub crtc: Option<u32>,
    pub mm_width: u32,
    pub mm_height: u32,
    /// 0 = connected, 1 = disconnected, 2 = unknown.
    pub connection: u8,
    pub crtcs: Vec<u32>,
    pub modes: Vec<u32>,
    pub preferred: Vec<u32>,
}

impl RandrOutputInfo {
    pub fn connected(&self) -> bool {
        self.connection == 0
    }
}

pub fn parse_randr_output_info_reply(packet: &[u8]) -> Result<RandrOutputInfo, X11Error> {
    check_reply(packet, 32)?;
    let mut c = Cursor::new(&packet[8..]);
    let _timestamp = c.u32_le()?;
    let crtc_raw = c.u32_le()?;
    let mm_width = c.u32_le()?;
    let mm_height = c.u32_le()?;
    let connection = c.u8()?;
    let _subpixel = c.u8()?;
    let num_crtcs = c.u16_le()? as usize;
    let num_modes = c.u16_le()? as usize;
    let num_preferred = c.u16_le()? as usize;
    if num_crtcs > 4096 || num_modes > 4096 || num_preferred > 4096 {
        return Err(X11Error::InvalidProtocol(
            "RandR output info counts out of bounds".into(),
        ));
    }
    let mut crtcs = Vec::with_capacity(num_crtcs);
    for _ in 0..num_crtcs {
        crtcs.push(c.u32_le()?);
    }
    let mut modes = Vec::with_capacity(num_modes);
    for _ in 0..num_modes {
        modes.push(c.u32_le()?);
    }
    let mut preferred = Vec::with_capacity(num_preferred);
    for _ in 0..num_preferred {
        preferred.push(c.u32_le()?);
    }
    let name_len = c.remaining();
    let name = c.string(name_len)?;
    Ok(RandrOutputInfo {
        name: name.trim_end_matches('\0').to_string(),
        crtc: (crtc_raw != 0).then_some(crtc_raw),
        mm_width,
        mm_height,
        connection,
        crtcs,
        modes,
        preferred,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RandrCrtcInfo {
    pub id: u32,
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
    pub mode: u32,
    pub rotation: u16,
    pub outputs: Vec<u32>,
}

pub fn parse_randr_crtc_info_reply(
    packet: &[u8],
    id: u32,
) -> Result<RandrCrtcInfo, X11Error> {
    check_reply(packet, 32)?;
    let mut c = Cursor::new(&packet[8..]);
    let _timestamp = c.u32_le()?;
    let x = c.i16_le()?;
    let y = c.i16_le()?;
    let width = c.u16_le()?;
    let height = c.u16_le()?;
    let mode = c.u32_le()?;
    let rotation = c.u16_le()?;
    let _rotations = c.u16_le()?;
    let num_outputs = c.u16_le()? as usize;
    c.skip(2)?;
    if num_outputs > 4096 {
        return Err(X11Error::InvalidProtocol(
            "RandR CRTC outputs count out of bounds".into(),
        ));
    }
    let mut outputs = Vec::with_capacity(num_outputs);
    for _ in 0..num_outputs {
        outputs.push(c.u32_le()?);
    }
    Ok(RandrCrtcInfo {
        id,
        x,
        y,
        width,
        height,
        mode,
        rotation,
        outputs,
    })
}

/// Decoded `XInput2` QueryVersion reply.
pub fn parse_xi_query_version_reply(packet: &[u8]) -> Result<(u16, u16), X11Error> {
    check_reply(packet, 32)?;
    let mut c = Cursor::new(&packet[8..32]);
    Ok((c.u16_le()?, c.u16_le()?))
}

/// Parse an XInput2 raw event payload (the `data` slice of a GenericEvent
/// starting at the time field): returns `(device_id, detail)`.
pub fn parse_xi_raw_event(evtype: u16, data: &[u8], device_id: u16) -> Option<(u16, u32)> {
    if !matches!(
        evtype,
        XI_RAW_KEY_PRESS | XI_RAW_KEY_RELEASE | XI_RAW_BUTTON_PRESS | XI_RAW_BUTTON_RELEASE | XI_RAW_MOTION
    ) {
        return None;
    }
    if data.len() < 8 {
        return Some((device_id, 0));
    }
    let detail = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
    Some((device_id, detail))
}

/// Status of extension discovery on a live session, surfaced as diagnostics
/// and in the runtime `X11Connection` model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct X11ExtensionStatus {
    pub randr: bool,
    pub randr_major: u32,
    pub randr_minor: u32,
    pub xinput2: bool,
    pub xinput2_major: u16,
    pub xinput2_minor: u16,
    pub randr_opcode: Option<u8>,
    pub randr_first_event: Option<u8>,
    pub xinput2_opcode: Option<u8>,
    pub diagnostics: Vec<String>,
}

impl X11ExtensionStatus {
    pub fn summary(&self) -> String {
        let randr = if self.randr {
            format!("RandR {}.{}", self.randr_major, self.randr_minor)
        } else {
            "RandR unavailable".to_string()
        };
        let xi = if self.xinput2 {
            format!("XInput2 {}", self.xinput2_major)
        } else {
            "XInput2 unavailable".to_string()
        };
        format!("{randr}; {xi}")
    }
}

/// Names passed to `QueryExtension`.
pub const EXTENSION_RANDR: &str = "RANDR";
pub const EXTENSION_XINPUT: &str = "XInputExtension";

/// Convenience alias used by the runtime backend for root/window properties.
pub type X11RootPropertyMap = std::collections::BTreeMap<String, String>;
pub type X11AtomName = (Atom, String);
pub type X11RootWindow = Window;
