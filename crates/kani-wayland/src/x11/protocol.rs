//! X11 core wire protocol framing, setup/auth parsing, request encoders,
//! reply decoders and common event/error decoders.
//!
//! This module is pure: it never performs I/O. All parsers validate header
//! lengths and field bounds before touching payload bytes.

use std::fmt;
use std::path::{Path, PathBuf};

use super::X11Error;

pub type Window = u32;
pub type Atom = u32;
pub type Drawable = u32;
pub type VisualId = u32;

// Core request opcodes.
pub const OP_CREATE_WINDOW: u8 = 1;
pub const OP_CHANGE_WINDOW_ATTRIBUTES: u8 = 2;
pub const OP_GET_WINDOW_ATTRIBUTES: u8 = 3;
pub const OP_DESTROY_WINDOW: u8 = 4;
pub const OP_MAP_WINDOW: u8 = 8;
pub const OP_UNMAP_WINDOW: u8 = 10;
pub const OP_CONFIGURE_WINDOW: u8 = 12;
pub const OP_GET_GEOMETRY: u8 = 14;
pub const OP_QUERY_TREE: u8 = 15;
pub const OP_INTERN_ATOM: u8 = 16;
pub const OP_GET_ATOM_NAME: u8 = 17;
pub const OP_CHANGE_PROPERTY: u8 = 18;
pub const OP_DELETE_PROPERTY: u8 = 19;
pub const OP_GET_PROPERTY: u8 = 20;
pub const OP_SET_SELECTION_OWNER: u8 = 22;
pub const OP_GET_SELECTION_OWNER: u8 = 23;
pub const OP_CONVERT_SELECTION: u8 = 24;
pub const OP_SEND_EVENT: u8 = 25;
pub const OP_GET_INPUT_FOCUS: u8 = 43;
pub const OP_QUERY_EXTENSION: u8 = 98;
pub const OP_GET_KEYBOARD_MAPPING: u8 = 101;
pub const OP_GET_MODIFIER_MAPPING: u8 = 119;

// CreateWindow classes.
pub const WINDOW_CLASS_COPY_FROM_PARENT: u16 = 0;
pub const WINDOW_CLASS_INPUT_OUTPUT: u16 = 1;
pub const WINDOW_CLASS_INPUT_ONLY: u16 = 2;

// CreateWindow / ChangeWindowAttributes value mask bits.
pub const CW_BACK_PIXMAP: u32 = 0x0000_0001;
pub const CW_BACK_PIXEL: u32 = 0x0000_0002;
pub const CW_BORDER_PIXMAP: u32 = 0x0000_0004;
pub const CW_BORDER_PIXEL: u32 = 0x0000_0008;
pub const CW_BIT_GRAVITY: u32 = 0x0000_0010;
pub const CW_WIN_GRAVITY: u32 = 0x0000_0020;
pub const CW_BACKING_STORE: u32 = 0x0000_0040;
pub const CW_BACKING_PLANES: u32 = 0x0000_0080;
pub const CW_BACKING_PIXEL: u32 = 0x0000_0100;
pub const CW_OVERRIDE_REDIRECT: u32 = 0x0000_0200;
pub const CW_SAVE_UNDER: u32 = 0x0000_0400;
pub const CW_EVENT_MASK: u32 = 0x0000_0800;
pub const CW_DONT_PROPAGATE: u32 = 0x0000_1000;
pub const CW_COLORMAP: u32 = 0x0000_2000;
pub const CW_CURSOR: u32 = 0x0000_4000;

// Event mask bits.
pub const EVENT_MASK_KEY_PRESS: u32 = 0x0000_0001;
pub const EVENT_MASK_KEY_RELEASE: u32 = 0x0000_0002;
pub const EVENT_MASK_BUTTON_PRESS: u32 = 0x0000_0004;
pub const EVENT_MASK_BUTTON_RELEASE: u32 = 0x0000_0008;
pub const EVENT_MASK_ENTER_WINDOW: u32 = 0x0000_0010;
pub const EVENT_MASK_LEAVE_WINDOW: u32 = 0x0000_0020;
pub const EVENT_MASK_POINTER_MOTION: u32 = 0x0000_0040;
pub const EVENT_MASK_POINTER_MOTION_HINT: u32 = 0x0000_0080;
pub const EVENT_MASK_EXPOSURE: u32 = 0x0000_8000;
pub const EVENT_MASK_VISIBILITY_CHANGE: u32 = 0x0001_0000;
pub const EVENT_MASK_STRUCTURE_NOTIFY: u32 = 0x0002_0000;
pub const EVENT_MASK_SUBSTRUCTURE_NOTIFY: u32 = 0x0008_0000;
pub const EVENT_MASK_FOCUS_CHANGE: u32 = 0x0020_0000;
pub const EVENT_MASK_PROPERTY_CHANGE: u32 = 0x0040_0000;
pub const EVENT_MASK_COLORMAP_CHANGE: u32 = 0x0080_0000;
/// Typical event mask for a managed shell window.
pub const EVENT_MASK_SHELL_WINDOW: u32 = EVENT_MASK_KEY_PRESS
    | EVENT_MASK_KEY_RELEASE
    | EVENT_MASK_BUTTON_PRESS
    | EVENT_MASK_BUTTON_RELEASE
    | EVENT_MASK_POINTER_MOTION
    | EVENT_MASK_EXPOSURE
    | EVENT_MASK_STRUCTURE_NOTIFY
    | EVENT_MASK_FOCUS_CHANGE
    | EVENT_MASK_PROPERTY_CHANGE;

// ConfigureWindow mask bits.
pub const CONFIG_X: u16 = 0x0001;
pub const CONFIG_Y: u16 = 0x0002;
pub const CONFIG_WIDTH: u16 = 0x0004;
pub const CONFIG_HEIGHT: u16 = 0x0008;
pub const CONFIG_BORDER_WIDTH: u16 = 0x0010;
pub const CONFIG_SIBLING: u16 = 0x0020;
pub const CONFIG_STACK_MODE: u16 = 0x0040;

// SendEvent event mask bits (subset).
pub const SEND_EVENT_MASK_KEY_PRESS: u32 = 0x0000_0001;
pub const SEND_EVENT_MASK_KEY_RELEASE: u32 = 0x0000_0002;
pub const SEND_EVENT_MASK_BUTTON_PRESS: u32 = 0x0000_0004;
pub const SEND_EVENT_MASK_BUTTON_RELEASE: u32 = 0x0000_0008;
pub const SEND_EVENT_MASK_POINTER_MOTION: u32 = 0x0000_0040;
pub const SEND_EVENT_MASK_EXPOSURE: u32 = 0x0000_8000;
pub const SEND_EVENT_MASK_STRUCTURE_NOTIFY: u32 = 0x0002_0000;
pub const SEND_EVENT_MASK_SUBSTRUCTURE_NOTIFY: u32 = 0x0008_0000;
pub const SEND_EVENT_MASK_FOCUS_CHANGE: u32 = 0x0020_0000;
pub const SEND_EVENT_MASK_PROPERTY_CHANGE: u32 = 0x0040_0000;

// Event codes.
pub const EVENT_SELECTION_CLEAR: u8 = 29;
pub const EVENT_SELECTION_REQUEST: u8 = 30;
pub const EVENT_SELECTION_NOTIFY: u8 = 31;
pub const EVENT_KEY_PRESS: u8 = 2;
pub const EVENT_KEY_RELEASE: u8 = 3;
pub const EVENT_BUTTON_PRESS: u8 = 4;
pub const EVENT_BUTTON_RELEASE: u8 = 5;
pub const EVENT_MOTION_NOTIFY: u8 = 6;
pub const EVENT_ENTER_NOTIFY: u8 = 7;
pub const EVENT_LEAVE_NOTIFY: u8 = 8;
pub const EVENT_FOCUS_IN: u8 = 9;
pub const EVENT_FOCUS_OUT: u8 = 10;
pub const EVENT_KEYMAP_NOTIFY: u8 = 11;
pub const EVENT_EXPOSE: u8 = 12;
pub const EVENT_CREATE_NOTIFY: u8 = 16;
pub const EVENT_DESTROY_NOTIFY: u8 = 17;
pub const EVENT_UNMAP_NOTIFY: u8 = 18;
pub const EVENT_MAP_NOTIFY: u8 = 19;
pub const EVENT_MAP_REQUEST: u8 = 20;
pub const EVENT_CONFIGURE_NOTIFY: u8 = 22;
pub const EVENT_CONFIGURE_REQUEST: u8 = 23;
pub const EVENT_PROPERTY_NOTIFY: u8 = 28;
pub const EVENT_CLIENT_MESSAGE: u8 = 33;
pub const EVENT_MAPPING_NOTIFY: u8 = 34;

pub const ERROR_PACKET: u8 = 0;
pub const REPLY_PACKET: u8 = 1;

