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
pub const RANDR_GET_OUTPUT_PRIMARY: u8 = 31;
pub const RANDR_SET_OUTPUT_PRIMARY: u8 = 30;
pub const RANDR_GET_OUTPUT_PROPERTY: u8 = 33;
pub const RANDR_CHANGE_OUTPUT_PROPERTY: u8 = 34;
pub const RANDR_DELETE_OUTPUT_PROPERTY: u8 = 35;
pub const RANDR_GET_CRTC_TRANSFORM: u8 = 28;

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
pub const XI_KEY_PRESS: u16 = 2;
pub const XI_KEY_RELEASE: u16 = 3;
pub const XI_BUTTON_PRESS: u16 = 4;
pub const XI_BUTTON_RELEASE: u16 = 5;
pub const XI_MOTION: u16 = 6;
pub const XI_TOUCH_BEGIN: u16 = 7;
pub const XI_TOUCH_UPDATE: u16 = 8;
pub const XI_TOUCH_END: u16 = 9;

/// XInput2 device ids.
pub const XI_ALL_DEVICES: u16 = 0;

/// XInput2 valuator flag bits (per-valuator header word).
pub const XI_VALUATOR_PRESENT: u32 = 1 << 0;
pub const XI_VALUATOR_ABSOLUTE: u32 = 1 << 1;

/// XI2 event mask bits for the non-raw (hierarchical) device event types.
pub fn xi_device_event_mask() -> u32 {
    (1u32 << XI_KEY_PRESS)
        | (1u32 << XI_KEY_RELEASE)
        | (1u32 << XI_BUTTON_PRESS)
        | (1u32 << XI_BUTTON_RELEASE)
        | (1u32 << XI_MOTION)
        | (1u32 << XI_TOUCH_BEGIN)
        | (1u32 << XI_TOUCH_UPDATE)
        | (1u32 << XI_TOUCH_END)
}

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

pub fn encode_randr_get_output_primary(
    opcode: u8,
    window: Window,
) -> Result<Vec<u8>, X11Error> {
    extension_request(opcode, RANDR_GET_OUTPUT_PRIMARY, &window.to_le_bytes())
}

pub fn encode_randr_set_output_primary(
    opcode: u8,
    window: Window,
    output: u32,
) -> Result<Vec<u8>, X11Error> {
    let mut fields = Vec::with_capacity(8);
    fields.extend_from_slice(&window.to_le_bytes());
    fields.extend_from_slice(&output.to_le_bytes());
    extension_request(opcode, RANDR_SET_OUTPUT_PRIMARY, &fields)
}

/// `RRGetOutputProperty`: query one RandR output property.
/// Wire: output, property, type, longOffset, longLength, delete, pending, pad.
pub fn encode_randr_get_output_property(
    opcode: u8,
    output: u32,
    property: crate::x11::protocol::Atom,
    pending: bool,
    delete: bool,
    type_filter: crate::x11::protocol::Atom,
    long_offset: u32,
    long_length: u32,
) -> Result<Vec<u8>, X11Error> {
    let mut fields = Vec::with_capacity(24);
    fields.extend_from_slice(&output.to_le_bytes());
    fields.extend_from_slice(&property.to_le_bytes());
    fields.extend_from_slice(&type_filter.to_le_bytes());
    fields.extend_from_slice(&long_offset.to_le_bytes());
    fields.extend_from_slice(&long_length.to_le_bytes());
    fields.push(u8::from(delete));
    fields.push(u8::from(pending));
    fields.extend_from_slice(&[0, 0]);
    extension_request(opcode, RANDR_GET_OUTPUT_PROPERTY, &fields)
}

/// `RRGetCrtcTransform` (RandR >= 1.3): query the CRTC filter/rotation matrix.
/// Wire: crtc only (8 bytes total).
pub fn encode_randr_get_crtc_transform(
    opcode: u8,
    crtc: u32,
) -> Result<Vec<u8>, X11Error> {
    extension_request(opcode, RANDR_GET_CRTC_TRANSFORM, &crtc.to_le_bytes())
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

/// Decoded absolute-valuator payload of an XI2 device event.
#[derive(Debug, Clone, PartialEq)]
pub struct XiEventInfo {
    pub time: u32,
    /// Keyboard detail (keycode) for key events, button number for button
    /// events, touchscreen slot for touch events, 0 otherwise.
    pub detail: u32,
    pub root: u32,
    pub event_window: u32,
    pub child: u32,
    /// Root-space pointer coordinates when absolute valuators are present.
    pub root_x: Option<f64>,
    pub root_y: Option<f64>,
    /// Event-window-local coordinates when absolute valuators are present.
    pub event_x: Option<f64>,
    pub event_y: Option<f64>,
    pub modifiers: u32,
    pub buttons: Vec<u8>,
    /// Absolute valuators by device valuator number (X always 0, Y always 1,
    /// scroll axes are device-specific and stay here as raw values).
    pub valuators: Vec<(u32, f64)>,
}

impl XiEventInfo {
    pub fn value_of(&self, number: u32) -> Option<f64> {
        self.valuators
            .iter()
            .find(|(n, _)| *n == number)
            .map(|(_, value)| *value)
    }
}

fn xi_u32(data: &[u8], offset: usize) -> Option<u32> {
    data.get(offset..offset + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn xi_u16(data: &[u8], offset: usize) -> Option<u16> {
    data.get(offset..offset + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
}

/// Decode an FP1616 fixed-point value (INT16 integral, CARD16 fraction).
fn xi_fp1616(data: &[u8], offset: usize) -> Option<f64> {
    let raw = xi_u32(data, offset)?;
    let integral = (raw as i32) >> 16;
    let fraction = raw & 0xffff;
    let value = integral as f64 + fraction as f64 / 65536.0;
    value.is_finite().then_some(value)
}

/// Decode an FP3232 fixed-point value (INT32 integral, CARD32 fraction).
fn xi_fp3232(data: &[u8], offset: usize) -> Option<f64> {
    let integral = xi_u32(data, offset)? as i32;
    let fraction = xi_u32(data, offset.checked_add(4)?)?;
    let value = integral as f64 + fraction as f64 / 4294967296.0;
    value.is_finite().then_some(value)
}

/// Parse the fixed + valuator sections of an XI2 device event payload.
///
/// `data` starts at the GenericEvent time field (after the 4-byte
/// evtype/device header, matching [`super::protocol::X11Event::GenericEvent`]
/// `data`).  Layout (`xXIDeviceEvent`, XI 2.2 §5; offsets from `data`):
/// ```text
/// +0  CARD32  time
/// +4  CARD32  detail (keycode / button / touch slot)
/// +8  CARD32  root window
/// +12 CARD32  event window
/// +16 CARD32  child window
/// +20 FP1616  root_x   (4 bytes: INT16 integral | CARD16 fraction<<16)
/// +24 FP1616  root_y
/// +28 FP1616  event_x
/// +32 FP1616  event_y
/// +36 CARD16  buttons_len    (trailing button mask, in 4-byte words)
/// +38 CARD16  valuators_len  (trailing valuator mask, in 4-byte words)
/// +40 CARD16  source device id
/// +42 CARD16  padding
/// +44 CARD32  flags
/// +48..64     modifier info (base/latched/locked/effective, 4 words)
/// +64..68     group info (base/latched/locked/effective groups, 1 word)
/// +68 ...     trailing button mask (buttons_len words), then valuator
///             mask (valuators_len words), then FP3232 axisvalues
///             (integral INT32 | fraction CARD32) for every set bit
/// ```
/// Raw events use a shorter layout (see `xXIRawEvent`) and are handled by
/// [`parse_xi_raw_event`] instead.  Returns `None` on truncated input so the
/// caller can ignore the event instead of failing the session.
pub fn parse_xi_device_event(evtype: u16, data: &[u8]) -> Option<XiEventInfo> {
    if !matches!(
        evtype,
        XI_KEY_PRESS
            | XI_KEY_RELEASE
            | XI_BUTTON_PRESS
            | XI_BUTTON_RELEASE
            | XI_MOTION
            | XI_TOUCH_BEGIN
            | XI_TOUCH_UPDATE
            | XI_TOUCH_END
    ) {
        return None;
    }
    if data.len() < 68 {
        return None;
    }
    let time = xi_u32(data, 0)?;
    let detail = xi_u32(data, 4)?;
    let root = xi_u32(data, 8)?;
    let event_window = xi_u32(data, 12)?;
    let child = xi_u32(data, 16)?;
    let buttons_len = xi_u16(data, 36)? as usize;
    let valuators_len = xi_u16(data, 38)? as usize;
    // Trailing masks start right after the fixed header (byte 68 of `data`,
    // i.e. wire byte 80).  A zero length means the section is absent; huge
    // lengths are treated as truncated/foreign input.
    if buttons_len > 64 || valuators_len > 64 {
        return None;
    }
    let mask_start = 68usize;
    let buttons_start = mask_start;
    let valuators_mask_start = mask_start.checked_add(buttons_len.checked_mul(4)?)?;
    let values_start = valuators_mask_start.checked_add(valuators_len.checked_mul(4)?)?;
    if values_start > data.len() {
        return None;
    }
    // Effective modifiers live at +60 (base +48, latched +52, locked +56).
    let modifiers = xi_u32(data, 48)
        .unwrap_or(0)
        | xi_u32(data, 52).unwrap_or(0)
        | xi_u32(data, 56).unwrap_or(0)
        | xi_u32(data, 60).unwrap_or(0);
    let mut buttons = Vec::new();
    for word in 0..buttons_len {
        let Some(mask) = xi_u32(data, buttons_start + word * 4) else {
            return None;
        };
        let mut remaining = mask;
        let mut bit = (word * 32) as u32;
        while remaining != 0 {
            if remaining & 1 != 0 {
                buttons.push((bit + 1) as u8);
            }
            remaining >>= 1;
            bit += 1;
        }
    }
    let mut valuators = Vec::new();
    let mut value_offset = values_start;
    for word in 0..valuators_len {
        let Some(mask) = xi_u32(data, valuators_mask_start + word * 4) else {
            return None;
        };
        let mut remaining = mask;
        let mut number = (word * 32) as u32;
        while remaining != 0 {
            if remaining & 1 != 0 {
                let value = xi_fp3232(data, value_offset)?;
                valuators.push((number, value));
                value_offset += 8;
            }
            remaining >>= 1;
            number += 1;
        }
    }
    let info = XiEventInfo {
        time,
        detail,
        root,
        event_window,
        child,
        root_x: xi_fp1616(data, 20),
        root_y: xi_fp1616(data, 24),
        event_x: xi_fp1616(data, 28),
        event_y: xi_fp1616(data, 32),
        modifiers,
        buttons,
        valuators,
    };
    Some(info)
}

/// Decoded `RRGetOutputProperty` reply.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RandrOutputProperty {
    pub type_: u32,
    pub bytes_after: u32,
    pub format: u8,
    pub value: Vec<u8>,
}

pub fn parse_randr_get_output_primary_reply(packet: &[u8]) -> Result<u32, X11Error> {
    check_reply(packet, 32)?;
    let mut c = Cursor::new(&packet[8..32]);
    Ok(c.u32_le()?)
}

pub fn parse_randr_get_output_property_reply(
    packet: &[u8],
) -> Result<RandrOutputProperty, X11Error> {
    check_reply(packet, 32)?;
    let format = packet[1];
    if !matches!(format, 0 | 8 | 16 | 32) {
        return Err(X11Error::InvalidProtocol(format!(
            "RandR output property format {format} is invalid"
        )));
    }
    let mut c = Cursor::new(&packet[8..]);
    let type_ = c.u32_le()?;
    let bytes_after = c.u32_le()?;
    let value_len = c.u32_le()? as usize;
    // pad1..pad3 occupy bytes 20..32 (three CARD32s).
    c.skip(12)?;
    let unit = match format {
        16 => 2,
        32 => 4,
        _ => 1,
    };
    let byte_len = value_len
        .checked_mul(unit)
        .ok_or_else(|| X11Error::InvalidProtocol("RandR property length overflow".into()))?;
    if byte_len > 16 * 1024 * 1024 {
        return Err(X11Error::InvalidProtocol(
            "RandR output property too large".into(),
        ));
    }
    let value = c.take(byte_len)?.to_vec();
    Ok(RandrOutputProperty {
        type_,
        bytes_after,
        format,
        value,
    })
}

/// Decoded `RRGetCrtcTransform` reply: the rotation/reflection matrix and
/// the filter name (as reported by the server).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RandrCrtcTransform {
    /// Pending 3x3 signed matrix, row-major (Fixed = INT32, 16.16).
    pub matrix: [i32; 9],
    /// Current 3x3 transform matrix, row-major.
    pub current_matrix: [i32; 9],
    pub has_transforms: bool,
    pub filter: String,
}

pub fn parse_randr_get_crtc_transform_reply(
    packet: &[u8],
) -> Result<RandrCrtcTransform, X11Error> {
    // Reply is 96 bytes: header(8) + pending(36) + hasTransforms/pad(4)
    // + current(36) + pad(4) + pendingNbytes/pendingNparams +
    // currentNbytes/currentNparams (8) = 96.
    if packet.len() < 96 {
        return Err(X11Error::InvalidProtocol(format!(
            "RRGetCrtcTransform reply too short: {} bytes (minimum 96)",
            packet.len()
        )));
    }
    check_reply(packet, 96)?;
    let mut c = Cursor::new(&packet[8..]);
    let mut matrix = [0i32; 9];
    for slot in &mut matrix {
        *slot = c.u32_le()? as i32;
    }
    let has_transforms = c.u8()? != 0;
    c.skip(3)?; // pad0 + pad1
    let mut current_matrix = [0i32; 9];
    for slot in &mut current_matrix {
        *slot = c.u32_le()? as i32;
    }
    c.skip(4)?; // pad2
    let pending_nbytes = c.u16_le()? as usize;
    let _pending_nparams = c.u16_le()?;
    let _current_nbytes = c.u16_le()?;
    let _current_nparams = c.u16_le()?;
    let filter = c.string(pending_nbytes.min(c.remaining()))?;
    Ok(RandrCrtcTransform {
        matrix,
        current_matrix,
        has_transforms,
        filter: filter.trim_end_matches('\0').to_string(),
    })
}

/// RandR event detail codes (RRNotify).
pub const RANDR_NOTIFY_SCREEN_CHANGE: u8 = 0;
pub const RANDR_NOTIFY_CRTC_CHANGE: u8 = 1;
pub const RANDR_NOTIFY_OUTPUT_CHANGE: u8 = 2;
pub const RANDR_NOTIFY_OUTPUT_PROPERTY: u8 = 3;

/// Decode the detail of a RandR extension event (detail byte).  Returns
/// `Some((kind, output_id))` for output-change/property events when the
/// payload carries an output id at bytes 8..12.
pub fn parse_randr_event(
    code: u8,
    detail: u8,
    data: &[u8],
) -> Option<(u8, Option<u32>)> {
    if code < 64 {
        return None;
    }
    let output = if matches!(detail, RANDR_NOTIFY_OUTPUT_CHANGE | RANDR_NOTIFY_OUTPUT_PROPERTY) {
        xi_u32(data, 4)
    } else {
        None
    };
    Some((detail, output))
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
    /// XRender present (queried for status reporting; no rendering bridge).
    pub xrender: bool,
    pub xrender_opcode: Option<u8>,
    /// Composite present (queried for status reporting; no redirect bridge).
    pub composite: bool,
    pub composite_opcode: Option<u8>,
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
            format!("XInput2 {}.{}", self.xinput2_major, self.xinput2_minor)
        } else {
            "XInput2 unavailable".to_string()
        };
        let xr = if self.xrender {
            "XRender present (no bridge)".to_string()
        } else {
            "XRender unavailable".to_string()
        };
        let co = if self.composite {
            "Composite present (no bridge)".to_string()
        } else {
            "Composite unavailable".to_string()
        };
        format!("{randr}; {xi}; {xr}; {co}")
    }
}

/// Names passed to `QueryExtension`.
pub const EXTENSION_RANDR: &str = "RANDR";
pub const EXTENSION_XINPUT: &str = "XInputExtension";
pub const EXTENSION_XRENDER: &str = "RENDER";
pub const EXTENSION_COMPOSITE: &str = "Composite";

/// Convenience alias used by the runtime backend for root/window properties.
pub type X11RootPropertyMap = std::collections::BTreeMap<String, String>;
pub type X11AtomName = (Atom, String);
pub type X11RootWindow = Window;