/// Standard EWMH/ICCCM atom names used by the session model.
pub const STANDARD_ATOMS: &[&str] = &[
    "WM_PROTOCOLS",
    "WM_DELETE_WINDOW",
    "WM_TAKE_FOCUS",
    "WM_NAME",
    "WM_CLASS",
    "WM_STATE",
    "WM_CHANGE_STATE",
    "UTF8_STRING",
    "STRING",
    "CARDINAL",
    "WINDOW",
    "ATOM",
    "COMPOUND_TEXT",
    "_NET_SUPPORTED",
    "_NET_CLIENT_LIST",
    "_NET_CLIENT_LIST_STACKING",
    "_NET_ACTIVE_WINDOW",
    "_NET_CURRENT_DESKTOP",
    "_NET_NUMBER_OF_DESKTOPS",
    "_NET_DESKTOP_NAMES",
    "_NET_WORKAREA",
    "_NET_WM_NAME",
    "_NET_WM_VISIBLE_NAME",
    "_NET_WM_PID",
    "_NET_WM_WINDOW_TYPE",
    "_NET_WM_WINDOW_TYPE_NORMAL",
    "_NET_WM_WINDOW_TYPE_DESKTOP",
    "_NET_WM_WINDOW_TYPE_DOCK",
    "_NET_WM_WINDOW_TYPE_DIALOG",
    "_NET_WM_WINDOW_TYPE_TOOLBAR",
    "_NET_WM_WINDOW_TYPE_UTILITY",
    "_NET_WM_WINDOW_TYPE_SPLASH",
    "_NET_WM_WINDOW_TYPE_NOTIFICATION",
    "_NET_WM_WINDOW_TYPE_MENU",
    "_NET_WM_DESKTOP",
    "_NET_WM_STATE",
    "_NET_WM_STATE_ABOVE",
    "_NET_WM_STATE_BELOW",
    "_NET_WM_STATE_STICKY",
    "_NET_WM_STATE_HIDDEN",
    "_NET_WM_STATE_FOCUSED",
    "_NET_WM_STRUT",
    "_NET_WM_STRUT_PARTIAL",
    "_NET_SYSTEM_TRAY_S0",
    "_XEMBED",
];

/// X11 server error packet (32 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct X11ErrorPacket {
    pub code: u8,
    pub sequence: u16,
    pub resource_id: u32,
    pub minor_opcode: u16,
    pub major_opcode: u8,
}

impl X11ErrorPacket {
    pub fn name(&self) -> &'static str {
        match self.code {
            1 => "BadRequest",
            2 => "BadValue",
            3 => "BadWindow",
            4 => "BadPixmap",
            5 => "BadAtom",
            6 => "BadCursor",
            7 => "BadFont",
            8 => "BadMatch",
            9 => "BadDrawable",
            10 => "BadAccess",
            11 => "BadAlloc",
            12 => "BadColormap",
            13 => "BadGContext",
            14 => "BadIDChoice",
            15 => "BadName",
            16 => "BadLength",
            17 => "BadImplementation",
            _ => "UnknownError",
        }
    }
}

impl fmt::Display for X11ErrorPacket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({}) for request {}:{}, resource 0x{:08x}",
            self.name(),
            self.code,
            self.major_opcode,
            self.minor_opcode,
            self.resource_id
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct X11Auth {
    pub name: String,
    pub data: Vec<u8>,
}

/// One parsed entry from `~/.Xauthority`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XAuthEntry {
    pub family: u16,
    pub address: Vec<u8>,
    pub display: String,
    pub name: String,
    pub data: Vec<u8>,
}

/// Parse binary `Xauthority` data.
pub fn parse_xauthority(bytes: &[u8]) -> Result<Vec<XAuthEntry>, X11Error> {
    let mut cursor = Cursor::new(bytes);
    let mut entries = Vec::new();
    while cursor.remaining() > 0 {
        let family = cursor.u16_be()?;
        let address = cursor.length_prefixed_u16_be()?;
        let display = cursor.length_prefixed_u16_be()?;
        let name = cursor.length_prefixed_u16_be()?;
        let data = cursor.length_prefixed_u16_be()?;
        entries.push(XAuthEntry {
            family,
            address: address.to_vec(),
            display: String::from_utf8_lossy(display).into_owned(),
            name: String::from_utf8_lossy(name).into_owned(),
            data: data.to_vec(),
        });
    }
    Ok(entries)
}

impl<'a> Cursor<'a> {
    fn length_prefixed_u16_be(&mut self) -> Result<&'a [u8], X11Error> {
        let len = self.u16_be()? as usize;
        self.take(len)
    }
}

/// Resolve the authority file path (`$XAUTHORITY`, else `$HOME/.Xauthority`).
pub fn default_authority_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("XAUTHORITY") {
        if !path.is_empty() {
            return Some(PathBuf::from(path));
        }
    }
    let home = std::env::var_os("HOME")?;
    if home.is_empty() {
        return None;
    }
    Some(PathBuf::from(home).join(".Xauthority"))
}

/// Read `Xauthority` from disk and pick a cookie for `display_number`.
pub fn load_auth(
    authority_path: Option<&Path>,
    display_number: u16,
) -> Result<Option<X11Auth>, X11Error> {
    let owned;
    let path = match authority_path {
        Some(path) => Some(path),
        None => {
            owned = default_authority_path();
            owned.as_deref()
        }
    };
    let Some(path) = path else {
        return Ok(None);
    };
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(X11Error::Io(err)),
    };
    let entries = parse_xauthority(&bytes)?;
    let wanted_display = display_number.to_string();
    let mut fallback = None;
    for entry in entries {
        if entry.display != wanted_display {
            continue;
        }
        let auth = X11Auth {
            name: entry.name.clone(),
            data: entry.data,
        };
        if entry.name == "MIT-MAGIC-COOKIE-1" {
            return Ok(Some(auth));
        }
        if fallback.is_none() {
            fallback = Some(auth);
        }
    }
    Ok(fallback)
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], X11Error> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| X11Error::InvalidProtocol("offset overflow".into()))?;
        if end > self.data.len() {
            return Err(X11Error::InvalidProtocol(format!(
                "truncated X11 data: need {len} bytes at offset {}, have {}",
                self.pos,
                self.data.len()
            )));
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn skip(&mut self, len: usize) -> Result<(), X11Error> {
        self.take(len).map(|_| ())
    }

    fn u8(&mut self) -> Result<u8, X11Error> {
        Ok(self.take(1)?[0])
    }

    fn u16_le(&mut self) -> Result<u16, X11Error> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn i16_le(&mut self) -> Result<i16, X11Error> {
        let bytes = self.take(2)?;
        Ok(i16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32_le(&mut self) -> Result<u32, X11Error> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u16_be(&mut self) -> Result<u16, X11Error> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }
}

fn pad4(len: usize) -> usize {
    (4 - (len % 4)) % 4
}

fn push_u16_le(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_i16_le(out: &mut Vec<u8>, value: i16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32_le(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn finish_request(out: &mut Vec<u8>) -> Result<Vec<u8>, X11Error> {
    if out.len() < 4 || out.len() % 4 != 0 {
        return Err(X11Error::InvalidProtocol(
            "request length is not a multiple of four".into(),
        ));
    }
    let words = out.len() / 4;
    if words > u16::MAX as usize {
        return Err(X11Error::InvalidProtocol(
            "request exceeds X11 maximum length".into(),
        ));
    }
    out[2..4].copy_from_slice(&(words as u16).to_le_bytes());
    Ok(std::mem::take(out))
}

/// Encode the initial connection setup request.
pub fn encode_setup_request(auth: Option<&X11Auth>) -> Vec<u8> {
    let name = auth.map(|a| a.name.as_bytes()).unwrap_or(&[]);
    let data = auth.map(|a| a.data.as_slice()).unwrap_or(&[]);
    let mut out = Vec::with_capacity(12 + name.len() + data.len() + 8);
    out.push(b'l');
    out.push(0);
    push_u16_le(&mut out, 11);
    push_u16_le(&mut out, 0);
    push_u16_le(&mut out, name.len().min(u16::MAX as usize) as u16);
    push_u16_le(&mut out, data.len().min(u16::MAX as usize) as u16);
    push_u16_le(&mut out, 0);
    out.extend_from_slice(&name[..name.len().min(u16::MAX as usize)]);
    out.resize(out.len() + pad4(name.len().min(u16::MAX as usize)), 0);
    out.extend_from_slice(&data[..data.len().min(u16::MAX as usize)]);
    out.resize(out.len() + pad4(data.len().min(u16::MAX as usize)), 0);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct X11PixmapFormat {
    pub depth: u8,
    pub bits_per_pixel: u8,
    pub scanline_pad: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct X11Visual {
    pub id: VisualId,
    pub class: u8,
    pub bits_per_rgb: u8,
    pub colormap_entries: u16,
    pub red_mask: u32,
    pub green_mask: u32,
    pub blue_mask: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct X11Depth {
    pub depth: u8,
    pub visuals: Vec<X11Visual>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct X11Screen {
    pub number: usize,
    pub root: Window,
    pub colormap: u32,
    pub white_pixel: u32,
    pub black_pixel: u32,
    pub input_masks: u32,
    pub width: u16,
    pub height: u16,
    pub width_mm: u16,
    pub height_mm: u16,
    pub min_installed_maps: u16,
    pub max_installed_maps: u16,
    pub root_visual: VisualId,
    pub backing_stores: u8,
    pub save_unders: bool,
    pub root_depth: u8,
    pub depths: Vec<X11Depth>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct X11Setup {
    pub protocol_major: u16,
    pub protocol_minor: u16,
    pub release: u32,
    pub resource_id_base: u32,
    pub resource_id_mask: u32,
    pub motion_buffer_size: u32,
    pub vendor: String,
    pub max_request_length: u16,
    pub image_byte_order: u8,
    pub bitmap_format_bit_order: u8,
    pub bitmap_scanline_unit: u8,
    pub bitmap_scanline_pad: u8,
    pub min_keycode: u8,
    pub max_keycode: u8,
    pub screens: Vec<X11Screen>,
    pub formats: Vec<X11PixmapFormat>,
}

impl X11Setup {
    /// Maximum request length in bytes (`max-request-length` is in 4-byte
    /// units).
    pub fn max_request_bytes(&self) -> usize {
        self.max_request_length as usize * 4
    }

    /// Primary screen (index 0) root window.
    pub fn root(&self) -> Option<Window> {
        self.screens.first().map(|screen| screen.root)
    }
}

/// Decode the setup response packet (success, failed or authenticate).
pub fn parse_setup_reply(packet: &[u8]) -> Result<X11Setup, X11Error> {
    if packet.len() < 8 {
        return Err(X11Error::InvalidProtocol(
            "setup reply shorter than 8 bytes".into(),
        ));
    }
    let status = packet[0];
    let reason_len = packet[1] as usize;
    let additional_words = u16::from_le_bytes([packet[6], packet[7]]) as usize;
    let total = 8usize
        .checked_add(
            additional_words
                .checked_mul(4)
                .ok_or_else(|| X11Error::InvalidProtocol("setup length overflow".into()))?,
        )
        .ok_or_else(|| X11Error::InvalidProtocol("setup length overflow".into()))?;
    if packet.len() < total {
        return Err(X11Error::InvalidProtocol(format!(
            "setup reply truncated: declared {total} bytes, got {}",
            packet.len()
        )));
    }
    if status != 1 {
        let end = (8 + reason_len).min(packet.len());
        let reason = String::from_utf8_lossy(&packet[8..end]).into_owned();
        return Err(X11Error::SetupFailed(if reason.is_empty() {
            if status == 2 {
                "additional authentication required".into()
            } else {
                "server refused connection".into()
            }
        } else {
            reason
        }));
    }
    let protocol_major = u16::from_le_bytes([packet[2], packet[3]]);
    let protocol_minor = u16::from_le_bytes([packet[4], packet[5]]);
    let body = &packet[8..total];
    let mut cursor = Cursor::new(body);
    let release = cursor.u32_le()?;
    let resource_id_base = cursor.u32_le()?;
    let resource_id_mask = cursor.u32_le()?;
    let motion_buffer_size = cursor.u32_le()?;
    let vendor_len = cursor.u16_le()? as usize;
    let max_request_length = cursor.u16_le()?;
    let number_of_screens = cursor.u8()? as usize;
    let number_of_formats = cursor.u8()? as usize;
    let image_byte_order = cursor.u8()?;
    let bitmap_format_bit_order = cursor.u8()?;
    let bitmap_scanline_unit = cursor.u8()?;
    let bitmap_scanline_pad = cursor.u8()?;
    let min_keycode = cursor.u8()?;
    let max_keycode = cursor.u8()?;
    cursor.skip(4)?;
    let vendor_bytes = cursor.take(vendor_len)?;
    let vendor = String::from_utf8_lossy(vendor_bytes).into_owned();
    cursor.skip(pad4(vendor_len))?;
    let mut formats = Vec::with_capacity(number_of_formats);
    for _ in 0..number_of_formats {
        let depth = cursor.u8()?;
        let bits_per_pixel = cursor.u8()?;
        let scanline_pad = cursor.u8()?;
        cursor.skip(5)?;
        formats.push(X11PixmapFormat {
            depth,
            bits_per_pixel,
            scanline_pad,
        });
    }
    let mut screens = Vec::with_capacity(number_of_screens);
    for number in 0..number_of_screens {
        let root = cursor.u32_le()?;
        let colormap = cursor.u32_le()?;
        let white_pixel = cursor.u32_le()?;
        let black_pixel = cursor.u32_le()?;
        let input_masks = cursor.u32_le()?;
        let width = cursor.u16_le()?;
        let height = cursor.u16_le()?;
        let width_mm = cursor.u16_le()?;
        let height_mm = cursor.u16_le()?;
        let min_installed_maps = cursor.u16_le()?;
        let max_installed_maps = cursor.u16_le()?;
        let root_visual = cursor.u32_le()?;
        let backing_stores = cursor.u8()?;
        let save_unders = cursor.u8()? != 0;
        let root_depth = cursor.u8()?;
        let number_of_depths = cursor.u8()? as usize;
        let mut depths = Vec::with_capacity(number_of_depths);
        for _ in 0..number_of_depths {
            let depth = cursor.u8()?;
            cursor.skip(1)?;
            let number_of_visuals = cursor.u16_le()? as usize;
            cursor.skip(4)?;
            let mut visuals = Vec::with_capacity(number_of_visuals);
            for _ in 0..number_of_visuals {
                let id = cursor.u32_le()?;
                let class = cursor.u8()?;
                let bits_per_rgb = cursor.u8()?;
                let colormap_entries = cursor.u16_le()?;
                let red_mask = cursor.u32_le()?;
                let green_mask = cursor.u32_le()?;
                let blue_mask = cursor.u32_le()?;
                cursor.skip(4)?;
                visuals.push(X11Visual {
                    id,
                    class,
                    bits_per_rgb,
                    colormap_entries,
                    red_mask,
                    green_mask,
                    blue_mask,
                });
            }
            depths.push(X11Depth { depth, visuals });
        }
        screens.push(X11Screen {
            number,
            root,
            colormap,
            white_pixel,
            black_pixel,
            input_masks,
            width,
            height,
            width_mm,
            height_mm,
            min_installed_maps,
            max_installed_maps,
            root_visual,
            backing_stores,
            save_unders,
            root_depth,
            depths,
        });
    }
    Ok(X11Setup {
        protocol_major,
        protocol_minor,
        release,
        resource_id_base,
        resource_id_mask,
        motion_buffer_size,
        vendor,
        max_request_length,
        image_byte_order,
        bitmap_format_bit_order,
        bitmap_scanline_unit,
        bitmap_scanline_pad,
        min_keycode,
        max_keycode,
        screens,
        formats,
    })
}

// ---------------------------------------------------------------------------
// Core request encoders
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateWindow {
    pub parent: Window,
    pub window: Window,
    pub depth: u8,
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
    pub border_width: u16,
    pub class: u16,
    pub visual: VisualId,
    pub value_mask: u32,
    pub values: Vec<u32>,
}

impl CreateWindow {
    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        check_values(self.value_mask, &self.values)?;
        let mut out = Vec::with_capacity(32 + self.values.len() * 4);
        out.push(OP_CREATE_WINDOW);
        out.push(self.depth);
        push_u16_le(&mut out, 0);
        push_u32_le(&mut out, self.window);
        push_u32_le(&mut out, self.parent);
        push_i16_le(&mut out, self.x);
        push_i16_le(&mut out, self.y);
        push_u16_le(&mut out, self.width);
        push_u16_le(&mut out, self.height);
        push_u16_le(&mut out, self.border_width);
        push_u16_le(&mut out, self.class);
        push_u32_le(&mut out, self.visual);
        push_u32_le(&mut out, self.value_mask);
        for value in &self.values {
            push_u32_le(&mut out, *value);
        }
        finish_request(&mut out)
    }
}

fn check_values(mask: u32, values: &[u32]) -> Result<(), X11Error> {
    let expected = mask.count_ones() as usize;
    if values.len() != expected {
        return Err(X11Error::InvalidProtocol(format!(
            "value mask has {expected} bits but {} values were supplied",
            values.len()
        )));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeWindowAttributes {
    pub window: Window,
    pub value_mask: u32,
    pub values: Vec<u32>,
}

impl ChangeWindowAttributes {
    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        check_values(self.value_mask, &self.values)?;
        let mut out = Vec::with_capacity(12 + self.values.len() * 4);
        out.push(OP_CHANGE_WINDOW_ATTRIBUTES);
        out.push(0);
        push_u16_le(&mut out, 0);
        push_u32_le(&mut out, self.window);
        push_u32_le(&mut out, self.value_mask);
        for value in &self.values {
            push_u32_le(&mut out, *value);
        }
        finish_request(&mut out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigureWindow {
    pub window: Window,
    pub value_mask: u16,
    pub values: Vec<u32>,
}

impl ConfigureWindow {
    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        let expected = self.value_mask.count_ones() as usize;
        if self.values.len() != expected {
            return Err(X11Error::InvalidProtocol(format!(
                "configure mask has {expected} bits but {} values were supplied",
                self.values.len()
            )));
        }
        let mut out = Vec::with_capacity(12 + self.values.len() * 4);
        out.push(OP_CONFIGURE_WINDOW);
        out.push(0);
        push_u16_le(&mut out, 0);
        push_u32_le(&mut out, self.window);
        push_u16_le(&mut out, self.value_mask);
        push_u16_le(&mut out, 0);
        for value in &self.values {
            push_u32_le(&mut out, *value);
        }
        finish_request(&mut out)
    }

    /// Configure x/y/width/height in mask order.
    pub fn geometry(window: Window, x: i16, y: i16, width: u16, height: u16) -> Self {
        Self {
            window,
            value_mask: CONFIG_X | CONFIG_Y | CONFIG_WIDTH | CONFIG_HEIGHT,
            values: vec![
                (x as i16) as u16 as u32,
                (y as i16) as u16 as u32,
                width as u32,
                height as u32,
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimpleRequest {
    pub opcode: u8,
    pub window: Window,
}

impl SimpleRequest {
    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        let mut out = Vec::with_capacity(8);
        out.push(self.opcode);
        out.push(0);
        push_u16_le(&mut out, 0);
        push_u32_le(&mut out, self.window);
        finish_request(&mut out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetGeometry {
    pub drawable: Drawable,
}

impl GetGeometry {
    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        let mut out = Vec::with_capacity(8);
        out.push(OP_GET_GEOMETRY);
        out.push(0);
        push_u16_le(&mut out, 0);
        push_u32_le(&mut out, self.drawable);
        finish_request(&mut out)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowClass {
    CopyFromParent,
    InputOutput,
    InputOnly,
}

impl WindowClass {
    pub fn as_u16(self) -> u16 {
        match self {
            WindowClass::CopyFromParent => WINDOW_CLASS_COPY_FROM_PARENT,
            WindowClass::InputOutput => WINDOW_CLASS_INPUT_OUTPUT,
            WindowClass::InputOnly => WINDOW_CLASS_INPUT_ONLY,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InternAtom {
    pub name: String,
    pub only_if_exists: bool,
}

impl InternAtom {
    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        let name = self.name.as_bytes();
        if name.len() > u16::MAX as usize {
            return Err(X11Error::InvalidProtocol("atom name too long".into()));
        }
        let mut out = Vec::with_capacity(8 + name.len() + pad4(name.len()));
        out.push(OP_INTERN_ATOM);
        out.push(u8::from(self.only_if_exists));
        push_u16_le(&mut out, 0);
        push_u16_le(&mut out, name.len() as u16);
        push_u16_le(&mut out, 0);
        out.extend_from_slice(name);
        out.resize(out.len() + pad4(name.len()), 0);
        finish_request(&mut out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetAtomName {
    pub atom: Atom,
}

impl GetAtomName {
    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        let mut out = Vec::with_capacity(8);
        out.push(OP_GET_ATOM_NAME);
        out.push(0);
        push_u16_le(&mut out, 0);
        push_u32_le(&mut out, self.atom);
        finish_request(&mut out)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertyMode {
    Replace,
    Prepend,
    Append,
}

impl PropertyMode {
    pub fn as_u8(self) -> u8 {
        match self {
            PropertyMode::Replace => 0,
            PropertyMode::Prepend => 1,
            PropertyMode::Append => 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeProperty {
    pub window: Window,
    pub property: Atom,
    pub type_: Atom,
    pub format: u8,
    pub mode: PropertyMode,
    pub data: Vec<u8>,
}

impl ChangeProperty {
    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        if !matches!(self.format, 8 | 16 | 32) {
            return Err(X11Error::InvalidProtocol(format!(
                "invalid property format {}",
                self.format
            )));
        }
        let unit = self.format as usize / 8;
        if self.data.len() % unit != 0 {
            return Err(X11Error::InvalidProtocol(
                "property data length is not aligned to its format".into(),
            ));
        }
        let elements = self.data.len() / unit;
        if elements > u32::MAX as usize {
            return Err(X11Error::InvalidProtocol("property too long".into()));
        }
        let padded = self.data.len() + pad4(self.data.len());
        let mut out = Vec::with_capacity(24 + padded);
        out.push(OP_CHANGE_PROPERTY);
        out.push(self.mode.as_u8());
        push_u16_le(&mut out, 0);
        push_u32_le(&mut out, self.window);
        push_u32_le(&mut out, self.property);
        push_u32_le(&mut out, self.type_);
        out.push(self.format);
        out.extend_from_slice(&[0, 0, 0]);
        push_u32_le(&mut out, elements as u32);
        out.extend_from_slice(&self.data);
        out.resize(out.len() + pad4(self.data.len()), 0);
        finish_request(&mut out)
    }

    pub fn string(
        window: Window,
        property: Atom,
        type_: Atom,
        mode: PropertyMode,
        text: &str,
    ) -> Self {
        Self {
            window,
            property,
            type_,
            format: 8,
            mode,
            data: text.as_bytes().to_vec(),
        }
    }

    pub fn u32_list(window: Window, property: Atom, type_: Atom, values: &[u32]) -> Self {
        let mut data = Vec::with_capacity(values.len() * 4);
        for value in values {
            data.extend_from_slice(&value.to_le_bytes());
        }
        Self {
            window,
            property,
            type_,
            format: 32,
            mode: PropertyMode::Replace,
            data,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetProperty {
    pub window: Window,
    pub property: Atom,
    pub type_: Atom,
    pub delete: bool,
    pub long_offset: u32,
    pub long_length: u32,
}

impl GetProperty {
    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        let mut out = Vec::with_capacity(24);
        out.push(OP_GET_PROPERTY);
        out.push(u8::from(self.delete));
        push_u16_le(&mut out, 0);
        push_u32_le(&mut out, self.window);
        push_u32_le(&mut out, self.property);
        push_u32_le(&mut out, self.type_);
        push_u32_le(&mut out, self.long_offset);
        push_u32_le(&mut out, self.long_length);
        finish_request(&mut out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendEvent {
    pub destination: Window,
    pub event_mask: u32,
    pub propagate: bool,
    pub event: [u8; 32],
}

impl SendEvent {
    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        let mut out = Vec::with_capacity(44);
        out.push(OP_SEND_EVENT);
        out.push(u8::from(self.propagate));
        push_u16_le(&mut out, 0);
        push_u32_le(&mut out, self.destination);
        push_u32_le(&mut out, self.event_mask);
        out.extend_from_slice(&self.event);
        finish_request(&mut out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetSelectionOwner {
    pub owner: Window,
    pub selection: Atom,
    pub time: u32,
}

impl SetSelectionOwner {
    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        let mut out = Vec::with_capacity(16);
        out.push(OP_SET_SELECTION_OWNER);
        out.push(0);
        push_u16_le(&mut out, 0);
        push_u32_le(&mut out, self.owner);
        push_u32_le(&mut out, self.selection);
        push_u32_le(&mut out, self.time);
        finish_request(&mut out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetSelectionOwner {
    pub selection: Atom,
}

impl GetSelectionOwner {
    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        let mut out = Vec::with_capacity(8);
        out.push(OP_GET_SELECTION_OWNER);
        out.push(0);
        push_u16_le(&mut out, 0);
        push_u32_le(&mut out, self.selection);
        finish_request(&mut out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertSelection {
    pub requestor: Window,
    pub selection: Atom,
    pub target: Atom,
    pub property: Atom,
    pub time: u32,
}

impl ConvertSelection {
    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        let mut out = Vec::with_capacity(24);
        out.push(OP_CONVERT_SELECTION);
        out.push(0);
        push_u16_le(&mut out, 0);
        push_u32_le(&mut out, self.requestor);
        push_u32_le(&mut out, self.selection);
        push_u32_le(&mut out, self.target);
        push_u32_le(&mut out, self.property);
        push_u32_le(&mut out, self.time);
        finish_request(&mut out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetInputFocus;

impl GetInputFocus {
    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        finish_request(&mut vec![OP_GET_INPUT_FOCUS, 0, 0, 0])
    }
}

/// `GetKeyboardMapping` request (opcode 101).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GetKeyboardMapping {
    pub first_keycode: u8,
    pub count: u8,
}

impl GetKeyboardMapping {
    pub fn new(first_keycode: u8, count: u8) -> Self {
        Self {
            first_keycode,
            count,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        finish_request(&mut vec![OP_GET_KEYBOARD_MAPPING, self.first_keycode, 2, 0, self.count, 0, 0, 0])
    }
}

/// `GetModifierMapping` request (opcode 118).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GetModifierMapping;

impl GetModifierMapping {
    pub fn encode(&self) -> Result<Vec<u8>, X11Error> {
        finish_request(&mut vec![OP_GET_MODIFIER_MAPPING, 0, 0, 0])
    }
}

/// Decoded `GetKeyboardMapping` reply: `keysyms_per_keycode` keysyms per
/// keycode, starting at `first_keycode`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyboardMappingReply {
    pub keysyms_per_keycode: u8,
    pub keysyms: Vec<u32>,
}

pub fn parse_keyboard_mapping_reply(
    packet: &[u8],
    _first_keycode: u8,
    count: u8,
) -> Result<KeyboardMappingReply, X11Error> {
    check_reply_packet(packet, 32)?;
    let keysyms_per_keycode = packet[1];
    let expected = (keysyms_per_keycode as usize)
        .checked_mul(count as usize)
        .ok_or_else(|| X11Error::InvalidProtocol("keyboard mapping length overflow".into()))?;
    if expected > 1_000_000 {
        return Err(X11Error::InvalidProtocol(
            "keyboard mapping reply too large".into(),
        ));
    }
    // Reply: 24 bytes unused after the 8-byte header, then the keysym list.
    let mut c = Cursor::new(&packet[8..]);
    c.skip(24)?;
    let mut keysyms = Vec::with_capacity(expected);
    for _ in 0..expected {
        keysyms.push(c.u32_le()?);
    }
    Ok(KeyboardMappingReply {
        keysyms_per_keycode,
        keysyms,
    })
}

/// Decoded `GetModifierMapping` reply: 8 modifier slots (Shift, Lock,
/// Control, Mod1..Mod5), `keycodes_per_modifier` keycodes each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModifierMappingReply {
    pub keycodes_per_modifier: u8,
    /// `keycodes[modifier_row][index]`; row 0=Shift, 1=Lock, 2=Control,
    /// 3=Mod1, 4=Mod2, 5=Mod3, 6=Mod4, 7=Mod5.
    pub rows: [[u8; 8]; 8],
}

pub fn parse_modifier_mapping_reply(packet: &[u8]) -> Result<ModifierMappingReply, X11Error> {
    check_reply_packet(packet, 32)?;
    let keycodes_per_modifier = packet[1];
    if keycodes_per_modifier > 64 {
        return Err(X11Error::InvalidProtocol(
            "modifier mapping keycodes_per_modifier out of bounds".into(),
        ));
    }
    let mut rows = [[0u8; 8]; 8];
    // Reply: 24 bytes unused after the 8-byte header, then 8n keycodes.
    let mut c = Cursor::new(&packet[8..]);
    c.skip(24)?;
    for row in rows.iter_mut() {
        for slot in row.iter_mut() {
            *slot = c.u8()?;
        }
    }
    Ok(ModifierMappingReply {
        keycodes_per_modifier,
        rows,
    })
}

// ---------------------------------------------------------------------------
// Reply decoders
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeometryReply {
    pub depth: u8,
    pub root: Window,
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
    pub border_width: u16,
}

pub fn parse_geometry_reply(packet: &[u8]) -> Result<GeometryReply, X11Error> {
    check_reply_packet(packet, 32)?;
    let mut cursor = Cursor::new(&packet[8..]);
    let depth = packet[1];
    let root = cursor.u32_le()?;
    let x = cursor.i16_le()?;
    let y = cursor.i16_le()?;
    let width = cursor.u16_le()?;
    let height = cursor.u16_le()?;
    let border_width = cursor.u16_le()?;
    Ok(GeometryReply {
        depth,
        root,
        x,
        y,
        width,
        height,
        border_width,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InternAtomReply {
    pub atom: Atom,
}

pub fn parse_intern_atom_reply(packet: &[u8]) -> Result<InternAtomReply, X11Error> {
    check_reply_packet(packet, 32)?;
    let atom = u32::from_le_bytes([packet[8], packet[9], packet[10], packet[11]]);
    Ok(InternAtomReply { atom })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetAtomNameReply {
    pub name: String,
}

pub fn parse_get_atom_name_reply(packet: &[u8]) -> Result<GetAtomNameReply, X11Error> {
    check_reply_packet(packet, 32)?;
    let len = u16::from_le_bytes([packet[8], packet[9]]) as usize;
    let total = packet.len();
    if 32 + len > total {
        return Err(X11Error::InvalidProtocol(
            "atom name reply truncated".into(),
        ));
    }
    let end = 32 + len;
    let name = String::from_utf8_lossy(&packet[32..end]).into_owned();
    Ok(GetAtomNameReply { name })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyReply {
    pub type_: Atom,
    pub format: u8,
    pub bytes_after: u32,
    pub value: Vec<u8>,
}

pub fn parse_get_property_reply(packet: &[u8]) -> Result<PropertyReply, X11Error> {
    check_reply_packet(packet, 32)?;
    let format = packet[1];
    let type_ = u32::from_le_bytes([packet[8], packet[9], packet[10], packet[11]]);
    let bytes_after = u32::from_le_bytes([packet[12], packet[13], packet[14], packet[15]]);
    let value_len = u32::from_le_bytes([packet[16], packet[17], packet[18], packet[19]]) as usize;
    let unit = match format {
        0 => 0,
        8 => 1,
        16 => 2,
        32 => 4,
        other => {
            return Err(X11Error::InvalidProtocol(format!(
                "invalid property reply format {other}"
            )));
        }
    };
    let byte_len = value_len
        .checked_mul(unit)
        .ok_or_else(|| X11Error::InvalidProtocol("property reply length overflow".into()))?;
    if 32 + byte_len > packet.len() {
        return Err(X11Error::InvalidProtocol(
            "property reply value exceeds packet".into(),
        ));
    }
    Ok(PropertyReply {
        type_,
        format,
        bytes_after,
        value: packet[32..32 + byte_len].to_vec(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputFocusReply {
    pub focus: Window,
    pub revert_to: u8,
}

pub fn parse_input_focus_reply(packet: &[u8]) -> Result<InputFocusReply, X11Error> {
    check_reply_packet(packet, 32)?;
    Ok(InputFocusReply {
        focus: u32::from_le_bytes([packet[8], packet[9], packet[10], packet[11]]),
        revert_to: packet[1],
    })
}

fn check_reply_packet(packet: &[u8], min_len: usize) -> Result<(), X11Error> {
    if packet.len() < min_len {
        return Err(X11Error::InvalidProtocol(format!(
            "reply too short: {} bytes (minimum {min_len})",
            packet.len()
        )));
    }
    if packet[0] != REPLY_PACKET {
        return Err(X11Error::UnexpectedPacket(packet[0]));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Packet/event decoding
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertyState {
    NewValue,
    Delete,
    Unknown(u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum X11Event {
    ConfigureNotify {
        event: Window,
        window: Window,
        above_sibling: Window,
        x: i16,
        y: i16,
        width: u16,
        height: u16,
        border_width: u16,
        override_redirect: bool,
    },
    MapNotify {
        event: Window,
        window: Window,
        override_redirect: bool,
    },
    UnmapNotify {
        event: Window,
        window: Window,
        from_configure: bool,
    },
    DestroyNotify {
        event: Window,
        window: Window,
    },
    PropertyNotify {
        window: Window,
        atom: Atom,
        time: u32,
        state: PropertyState,
    },
    ClientMessage {
        window: Window,
        format: u8,
        message_type: Atom,
        data: [u8; 20],
    },
    Expose {
        window: Window,
        x: u16,
        y: u16,
        width: u16,
        height: u16,
        count: u16,
    },
    KeyPress {
        keycode: u8,
        time: u32,
        root: Window,
        event: Window,
        child: Window,
        root_x: i16,
        root_y: i16,
        event_x: i16,
        event_y: i16,
        state: u16,
    },
    KeyRelease {
        keycode: u8,
        time: u32,
        root: Window,
        event: Window,
        child: Window,
        root_x: i16,
        root_y: i16,
        event_x: i16,
        event_y: i16,
        state: u16,
    },
    ButtonPress {
        button: u8,
        time: u32,
        root: Window,
        event: Window,
        child: Window,
        root_x: i16,
        root_y: i16,
        event_x: i16,
        event_y: i16,
        state: u16,
    },
    ButtonRelease {
        button: u8,
        time: u32,
        root: Window,
        event: Window,
        child: Window,
        root_x: i16,
        root_y: i16,
        event_x: i16,
        event_y: i16,
        state: u16,
    },
    MotionNotify {
        time: u32,
        root: Window,
        event: Window,
        child: Window,
        root_x: i16,
        root_y: i16,
        event_x: i16,
        event_y: i16,
        state: u16,
    },
    EnterNotify {
        detail: u8,
        time: u32,
        root: Window,
        event: Window,
        child: Window,
        root_x: i16,
        root_y: i16,
        event_x: i16,
        event_y: i16,
        state: u16,
        mode: u8,
    },
    LeaveNotify {
        detail: u8,
        time: u32,
        root: Window,
        event: Window,
        child: Window,
        root_x: i16,
        root_y: i16,
        event_x: i16,
        event_y: i16,
        state: u16,
        mode: u8,
    },
    FocusIn {
        event: Window,
        detail: u8,
        mode: u8,
    },
    FocusOut {
        event: Window,
        detail: u8,
        mode: u8,
    },
    CreateNotify {
        parent: Window,
        window: Window,
        x: i16,
        y: i16,
        width: u16,
        height: u16,
        border_width: u16,
        override_redirect: bool,
    },
    MapRequest {
        parent: Window,
        window: Window,
    },
    ConfigureRequest {
        parent: Window,
        window: Window,
        x: i16,
        y: i16,
        width: u16,
        height: u16,
        border_width: u16,
        value_mask: u16,
    },
    MappingNotify {
        request: u8,
        first_keycode: u8,
        count: u8,
    },
    SelectionClear {
        owner: Window,
        selection: Atom,
        time: u32,
    },
    SelectionRequest {
        owner: Window,
        requestor: Window,
        selection: Atom,
        target: Atom,
        property: Atom,
        time: u32,
    },
    SelectionNotify {
        requestor: Window,
        selection: Atom,
        target: Atom,
        property: Atom,
        time: u32,
    },
    /// X11 GenericEvent (type 35), used by XInput2 raw input.
    GenericEvent {
        extension: u8,
        evtype: u16,
        device_id: u16,
        data: Vec<u8>,
    },
    /// Unknown extension event carrying its raw payload for opt-in handlers.
    ExtensionEvent {
        code: u8,
        detail: u8,
        data: Vec<u8>,
    },
    Unknown {
        code: u8,
        send_event: bool,
        sequence: u16,
    },
}

impl X11Event {
    pub fn as_client_message(&self) -> Option<ClientMessageEvent> {
        match self {
            X11Event::ClientMessage {
                window,
                format,
                message_type,
                data,
            } => Some(ClientMessageEvent {
                window: *window,
                format: *format,
                message_type: *message_type,
                data: *data,
            }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientMessageEvent {
    pub window: Window,
    pub format: u8,
    pub message_type: Atom,
    pub data: [u8; 20],
}

impl ClientMessageEvent {
    pub fn long(&self, index: usize) -> u32 {
        if index >= 5 {
            return 0;
        }
        let offset = index * 4;
        u32::from_le_bytes([
            self.data[offset],
            self.data[offset + 1],
            self.data[offset + 2],
            self.data[offset + 3],
        ])
    }

    pub fn shorts(&self) -> [u16; 10] {
        let mut out = [0u16; 10];
        for (index, slot) in out.iter_mut().enumerate() {
            let offset = index * 2;
            *slot = u16::from_le_bytes([self.data[offset], self.data[offset + 1]]);
        }
        out
    }
}

/// Decoded non-setup X11 packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum X11Packet {
    Reply {
        sequence: u16,
        data: Vec<u8>,
    },
    Error {
        sequence: u16,
        error: X11ErrorPacket,
    },
    Event {
        sequence: u16,
        send_event: bool,
        event: X11Event,
    },
}

impl X11Packet {
    pub fn sequence(&self) -> u16 {
        match self {
            X11Packet::Reply { sequence, .. } => *sequence,
            X11Packet::Error { sequence, .. } => *sequence,
            X11Packet::Event { sequence, .. } => *sequence,
        }
    }
}

/// Determine the total wire length of a non-setup packet from a prefix that
/// contains at least 32 bytes (and at least 8 bytes for replies).
pub fn packet_total_length(prefix: &[u8]) -> Result<usize, X11Error> {
    if prefix.len() < 4 {
        return Err(X11Error::InvalidProtocol(
            "X11 packet prefix shorter than 4 bytes".into(),
        ));
    }
    match prefix[0] {
        REPLY_PACKET => {
            if prefix.len() < 8 {
                return Err(X11Error::InvalidProtocol(
                    "X11 reply prefix shorter than 8 bytes".into(),
                ));
            }
            let extra_words =
                u32::from_le_bytes([prefix[4], prefix[5], prefix[6], prefix[7]]) as usize;
            let expected =
                32usize
                    .checked_add(extra_words.checked_mul(4).ok_or_else(|| {
                        X11Error::InvalidProtocol("packet length overflow".into())
                    })?)
                    .ok_or_else(|| X11Error::InvalidProtocol("packet length overflow".into()))?;
            if expected > 16 * 1024 * 1024 {
                return Err(X11Error::InvalidProtocol(format!(
                    "X11 packet too large: {expected} bytes"
                )));
            }
            Ok(expected)
        }
        kind if kind & 0x7f == 35 => {
            // GenericEvent carries a 32-bit extra length field at bytes 4..8.
            if prefix.len() < 8 {
                return Err(X11Error::InvalidProtocol(
                    "GenericEvent prefix shorter than 8 bytes".into(),
                ));
            }
            let extra_words =
                u32::from_le_bytes([prefix[4], prefix[5], prefix[6], prefix[7]]) as usize;
            let expected =
                32usize
                    .checked_add(extra_words.checked_mul(4).ok_or_else(|| {
                        X11Error::InvalidProtocol("packet length overflow".into())
                    })?)
                    .ok_or_else(|| X11Error::InvalidProtocol("packet length overflow".into()))?;
            Ok(expected)
        }
        _ => Ok(32),
    }
}

/// Validate packet framing and decode replies, errors and common events.
pub fn decode_packet(packet: &[u8]) -> Result<X11Packet, X11Error> {
    if packet.len() < 32 {
        return Err(X11Error::InvalidProtocol(format!(
            "X11 packet too short: {} bytes",
            packet.len()
        )));
    }
    if packet.len() % 4 != 0 {
        return Err(X11Error::InvalidProtocol(
            "X11 packet length is not a multiple of four".into(),
        ));
    }
    let kind = packet[0];
    let sequence = u16::from_le_bytes([packet[2], packet[3]]);
    if kind == ERROR_PACKET {
        if packet.len() != 32 {
            return Err(X11Error::InvalidProtocol(format!(
                "X11 error packet must be 32 bytes, got {}",
                packet.len()
            )));
        }
        let error = X11ErrorPacket {
            code: packet[1],
            sequence,
            resource_id: u32::from_le_bytes([packet[4], packet[5], packet[6], packet[7]]),
            minor_opcode: u16::from_le_bytes([packet[8], packet[9]]),
            major_opcode: packet[10],
        };
        return Ok(X11Packet::Error { sequence, error });
    }
    if kind == REPLY_PACKET {
        let expected = packet_total_length(packet)?;
        if packet.len() != expected {
            return Err(X11Error::InvalidProtocol(format!(
                "X11 reply length mismatch: header says {expected}, got {}",
                packet.len()
            )));
        }
        return Ok(X11Packet::Reply {
            sequence,
            data: packet.to_vec(),
        });
    }
    let total = packet_total_length(packet)?;
    if packet.len() != total {
        return Err(X11Error::InvalidProtocol(format!(
            "X11 event length mismatch: expected {total}, got {}",
            packet.len()
        )));
    }
    let send_event = kind & 0x80 != 0;
    let code = kind & 0x7f;
    let detail = packet[1];
    let event = decode_event(code, detail, sequence, &packet[4..])?;
    Ok(X11Packet::Event {
        sequence,
        send_event,
        event,
    })
}

fn decode_event(code: u8, detail: u8, sequence: u16, p: &[u8]) -> Result<X11Event, X11Error> {
    if p.len() < 28 {
        return Err(X11Error::InvalidProtocol("event payload too short".into()));
    }
    let mut c = Cursor::new(p);
    let event = match code {
        EVENT_CONFIGURE_NOTIFY => {
            let event = c.u32_le()?;
            let window = c.u32_le()?;
            let above_sibling = c.u32_le()?;
            let x = c.i16_le()?;
            let y = c.i16_le()?;
            let width = c.u16_le()?;
            let height = c.u16_le()?;
            let border_width = c.u16_le()?;
            let override_redirect = c.u8()? != 0;
            X11Event::ConfigureNotify {
                event,
                window,
                above_sibling,
                x,
                y,
                width,
                height,
                border_width,
                override_redirect,
            }
        }
        EVENT_MAP_NOTIFY => {
            let event = c.u32_le()?;
            let window = c.u32_le()?;
            let override_redirect = c.u8()? != 0;
            X11Event::MapNotify {
                event,
                window,
                override_redirect,
            }
        }
        EVENT_UNMAP_NOTIFY => {
            let event = c.u32_le()?;
            let window = c.u32_le()?;
            let from_configure = c.u8()? != 0;
            X11Event::UnmapNotify {
                event,
                window,
                from_configure,
            }
        }
        EVENT_DESTROY_NOTIFY => {
            let event = c.u32_le()?;
            let window = c.u32_le()?;
            X11Event::DestroyNotify { event, window }
        }
        EVENT_PROPERTY_NOTIFY => {
            let window = c.u32_le()?;
            let atom = c.u32_le()?;
            let time = c.u32_le()?;
            let state = match c.u8()? {
                0 => PropertyState::NewValue,
                1 => PropertyState::Delete,
                other => PropertyState::Unknown(other),
            };
            X11Event::PropertyNotify {
                window,
                atom,
                time,
                state,
            }
        }
        EVENT_CLIENT_MESSAGE => {
            let window = c.u32_le()?;
            let message_type = c.u32_le()?;
            let mut data = [0u8; 20];
            data.copy_from_slice(c.take(20)?);
            X11Event::ClientMessage {
                window,
                format: detail,
                message_type,
                data,
            }
        }
        EVENT_EXPOSE => {
            let window = c.u32_le()?;
            let x = c.u16_le()?;
            let y = c.u16_le()?;
            let width = c.u16_le()?;
            let height = c.u16_le()?;
            let count = c.u16_le()?;
            X11Event::Expose {
                window,
                x,
                y,
                width,
                height,
                count,
            }
        }
        EVENT_KEY_PRESS | EVENT_KEY_RELEASE | EVENT_BUTTON_PRESS | EVENT_BUTTON_RELEASE
        | EVENT_MOTION_NOTIFY => {
            let time = c.u32_le()?;
            let root = c.u32_le()?;
            let event = c.u32_le()?;
            let child = c.u32_le()?;
            let root_x = c.i16_le()?;
            let root_y = c.i16_le()?;
            let event_x = c.i16_le()?;
            let event_y = c.i16_le()?;
            let state = c.u16_le()?;
            match code {
                EVENT_KEY_PRESS => X11Event::KeyPress {
                    keycode: detail,
                    time,
                    root,
                    event,
                    child,
                    root_x,
                    root_y,
                    event_x,
                    event_y,
                    state,
                },
                EVENT_KEY_RELEASE => X11Event::KeyRelease {
                    keycode: detail,
                    time,
                    root,
                    event,
                    child,
                    root_x,
                    root_y,
                    event_x,
                    event_y,
                    state,
                },
                EVENT_BUTTON_PRESS => X11Event::ButtonPress {
                    button: detail,
                    time,
                    root,
                    event,
                    child,
                    root_x,
                    root_y,
                    event_x,
                    event_y,
                    state,
                },
                EVENT_BUTTON_RELEASE => X11Event::ButtonRelease {
                    button: detail,
                    time,
                    root,
                    event,
                    child,
                    root_x,
                    root_y,
                    event_x,
                    event_y,
                    state,
                },
                _ => X11Event::MotionNotify {
                    time,
                    root,
                    event,
                    child,
                    root_x,
                    root_y,
                    event_x,
                    event_y,
                    state,
                },
            }
        }
        EVENT_ENTER_NOTIFY | EVENT_LEAVE_NOTIFY => {
            let time = c.u32_le()?;
            let root = c.u32_le()?;
            let event = c.u32_le()?;
            let child = c.u32_le()?;
            let root_x = c.i16_le()?;
            let root_y = c.i16_le()?;
            let event_x = c.i16_le()?;
            let event_y = c.i16_le()?;
            let state = c.u16_le()?;
            let mode = c.u8()?;
            if code == EVENT_ENTER_NOTIFY {
                X11Event::EnterNotify {
                    detail,
                    time,
                    root,
                    event,
                    child,
                    root_x,
                    root_y,
                    event_x,
                    event_y,
                    state,
                    mode,
                }
            } else {
                X11Event::LeaveNotify {
                    detail,
                    time,
                    root,
                    event,
                    child,
                    root_x,
                    root_y,
                    event_x,
                    event_y,
                    state,
                    mode,
                }
            }
        }
        EVENT_FOCUS_IN | EVENT_FOCUS_OUT => {
            let event = c.u32_le()?;
            let mode = c.u8()?;
            if code == EVENT_FOCUS_IN {
                X11Event::FocusIn {
                    event,
                    detail,
                    mode,
                }
            } else {
                X11Event::FocusOut {
                    event,
                    detail,
                    mode,
                }
            }
        }
        EVENT_CREATE_NOTIFY => {
            let parent = c.u32_le()?;
            let window = c.u32_le()?;
            let x = c.i16_le()?;
            let y = c.i16_le()?;
            let width = c.u16_le()?;
            let height = c.u16_le()?;
            let border_width = c.u16_le()?;
            let override_redirect = c.u8()? != 0;
            X11Event::CreateNotify {
                parent,
                window,
                x,
                y,
                width,
                height,
                border_width,
                override_redirect,
            }
        }
        EVENT_MAP_REQUEST => {
            let parent = c.u32_le()?;
            let window = c.u32_le()?;
            X11Event::MapRequest { parent, window }
        }
        EVENT_CONFIGURE_REQUEST => {
            let parent = c.u32_le()?;
            let window = c.u32_le()?;
            let x = c.i16_le()?;
            let y = c.i16_le()?;
            let width = c.u16_le()?;
            let height = c.u16_le()?;
            let border_width = c.u16_le()?;
            let value_mask = c.u16_le()?;
            X11Event::ConfigureRequest {
                parent,
                window,
                x,
                y,
                width,
                height,
                border_width,
                value_mask,
            }
        }
        EVENT_MAPPING_NOTIFY => X11Event::MappingNotify {
            request: detail,
            first_keycode: c.u8()?,
            count: c.u8()?,
        },
        EVENT_SELECTION_CLEAR => {
            let time = c.u32_le()?;
            let owner = c.u32_le()?;
            let selection = c.u32_le()?;
            X11Event::SelectionClear {
                owner,
                selection,
                time,
            }
        }
        EVENT_SELECTION_REQUEST => {
            let time = c.u32_le()?;
            let owner = c.u32_le()?;
            let requestor = c.u32_le()?;
            let selection = c.u32_le()?;
            let target = c.u32_le()?;
            let property = c.u32_le()?;
            X11Event::SelectionRequest {
                owner,
                requestor,
                selection,
                target,
                property,
                time,
            }
        }
        EVENT_SELECTION_NOTIFY => {
            let time = c.u32_le()?;
            let requestor = c.u32_le()?;
            let selection = c.u32_le()?;
            let target = c.u32_le()?;
            let property = c.u32_le()?;
            X11Event::SelectionNotify {
                requestor,
                selection,
                target,
                property,
                time,
            }
        }
        35 => {
            // GenericEvent: bytes 0..4 are the generic length field, then
            // evtype/device-id at payload offsets 4 and 6 (wire bytes 8..12).
            let extension = detail;
            let evtype = p
                .get(4..6)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .unwrap_or(0);
            let device_id = p
                .get(6..8)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .unwrap_or(0);
            let data = p.get(8..).unwrap_or(&[]).to_vec();
            X11Event::GenericEvent {
                extension,
                evtype,
                device_id,
                data,
            }
        }
        other if other >= 64 => {
            let data = p.to_vec();
            X11Event::ExtensionEvent {
                code: other,
                detail,
                data,
            }
        }
        other => X11Event::Unknown {
            code: other,
            send_event: false,
            sequence,
        },
    };
    Ok(event)
}

// ---------------------------------------------------------------------------
// Event packet encoders (useful for mock servers and tests)
// ---------------------------------------------------------------------------

fn event_packet(code: u8, detail: u8) -> [u8; 32] {
    let mut packet = [0u8; 32];
    packet[0] = code;
    packet[1] = detail;
    packet
}

fn set_u32(packet: &mut [u8; 32], offset: usize, value: u32) {
    packet[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn set_i16(packet: &mut [u8; 32], offset: usize, value: i16) {
    packet[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn set_u16(packet: &mut [u8; 32], offset: usize, value: u16) {
    packet[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

pub fn encode_client_message_event(
    window: Window,
    message_type: Atom,
    format: u8,
    data: [u8; 20],
) -> [u8; 32] {
    let mut p = event_packet(EVENT_CLIENT_MESSAGE, format);
    set_u32(&mut p, 4, window);
    set_u32(&mut p, 8, message_type);
    p[12..32].copy_from_slice(&data);
    p
}

pub fn encode_client_message_longs(
    window: Window,
    message_type: Atom,
    longs: [u32; 5],
) -> [u8; 32] {
    let mut data = [0u8; 20];
    for (index, value) in longs.iter().enumerate() {
        data[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    encode_client_message_event(window, message_type, 32, data)
}

pub fn encode_configure_notify_event(
    event: Window,
    window: Window,
    x: i16,
    y: i16,
    width: u16,
    height: u16,
) -> [u8; 32] {
    let mut p = event_packet(EVENT_CONFIGURE_NOTIFY, 0);
    set_u32(&mut p, 4, event);
    set_u32(&mut p, 8, window);
    set_u32(&mut p, 12, 0);
    set_i16(&mut p, 16, x);
    set_i16(&mut p, 18, y);
    set_u16(&mut p, 20, width);
    set_u16(&mut p, 22, height);
    p
}

pub fn encode_map_notify_event(event: Window, window: Window, override_redirect: bool) -> [u8; 32] {
    let mut p = event_packet(EVENT_MAP_NOTIFY, 0);
    set_u32(&mut p, 4, event);
    set_u32(&mut p, 8, window);
    p[12] = u8::from(override_redirect);
    p
}

pub fn encode_unmap_notify_event(event: Window, window: Window, from_configure: bool) -> [u8; 32] {
    let mut p = event_packet(EVENT_UNMAP_NOTIFY, 0);
    set_u32(&mut p, 4, event);
    set_u32(&mut p, 8, window);
    p[12] = u8::from(from_configure);
    p
}

pub fn encode_destroy_notify_event(event: Window, window: Window) -> [u8; 32] {
    let mut p = event_packet(EVENT_DESTROY_NOTIFY, 0);
    set_u32(&mut p, 4, event);
    set_u32(&mut p, 8, window);
    p
}

pub fn encode_property_notify_event(
    window: Window,
    atom: Atom,
    time: u32,
    deleted: bool,
) -> [u8; 32] {
    let mut p = event_packet(EVENT_PROPERTY_NOTIFY, 0);
    set_u32(&mut p, 4, window);
    set_u32(&mut p, 8, atom);
    set_u32(&mut p, 12, time);
    p[16] = u8::from(deleted);
    p
}

pub fn encode_expose_event(
    window: Window,
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    count: u16,
) -> [u8; 32] {
    let mut p = event_packet(EVENT_EXPOSE, 0);
    set_u32(&mut p, 4, window);
    set_u16(&mut p, 8, x);
    set_u16(&mut p, 10, y);
    set_u16(&mut p, 12, width);
    set_u16(&mut p, 14, height);
    set_u16(&mut p, 16, count);
    p
}

pub fn encode_key_event(
    press: bool,
    keycode: u8,
    time: u32,
    root: Window,
    event: Window,
    root_x: i16,
    root_y: i16,
    event_x: i16,
    event_y: i16,
    state: u16,
) -> [u8; 32] {
    let mut p = event_packet(
        if press {
            EVENT_KEY_PRESS
        } else {
            EVENT_KEY_RELEASE
        },
        keycode,
    );
    set_u32(&mut p, 4, time);
    set_u32(&mut p, 8, root);
    set_u32(&mut p, 12, event);
    set_u32(&mut p, 16, 0);
    set_i16(&mut p, 20, root_x);
    set_i16(&mut p, 22, root_y);
    set_i16(&mut p, 24, event_x);
    set_i16(&mut p, 26, event_y);
    set_u16(&mut p, 28, state);
    p
}

pub fn encode_button_event(
    press: bool,
    button: u8,
    time: u32,
    root: Window,
    event: Window,
    root_x: i16,
    root_y: i16,
    event_x: i16,
    event_y: i16,
    state: u16,
) -> [u8; 32] {
    let mut p = event_packet(
        if press {
            EVENT_BUTTON_PRESS
        } else {
            EVENT_BUTTON_RELEASE
        },
        button,
    );
    set_u32(&mut p, 4, time);
    set_u32(&mut p, 8, root);
    set_u32(&mut p, 12, event);
    set_u32(&mut p, 16, 0);
    set_i16(&mut p, 20, root_x);
    set_i16(&mut p, 22, root_y);
    set_i16(&mut p, 24, event_x);
    set_i16(&mut p, 26, event_y);
    set_u16(&mut p, 28, state);
    p
}

pub fn encode_motion_event(
    time: u32,
    root: Window,
    event: Window,
    root_x: i16,
    root_y: i16,
    event_x: i16,
    event_y: i16,
    state: u16,
) -> [u8; 32] {
    let mut p = event_packet(EVENT_MOTION_NOTIFY, 0);
    set_u32(&mut p, 4, time);
    set_u32(&mut p, 8, root);
    set_u32(&mut p, 12, event);
    set_u32(&mut p, 16, 0);
    set_i16(&mut p, 20, root_x);
    set_i16(&mut p, 22, root_y);
    set_i16(&mut p, 24, event_x);
    set_i16(&mut p, 26, event_y);
    set_u16(&mut p, 28, state);
    p
}

/// Patch a 32-byte event with its sequence number and turn it into a wire
/// packet (normal packets are exactly 32 bytes with length field zero).
pub fn event_packet_with_sequence(mut event: [u8; 32], sequence: u16) -> [u8; 32] {
    event[2..4].copy_from_slice(&sequence.to_le_bytes());
    event
}

/// Build a 32-byte error packet.
pub fn encode_error_packet(
    code: u8,
    sequence: u16,
    resource_id: u32,
    major_opcode: u8,
    minor_opcode: u16,
) -> [u8; 32] {
    let mut p = [0u8; 32];
    p[0] = ERROR_PACKET;
    p[1] = code;
    p[2..4].copy_from_slice(&sequence.to_le_bytes());
    p[4..8].copy_from_slice(&resource_id.to_le_bytes());
    p[8..10].copy_from_slice(&minor_opcode.to_le_bytes());
    p[10] = major_opcode;
    p
}

/// Build a generic reply packet. `body` is placed starting at byte 8; any
/// bytes past byte 32 become trailing reply data padded to 4 bytes.
pub fn encode_reply_packet(sequence: u16, body: &[u8]) -> Vec<u8> {
    let trailing = body.len().saturating_sub(24);
    let extra_words = (trailing + 3) / 4;
    let mut packet = vec![0u8; 32 + extra_words * 4];
    packet[0] = REPLY_PACKET;
    packet[2..4].copy_from_slice(&sequence.to_le_bytes());
    packet[4..8].copy_from_slice(&(extra_words as u32).to_le_bytes());
    let copy = body.len().min(packet.len().saturating_sub(8));
    packet[8..8 + copy].copy_from_slice(&body[..copy]);
    packet
}

/// Encode a GetGeometry reply.
pub fn encode_geometry_reply(sequence: u16, reply: GeometryReply) -> [u8; 32] {
    let mut packet = [0u8; 32];
    packet[0] = REPLY_PACKET;
    packet[1] = reply.depth;
    packet[2..4].copy_from_slice(&sequence.to_le_bytes());
    packet[4..6].copy_from_slice(&0u16.to_le_bytes());
    packet[8..12].copy_from_slice(&reply.root.to_le_bytes());
    packet[12..14].copy_from_slice(&(reply.x as i16).to_le_bytes());
    packet[14..16].copy_from_slice(&(reply.y as i16).to_le_bytes());
    packet[16..18].copy_from_slice(&reply.width.to_le_bytes());
    packet[18..20].copy_from_slice(&reply.height.to_le_bytes());
    packet[20..22].copy_from_slice(&reply.border_width.to_le_bytes());
    packet
}

/// Encode an InternAtom reply.
pub fn encode_intern_atom_reply(sequence: u16, atom: Atom) -> [u8; 32] {
    let mut packet = [0u8; 32];
    packet[0] = REPLY_PACKET;
    packet[2..4].copy_from_slice(&sequence.to_le_bytes());
    packet[4..8].copy_from_slice(&0u32.to_le_bytes());
    packet[8..12].copy_from_slice(&atom.to_le_bytes());
    packet
}

/// Encode a GetAtomName reply.
pub fn encode_get_atom_name_reply(sequence: u16, name: &str) -> Vec<u8> {
    let bytes = name.as_bytes();
    let padded = bytes.len() + pad4(bytes.len());
    let mut packet = vec![0u8; 32 + padded];
    packet[0] = REPLY_PACKET;
    packet[2..4].copy_from_slice(&sequence.to_le_bytes());
    packet[4..8].copy_from_slice(&((padded / 4) as u32).to_le_bytes());
    packet[8..10].copy_from_slice(&(bytes.len().min(u16::MAX as usize) as u16).to_le_bytes());
    let copy = bytes.len().min(u16::MAX as usize);
    packet[32..32 + copy].copy_from_slice(&bytes[..copy]);
    packet
}

/// Encode a GetProperty reply.
pub fn encode_get_property_reply(
    sequence: u16,
    type_: Atom,
    format: u8,
    bytes_after: u32,
    value: &[u8],
) -> Vec<u8> {
    let unit = match format {
        16 => 2,
        32 => 4,
        _ => 1,
    };
    let value_len = (value.len() / unit) as u32;
    let padded = value.len() + pad4(value.len());
    let mut packet = vec![0u8; 32 + padded];
    packet[0] = REPLY_PACKET;
    packet[1] = format;
    packet[2..4].copy_from_slice(&sequence.to_le_bytes());
    packet[4..8].copy_from_slice(&((padded / 4) as u32).to_le_bytes());
    packet[8..12].copy_from_slice(&type_.to_le_bytes());
    packet[12..16].copy_from_slice(&bytes_after.to_le_bytes());
    packet[16..20].copy_from_slice(&value_len.to_le_bytes());
    packet[32..32 + value.len()].copy_from_slice(value);
    packet
}

/// Encode a `GetKeyboardMapping` reply (mock servers/tests).
pub fn encode_keyboard_mapping_reply(
    sequence: u16,
    keysyms_per_keycode: u8,
    keysyms: &[u32],
) -> Vec<u8> {
    let padded = keysyms.len() * 4;
    let mut packet = vec![0u8; 32 + padded];
    packet[0] = REPLY_PACKET;
    packet[1] = keysyms_per_keycode;
    // Modifier-mapping replies reuse the same slot for keycodes-per-modifier;
    // this encoder is only for keyboard mappings.
    packet[2..4].copy_from_slice(&sequence.to_le_bytes());
    packet[4..8].copy_from_slice(&((padded / 4) as u32).to_le_bytes());
    for (index, sym) in keysyms.iter().enumerate() {
        let offset = 32 + index * 4;
        packet[offset..offset + 4].copy_from_slice(&sym.to_le_bytes());
    }
    packet
}

/// Encode a `GetModifierMapping` reply (mock servers/tests).
pub fn encode_modifier_mapping_reply(
    sequence: u16,
    keycodes_per_modifier: u8,
    rows: &[[u8; 8]; 8],
) -> Vec<u8> {
    let padded = 64usize;
    let mut packet = vec![0u8; 32 + padded];
    packet[0] = REPLY_PACKET;
    packet[1] = keycodes_per_modifier;
    packet[2..4].copy_from_slice(&sequence.to_le_bytes());
    packet[4..8].copy_from_slice(&((padded / 4) as u32).to_le_bytes());
    for (row_index, row) in rows.iter().enumerate() {
        for (slot, code) in row.iter().enumerate() {
            packet[32 + row_index * 8 + slot] = *code;
        }
    }
    packet
}

/// Encode a SelectionNotify event (mock servers/tests).
pub fn encode_selection_notify_event(
    requestor: Window,
    selection: Atom,
    target: Atom,
    property: Atom,
    time: u32,
) -> [u8; 32] {
    let mut packet = [0u8; 32];
    packet[0] = EVENT_SELECTION_NOTIFY;
    set_u32(&mut packet, 4, time);
    set_u32(&mut packet, 8, requestor);
    set_u32(&mut packet, 12, selection);
    set_u32(&mut packet, 16, target);
    set_u32(&mut packet, 20, property);
    packet
}

/// Encode a SelectionRequest event (mock servers/tests).
pub fn encode_selection_request_event(
    owner: Window,
    requestor: Window,
    selection: Atom,
    target: Atom,
    property: Atom,
    time: u32,
) -> [u8; 32] {
    let mut packet = [0u8; 32];
    packet[0] = EVENT_SELECTION_REQUEST;
    set_u32(&mut packet, 4, time);
    set_u32(&mut packet, 8, owner);
    set_u32(&mut packet, 12, requestor);
    set_u32(&mut packet, 16, selection);
    set_u32(&mut packet, 20, target);
    set_u32(&mut packet, 24, property);
    packet
}

/// Build a setup success reply for a mock server. `screens` is encoded from
/// the provided `X11Screen` definitions.
pub fn encode_setup_success(
    base: u32,
    mask: u32,
    vendor: &str,
    screens: &[X11Screen],
    formats: &[X11PixmapFormat],
) -> Vec<u8> {
    let mut body = Vec::new();
    push_u32_le(&mut body, 1_200_000); // release
    push_u32_le(&mut body, base);
    push_u32_le(&mut body, mask);
    push_u32_le(&mut body, 1_048_576); // motion buffer
    let vendor_bytes = vendor.as_bytes();
    push_u16_le(&mut body, vendor_bytes.len() as u16);
    push_u16_le(&mut body, 65535); // max request length words
    body.push(screens.len() as u8);
    body.push(formats.len() as u8);
    body.push(0); // LSBFirst
    body.push(0); // least significant bit first
    body.push(32); // scanline unit
    body.push(32); // scanline pad
    body.push(8); // min keycode
    body.push(255); // max keycode
    body.extend_from_slice(&[0; 4]);
    body.extend_from_slice(vendor_bytes);
    body.resize(body.len() + pad4(vendor_bytes.len()), 0);
    for format in formats {
        body.push(format.depth);
        body.push(format.bits_per_pixel);
        body.push(format.scanline_pad);
        body.extend_from_slice(&[0; 5]);
    }
    for screen in screens {
        push_u32_le(&mut body, screen.root);
        push_u32_le(&mut body, screen.colormap);
        push_u32_le(&mut body, screen.white_pixel);
        push_u32_le(&mut body, screen.black_pixel);
        push_u32_le(&mut body, screen.input_masks);
        push_u16_le(&mut body, screen.width);
        push_u16_le(&mut body, screen.height);
        push_u16_le(&mut body, screen.width_mm);
        push_u16_le(&mut body, screen.height_mm);
        push_u16_le(&mut body, screen.min_installed_maps);
        push_u16_le(&mut body, screen.max_installed_maps);
        push_u32_le(&mut body, screen.root_visual);
        body.push(screen.backing_stores);
        body.push(u8::from(screen.save_unders));
        body.push(screen.root_depth);
        body.push(screen.depths.len() as u8);
        for depth in &screen.depths {
            body.push(depth.depth);
            body.push(0);
            push_u16_le(&mut body, depth.visuals.len() as u16);
            body.extend_from_slice(&[0; 4]);
            for visual in &depth.visuals {
                push_u32_le(&mut body, visual.id);
                body.push(visual.class);
                body.push(visual.bits_per_rgb);
                push_u16_le(&mut body, visual.colormap_entries);
                push_u32_le(&mut body, visual.red_mask);
                push_u32_le(&mut body, visual.green_mask);
                push_u32_le(&mut body, visual.blue_mask);
                body.extend_from_slice(&[0; 4]);
            }
        }
    }
    while body.len() % 4 != 0 {
        body.push(0);
    }
    let words = (body.len() / 4) as u16;
    let mut packet = Vec::with_capacity(8 + body.len());
    packet.push(1);
    packet.push(0);
    push_u16_le(&mut packet, 11);
    push_u16_le(&mut packet, 0);
    push_u16_le(&mut packet, words);
    packet.extend_from_slice(&body);
    packet
}

/// Build a setup failure/authenticate reply body.
pub fn encode_setup_failed(status: u8, reason: &str) -> Vec<u8> {
    let bytes = reason.as_bytes();
    let reason_len = bytes.len().min(255);
    let mut padded = bytes[..reason_len].to_vec();
    while padded.len() % 4 != 0 {
        padded.push(0);
    }
    let words = (padded.len() / 4) as u16;
    let mut packet = Vec::with_capacity(8 + padded.len());
    packet.push(status);
    packet.push(reason_len as u8);
    push_u16_le(&mut packet, 11);
    push_u16_le(&mut packet, 0);
    push_u16_le(&mut packet, words);
    packet.extend_from_slice(&padded);
    packet
}
