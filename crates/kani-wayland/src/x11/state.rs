//! Headless X11 session state machine: windows, outputs, atoms, EWMH
//! workspaces, basic input state and reconnect-aware [`X11Session`].

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Duration;

use super::X11Error;
use super::client::{ClientConfig, X11Client};
use super::extensions::*;
use super::protocol::*;
use super::transport::{DisplayTarget, Transport};

/// Connection lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionPhase {
    Disconnected,
    Connected,
}

/// Window type inferred from `_NET_WM_WINDOW_TYPE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowType {
    Normal,
    Desktop,
    Dock,
    Dialog,
    Toolbar,
    Utility,
    Splash,
    Notification,
    Menu,
    Other(u32),
}

impl WindowType {
    pub fn from_atom_name(name: &str, atom: Atom) -> Self {
        match name {
            "_NET_WM_WINDOW_TYPE_NORMAL" => WindowType::Normal,
            "_NET_WM_WINDOW_TYPE_DESKTOP" => WindowType::Desktop,
            "_NET_WM_WINDOW_TYPE_DOCK" => WindowType::Dock,
            "_NET_WM_WINDOW_TYPE_DIALOG" => WindowType::Dialog,
            "_NET_WM_WINDOW_TYPE_TOOLBAR" => WindowType::Toolbar,
            "_NET_WM_WINDOW_TYPE_UTILITY" => WindowType::Utility,
            "_NET_WM_WINDOW_TYPE_SPLASH" => WindowType::Splash,
            "_NET_WM_WINDOW_TYPE_NOTIFICATION" => WindowType::Notification,
            "_NET_WM_WINDOW_TYPE_MENU" => WindowType::Menu,
            _ => WindowType::Other(atom),
        }
    }

    pub fn atom_name(self) -> Option<&'static str> {
        Some(match self {
            WindowType::Normal => "_NET_WM_WINDOW_TYPE_NORMAL",
            WindowType::Desktop => "_NET_WM_WINDOW_TYPE_DESKTOP",
            WindowType::Dock => "_NET_WM_WINDOW_TYPE_DOCK",
            WindowType::Dialog => "_NET_WM_WINDOW_TYPE_DIALOG",
            WindowType::Toolbar => "_NET_WM_WINDOW_TYPE_TOOLBAR",
            WindowType::Utility => "_NET_WM_WINDOW_TYPE_UTILITY",
            WindowType::Splash => "_NET_WM_WINDOW_TYPE_SPLASH",
            WindowType::Notification => "_NET_WM_WINDOW_TYPE_NOTIFICATION",
            WindowType::Menu => "_NET_WM_WINDOW_TYPE_MENU",
            WindowType::Other(_) => return None,
        })
    }

    pub fn is_panel_or_desktop(self) -> bool {
        matches!(self, WindowType::Dock | WindowType::Desktop)
    }
}

/// Geometry as reported by X11.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct X11Geometry {
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
    pub border_width: u16,
}

impl X11Geometry {
    pub fn new(x: i16, y: i16, width: u16, height: u16) -> Self {
        Self {
            x,
            y,
            width,
            height,
            border_width: 0,
        }
    }
}

/// Screen output derived from the setup screen list.
#[derive(Debug, Clone, PartialEq)]
pub struct X11Output {
    pub index: usize,
    pub name: String,
    pub root: Window,
    pub geometry: X11Geometry,
    pub width_mm: u16,
    pub height_mm: u16,
    pub depth: u8,
    pub visual: VisualId,
    pub primary: bool,
    pub refresh_mhz: u32,
    /// RandR output id (0 for setup-derived fallback outputs).
    pub output_id: u32,
    pub crtc_id: u32,
    pub rotation: u16,
}

/// Atom name/id cache with both directions.
#[derive(Debug, Clone, Default)]
pub struct AtomCache {
    by_name: BTreeMap<String, Atom>,
    by_id: BTreeMap<Atom, String>,
}

impl AtomCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&mut self, name: impl Into<String>, atom: Atom) -> Atom {
        let name = name.into();
        if let Some(old) = self.by_name.get(&name).copied() {
            if old != atom {
                self.by_id.remove(&old);
            }
        }
        if let Some(old_name) = self.by_id.get(&atom).cloned() {
            if old_name != name {
                self.by_name.remove(&old_name);
            }
        }
        self.by_name.insert(name.clone(), atom);
        self.by_id.insert(atom, name);
        atom
    }

    pub fn id(&self, name: &str) -> Option<Atom> {
        self.by_name.get(name).copied()
    }

    pub fn name(&self, atom: Atom) -> Option<&str> {
        self.by_id.get(&atom).map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.by_name.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, Atom)> {
        self.by_name
            .iter()
            .map(|(name, atom)| (name.as_str(), *atom))
    }
}

/// Well-known EWMH atom ids, filled once interned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EwmhAtoms {
    atoms: BTreeMap<String, Atom>,
}

pub const EWMH_ATOM_NAMES: &[&str] = &[
    "_NET_SUPPORTED",
    "_NET_CLIENT_LIST",
    "_NET_CLIENT_LIST_STACKING",
    "_NET_ACTIVE_WINDOW",
    "_NET_CURRENT_DESKTOP",
    "_NET_NUMBER_OF_DESKTOPS",
    "_NET_DESKTOP_NAMES",
    "_NET_WORKAREA",
    "_NET_WM_NAME",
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
    "_NET_WM_STATE_STICKY",
    "_NET_WM_STATE_HIDDEN",
    "_NET_WM_STRUT",
    "_NET_WM_STRUT_PARTIAL",
    "_NET_CLOSE_WINDOW",
];

impl EwmhAtoms {
    pub fn get(&self, name: &str) -> Option<Atom> {
        self.atoms.get(name).copied()
    }

    pub fn set(&mut self, name: &str, atom: Atom) -> bool {
        if atom == 0 {
            return false;
        }
        let changed = self.atoms.get(name).copied() != Some(atom);
        self.atoms.insert(name.to_string(), atom);
        changed
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, Atom)> {
        self.atoms.iter().map(|(name, atom)| (name.as_str(), *atom))
    }

    pub fn from_cache(cache: &AtomCache) -> Self {
        let mut out = Self::default();
        for name in EWMH_ATOM_NAMES {
            if let Some(atom) = cache.id(name) {
                out.set(name, atom);
            }
        }
        out
    }
}

/// Input event surfaced by the state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct X11KeyEvent {
    pub keycode: u8,
    pub time: u32,
    pub window: Window,
    pub state: u16,
    pub pressed: bool,
    /// Server keysym resolved under `state` (0 when unknown).
    pub keysym: u32,
    /// Unmodified keysym for the keycode (0 when unknown).
    pub base_keysym: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct X11PointerEvent {
    pub button: u8,
    pub time: u32,
    pub window: Window,
    pub x: i16,
    pub y: i16,
    pub root_x: i16,
    pub root_y: i16,
    pub state: u16,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum X11InputEvent {
    KeyPress(X11KeyEvent),
    KeyRelease(X11KeyEvent),
    ButtonPress(X11PointerEvent),
    ButtonRelease(X11PointerEvent),
    Motion(X11PointerEvent),
    FocusIn { window: Window },
    FocusOut { window: Window },
    Enter { window: Window, x: i16, y: i16 },
    Leave { window: Window },
    RawKey { keycode: u8, time: u32, pressed: bool, state: u16 },
    RawButton { button: u8, time: u32, pressed: bool, x: Option<f64>, y: Option<f64>, state: u16 },
    RawMotion { time: u32, x: Option<f64>, y: Option<f64>, state: u16 },
    TouchBegin { slot: u32, time: u32, x: Option<f64>, y: Option<f64>, window: Window },
    TouchUpdate { slot: u32, time: u32, x: Option<f64>, y: Option<f64> },
    TouchEnd { slot: u32, time: u32 },
    Wheel { time: u32, x: Option<f64>, y: Option<f64>, dx: f64, dy: f64, state: u16 },
}

/// Server keyboard mapping parsed from `GetKeyboardMapping` /
/// `GetModifierMapping`.  Levels are stored per X11 keycode (the server's
/// evdev+8 numbering); translation picks shift/altgr/caps-aware entries and
/// falls back to the deterministic US table when a keycode is absent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct X11KeyboardMap {
    /// keycode -> keysyms by level (0=unmodified, 1=shift, 2=altgr,
    /// 3=shift+altgr, ...).
    pub keysyms: BTreeMap<u8, Vec<u32>>,
    /// modifier row (0=Shift, 1=Lock, 2=Control, 3=Mod1, 4=Mod2, 5=Mod3,
    /// 6=Mod4, 7=Mod5) -> keycodes bound to that modifier.
    pub modifier_rows: [[u8; 8]; 8],
    /// Bitmask of X11 state bits (Shift=0x1, Lock=0x2, Control=0x4,
    /// Mod1=0x8, Mod2=0x10, Mod3=0x20, Mod4=0x40, Mod5=0x80) that selects
    /// level 2 (AltGr) instead of level 1 shift.  Defaults to Mod5.
    pub altgr_mask: u16,
    /// Bitmask that selects level 3/4 when != 0 (defaults to Mod3).
    pub level3_mask: u16,
}

impl X11KeyboardMap {
    pub fn new() -> Self {
        Self {
            keysyms: BTreeMap::new(),
            modifier_rows: [[0; 8]; 8],
            altgr_mask: 0x80,
            level3_mask: 0x20,
        }
    }

    pub fn from_replies(
        first_keycode: u8,
        keyboard: &KeyboardMappingReply,
        modifiers: &ModifierMappingReply,
    ) -> Self {
        let mut map = Self::new();
        let per = keyboard.keysyms_per_keycode as usize;
        if per > 0 {
            for index in 0..keyboard.keysyms.len() / per {
                let Some(code) = first_keycode.checked_add(index as u8) else {
                    continue;
                };
                let start = index * per;
                let slice = &keyboard.keysyms[start..start + per];
                map.keysyms.insert(code, slice.to_vec());
            }
        }
        map.modifier_rows = modifiers.rows;
        map
    }

    pub fn is_empty(&self) -> bool {
        self.keysyms.is_empty()
    }

    /// X11 modifier state that corresponds to the bound keyboard modifiers.
    /// Used to give raw XI2 events a meaningful modifier mask.
    pub fn modifier_mask_for_keycode(&self, keycode: u8) -> u16 {
        let mut mask = 0u16;
        for (row, codes) in self.modifier_rows.iter().enumerate() {
            if codes.contains(&keycode) {
                mask |= 1u16 << row;
            }
        }
        mask
    }

    /// Resolve the keysym for a keycode under an X11 `state` mask.
    /// Level selection mirrors Xlib's `XKeycodeToKeysym` + group handling:
    /// AltGr (Mod5 by default) selects level 2, Shift selects level 1,
    /// CapsLock swaps shift for alphabetic keysyms, Mod3 selects levels 3/4.
    pub fn keysym_for(&self, keycode: u8, state: u16) -> Option<u32> {
        let levels = self.keysyms.get(&keycode)?;
        if levels.is_empty() {
            return None;
        }
        let shifted = state & 0x0001 != 0;
        let locked = state & 0x0002 != 0;
        let altgr = self.altgr_mask != 0 && state & self.altgr_mask != 0;
        let level3 = self.level3_mask != 0 && state & self.level3_mask != 0;
        let base = levels.first().copied().unwrap_or(0);
        let is_alpha = is_alphabetic_keysym(base);
        let use_shift = if is_alpha { shifted ^ locked } else { shifted };
        let index = match (altgr, level3, use_shift) {
            (true, true, true) => 5.min(levels.len().saturating_sub(1)),
            (true, true, false) => 4.min(levels.len().saturating_sub(1)),
            (true, false, true) => 3.min(levels.len().saturating_sub(1)),
            (true, false, false) => 2.min(levels.len().saturating_sub(1)),
            (false, true, true) => 5.min(levels.len().saturating_sub(1)),
            (false, true, false) => 4.min(levels.len().saturating_sub(1)),
            (false, false, true) => 1.min(levels.len().saturating_sub(1)),
            (false, false, false) => 0,
        };
        let sym = levels.get(index).copied().unwrap_or(base);
        if sym != 0 {
            Some(sym)
        } else if use_shift && altgr {
            levels.get(1).copied().filter(|v| *v != 0)
        } else {
            Some(base).filter(|v| *v != 0)
        }
    }

    /// Base (unmodified) keysym for a keycode, if known.
    pub fn base_keysym(&self, keycode: u8) -> Option<u32> {
        self.keysyms
            .get(&keycode)
            .and_then(|levels| levels.first().copied())
            .filter(|v| *v != 0)
    }
}

pub fn is_alphabetic_keysym(keysym: u32) -> bool {
    matches!(keysym, 0x41..=0x5a | 0x61..=0x7a | 0xa0..=0xff | 0x0100_0000..=0x0110_ffff)
        && !matches!(keysym, 0xff00..=0xffff)
}

/// Basic keyboard/pointer state.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct X11InputState {
    pub keys_down: BTreeSet<u8>,
    pub buttons_down: BTreeSet<u8>,
    pub modifiers: u16,
    pub pointer: (i16, i16),
    pub root_pointer: (i16, i16),
    pub pointer_window: Option<Window>,
    pub focus: Option<Window>,
    pub last_key: Option<X11KeyEvent>,
    pub last_pointer: Option<X11PointerEvent>,
    /// Absolute pointer position from XI2 valuators (root coordinates).
    pub absolute_pointer: Option<(f64, f64)>,
    /// Last seen scroll-valuator accumulation (device valuator number -> value).
    pub scroll_valuators: BTreeMap<u32, f64>,
    /// Pending dead-key/compose keysym awaiting its base character.
    pub pending_dead_key: Option<u32>,
}

/// State of one tracked X11 window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct X11Window {
    pub id: Window,
    pub parent: Window,
    pub geometry: X11Geometry,
    pub mapped: bool,
    pub override_redirect: bool,
    pub title: String,
    pub instance_name: String,
    pub class_name: String,
    pub window_type: WindowType,
    pub type_atoms: Vec<Atom>,
    pub workspace: Option<u32>,
    pub sticky: bool,
    pub pid: Option<u32>,
    pub protocols: Vec<Atom>,
    pub states: Vec<Atom>,
    pub strut: Option<(u32, u32, u32, u32)>,
    pub above_sibling: Option<Window>,
}

/// Specification for a shell-created X11 window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct X11WindowSpec {
    pub parent: Option<Window>,
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
    pub border_width: u16,
    pub depth: u8,
    pub class: WindowClass,
    pub visual: VisualId,
    pub override_redirect: bool,
    pub event_mask: u32,
    pub background_pixel: Option<u32>,
    pub title: Option<String>,
    pub instance_name: Option<String>,
    pub class_name: Option<String>,
    pub window_type: WindowType,
    pub apply_window_type: bool,
    pub workspace: Option<u32>,
}

impl X11WindowSpec {
    pub fn new(width: u16, height: u16) -> Self {
        Self {
            parent: None,
            x: 0,
            y: 0,
            width,
            height,
            border_width: 0,
            depth: 0,
            class: WindowClass::InputOutput,
            visual: 0,
            override_redirect: false,
            event_mask: 0,
            background_pixel: None,
            title: None,
            instance_name: None,
            class_name: None,
            window_type: WindowType::Normal,
            apply_window_type: false,
            workspace: None,
        }
    }

    pub fn panel(width: u16, height: u16) -> Self {
        Self::new(width, height).with_window_type(WindowType::Dock)
    }

    pub fn with_position(mut self, x: i16, y: i16) -> Self {
        self.x = x;
        self.y = y;
        self
    }

    pub fn with_override_redirect(mut self, value: bool) -> Self {
        self.override_redirect = value;
        self
    }

    pub fn with_event_mask(mut self, mask: u32) -> Self {
        self.event_mask = mask;
        self
    }

    pub fn with_background_pixel(mut self, pixel: u32) -> Self {
        self.background_pixel = Some(pixel);
        self
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn with_class(mut self, instance: impl Into<String>, class: impl Into<String>) -> Self {
        self.instance_name = Some(instance.into());
        self.class_name = Some(class.into());
        self
    }

    pub fn with_window_type(mut self, window_type: WindowType) -> Self {
        self.window_type = window_type;
        self.apply_window_type = true;
        self
    }

    pub fn with_workspace(mut self, workspace: u32) -> Self {
        self.workspace = Some(workspace);
        self
    }
}

/// Outbound protocol actions queued by the state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum X11Action {
    CreateWindow(CreateWindow),
    ChangeWindowAttributes(ChangeWindowAttributes),
    MapWindow(Window),
    UnmapWindow(Window),
    ConfigureWindow(ConfigureWindow),
    DestroyWindow(Window),
    GetGeometry(Window),
    GetProperty(GetProperty),
    ChangeProperty(ChangeProperty),
    InternAtom { name: String, only_if_exists: bool },
    GetAtomName(Atom),
    SendEvent(SendEvent),
    SelectInput { window: Window, event_mask: u32 },
    /// Re-read the server keyboard + modifier mapping (MappingNotify).
    RefreshKeyboardMapping { first_keycode: u8, count: u8 },
    /// ConvertSelection for clipboard/primary reads.
    ConvertSelection {
        requestor: Window,
        selection: Atom,
        target: Atom,
        property: Atom,
        time: u32,
    },
}

/// Semantic events emitted by the X11 state machine/session.
#[derive(Debug, Clone, PartialEq)]
pub enum X11SessionEvent {
    Connected,
    Disconnected,
    Reconnected,
    WindowCreated {
        window: Window,
    },
    WindowMapped {
        window: Window,
    },
    WindowUnmapped {
        window: Window,
    },
    WindowDestroyed {
        window: Window,
    },
    WindowConfigured {
        window: Window,
        geometry: X11Geometry,
    },
    WindowTitleChanged {
        window: Window,
        title: String,
    },
    WindowClassChanged {
        window: Window,
        instance_name: String,
        class_name: String,
    },
    WindowTypeChanged {
        window: Window,
        window_type: WindowType,
    },
    WindowWorkspaceChanged {
        window: Window,
        workspace: Option<u32>,
    },
    WindowPropertyChanged {
        window: Window,
        atom: Atom,
        deleted: bool,
    },
    WindowCloseRequested {
        window: Window,
    },
    WorkspaceChanged {
        workspace: u32,
    },
    DesktopCountChanged {
        count: u32,
    },
    WorkspaceNamesChanged {
        names: Vec<String>,
    },
    ActiveWindowChanged {
        window: Option<Window>,
    },
    ClientListChanged {
        windows: Vec<Window>,
    },
    OutputChanged {
        output: X11Output,
    },
    Exposed {
        window: Window,
        x: u16,
        y: u16,
        width: u16,
        height: u16,
        count: u16,
    },
    ClientMessage {
        window: Window,
        message_type: Atom,
        data: [u32; 5],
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
        value_mask: u16,
    },
    MappingChanged {
        request: u8,
        first_keycode: u8,
        count: u8,
    },
    SelectionNotify {
        requestor: Window,
        selection: Atom,
        target: Atom,
        property: Atom,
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
    SelectionClear {
        owner: Window,
        selection: Atom,
        time: u32,
    },
    KeyboardMapUpdated {
        keycodes: usize,
    },
    Input(X11InputEvent),
    OutputsChanged {
        outputs: Vec<X11Output>,
    },
    RandrEvent {
        code: u8,
        detail: u8,
    },
    ExtensionsChanged {
        status: X11ExtensionStatus,
    },
    Error(X11ErrorPacket),
}

/// Pure X11 session model. It never opens sockets; [`X11Session`] drives it
/// with a real or injected [`X11Client`].
#[derive(Debug, Clone)]
pub struct X11State {
    pub phase: ConnectionPhase,
    pub setup: Option<X11Setup>,
    pub atoms: AtomCache,
    pub windows: BTreeMap<Window, X11Window>,
    pub screens: Vec<X11Screen>,
    pub outputs: Vec<X11Output>,
    pub root: Option<Window>,
    pub current_workspace: u32,
    pub number_of_desktops: u32,
    pub workspace_names: Vec<String>,
    pub active_window: Option<Window>,
    pub client_list: Vec<Window>,
    pub input: X11InputState,
    pub last_error: Option<X11ErrorPacket>,
    pub generation: u64,
    pub reconnect_count: u32,
    pub ewmh_enabled: bool,
    pub ewmh_atoms: EwmhAtoms,
    pub root_properties: BTreeMap<String, String>,
    pub extensions: X11ExtensionStatus,
    pub randr_timestamp: u32,
    pub randr_config_timestamp: u32,
    pub keyboard_map: X11KeyboardMap,
    /// RandR output properties as `"<output_id>:<property>" -> rendered value`.
    pub randr_output_properties: BTreeMap<String, String>,
    /// Last RandR primary output id reported by the server (0 = none).
    pub randr_primary_output: u32,
    /// Selection text cached from SelectionNotify + property reads.
    pub selection_clipboard: String,
    pub selection_primary: String,
    /// Pending ConvertSelection tracked by property atom.
    pub selection_pending_property: Option<Atom>,
    pending_actions: VecDeque<X11Action>,
}

impl Default for X11State {
    fn default() -> Self {
        Self::new()
    }
}

impl X11State {
    pub fn new() -> Self {
        Self {
            phase: ConnectionPhase::Disconnected,
            setup: None,
            atoms: AtomCache::new(),
            windows: BTreeMap::new(),
            screens: Vec::new(),
            outputs: Vec::new(),
            root: None,
            current_workspace: 0,
            number_of_desktops: 1,
            workspace_names: Vec::new(),
            active_window: None,
            client_list: Vec::new(),
            input: X11InputState::default(),
            last_error: None,
            generation: 0,
            reconnect_count: 0,
            ewmh_enabled: false,
            ewmh_atoms: EwmhAtoms::default(),
            root_properties: BTreeMap::new(),
            extensions: X11ExtensionStatus::default(),
            randr_timestamp: 0,
            randr_config_timestamp: 0,
            keyboard_map: X11KeyboardMap::new(),
            randr_output_properties: BTreeMap::new(),
            randr_primary_output: 0,
            selection_clipboard: String::new(),
            selection_primary: String::new(),
            selection_pending_property: None,
            pending_actions: VecDeque::new(),
        }
    }

    /// Apply a successful setup reply as a fresh connection.
    pub fn apply_setup(&mut self, setup: &X11Setup) {
        self.setup = Some(setup.clone());
        self.screens = setup.screens.clone();
        self.outputs = setup
            .screens
            .iter()
            .map(|screen| X11Output {
                index: screen.number,
                name: format!("X11-{}", screen.number),
                root: screen.root,
                geometry: X11Geometry {
                    x: 0,
                    y: 0,
                    width: screen.width,
                    height: screen.height,
                    border_width: 0,
                },
                width_mm: screen.width_mm,
                height_mm: screen.height_mm,
                depth: screen.root_depth,
                visual: screen.root_visual,
                primary: screen.number == 0,
                refresh_mhz: 0,
                output_id: 0,
                crtc_id: 0,
                rotation: 1,
            })
            .collect();
        self.root = setup.root();
        self.windows.clear();
        self.client_list.clear();
        self.active_window = None;
        self.atoms = AtomCache::new();
        self.ewmh_atoms = EwmhAtoms::default();
        self.root_properties.clear();
        self.extensions = X11ExtensionStatus::default();
        self.randr_timestamp = 0;
        self.randr_config_timestamp = 0;
        self.keyboard_map = X11KeyboardMap::new();
        self.randr_output_properties.clear();
        self.randr_primary_output = 0;
        self.selection_clipboard.clear();
        self.selection_primary.clear();
        self.selection_pending_property = None;
        self.input = X11InputState::default();
        self.current_workspace = 0;
        self.number_of_desktops = self.number_of_desktops.max(1);
        self.pending_actions.clear();
        self.phase = ConnectionPhase::Connected;
        self.generation += 1;
    }

    pub fn disconnect(&mut self) {
        self.phase = ConnectionPhase::Disconnected;
    }

    /// Reset connection-local state and apply a new setup after reconnect.
    pub fn reconnect(&mut self, setup: &X11Setup) {
        self.reconnect_count += 1;
        self.apply_setup(setup);
    }

    pub fn record_atom(&mut self, name: impl Into<String>, atom: Atom) {
        let name = name.into();
        self.atoms.record(name.clone(), atom);
        if EWMH_ATOM_NAMES.contains(&name.as_str()) {
            self.ewmh_atoms.set(&name, atom);
        }
    }

    pub fn atom_id(&self, name: &str) -> Option<Atom> {
        self.atoms.id(name)
    }

    pub fn atom_name(&self, atom: Atom) -> Option<&str> {
        self.atoms.name(atom)
    }

    pub fn root_window(&self) -> Option<Window> {
        self.root
    }

    pub fn primary_output(&self) -> Option<&X11Output> {
        self.outputs.iter().find(|output| output.primary)
    }

    /// Install (or replace) the server keyboard mapping.
    pub fn apply_keyboard_map(&mut self, map: X11KeyboardMap) -> Vec<X11SessionEvent> {
        let count = map.keysyms.len();
        let changed = self.keyboard_map != map;
        self.keyboard_map = map;
        if changed {
            vec![X11SessionEvent::KeyboardMapUpdated { keycodes: count }]
        } else {
            Vec::new()
        }
    }

    /// Record the server-reported RandR primary output id and re-mark
    /// outputs so exactly the reported output (or none) is primary.
    pub fn set_randr_primary(&mut self, output_id: u32) -> Vec<X11SessionEvent> {
        self.randr_primary_output = output_id;
        let mut changed = false;
        for output in self.outputs.iter_mut() {
            let primary = output_id != 0 && output.output_id == output_id;
            if output.primary != primary {
                output.primary = primary;
                changed = true;
            }
        }
        if changed {
            vec![X11SessionEvent::OutputsChanged {
                outputs: self.outputs.clone(),
            }]
        } else {
            Vec::new()
        }
    }

    pub fn window(&self, id: Window) -> Option<&X11Window> {
        self.windows.get(&id)
    }

    pub fn windows_on_workspace(&self, workspace: u32) -> Vec<&X11Window> {
        self.windows
            .values()
            .filter(|window| window.workspace == Some(workspace) || window.sticky)
            .collect()
    }

    pub fn queue_action(&mut self, action: X11Action) {
        self.pending_actions.push_back(action);
    }

    pub fn pending_actions(&self) -> &VecDeque<X11Action> {
        &self.pending_actions
    }

    pub fn drain_actions(&mut self) -> Vec<X11Action> {
        self.pending_actions.drain(..).collect()
    }

    fn queue_change_property_u32(
        &mut self,
        window: Window,
        property: &str,
        type_: &str,
        values: &[u32],
    ) {
        let Some(property_atom) = self.atom_id(property) else {
            return;
        };
        let Some(type_atom) = self.atom_id(type_) else {
            return;
        };
        self.queue_action(X11Action::ChangeProperty(ChangeProperty::u32_list(
            window,
            property_atom,
            type_atom,
            values,
        )));
    }

    /// Enable EWMH tracking and queue root properties plus initial reads.
    pub fn initialize_ewmh(&mut self) {
        self.ewmh_enabled = true;
        self.ewmh_atoms = EwmhAtoms::from_cache(&self.atoms);
        self.queue_root_ewmh_properties();
        if let Some(root) = self.root {
            if let Some(atom) = self.atom_id("_NET_CURRENT_DESKTOP") {
                self.queue_action(X11Action::GetProperty(GetProperty {
                    window: root,
                    property: atom,
                    type_: 0,
                    delete: false,
                    long_offset: 0,
                    long_length: 1024,
                }));
            }
            if let Some(atom) = self.atom_id("_NET_ACTIVE_WINDOW") {
                self.queue_action(X11Action::GetProperty(GetProperty {
                    window: root,
                    property: atom,
                    type_: 0,
                    delete: false,
                    long_offset: 0,
                    long_length: 1024,
                }));
            }
            if let Some(atom) = self.atom_id("_NET_CLIENT_LIST") {
                self.queue_action(X11Action::GetProperty(GetProperty {
                    window: root,
                    property: atom,
                    type_: 0,
                    delete: false,
                    long_offset: 0,
                    long_length: 4096,
                }));
            }
        }
    }

    pub fn queue_root_ewmh_properties(&mut self) {
        if !self.ewmh_enabled {
            return;
        }
        let Some(root) = self.root else {
            return;
        };
        let supported: Vec<Atom> = self.atoms.entries_supported().collect();
        if !supported.is_empty() {
            self.queue_change_property_u32(root, "_NET_SUPPORTED", "ATOM", &supported);
        }
        self.queue_change_property_u32(
            root,
            "_NET_NUMBER_OF_DESKTOPS",
            "CARDINAL",
            &[self.number_of_desktops],
        );
        self.queue_change_property_u32(
            root,
            "_NET_CURRENT_DESKTOP",
            "CARDINAL",
            &[self.current_workspace],
        );
        let client_list = self.client_list.clone();
        self.queue_change_property_u32(root, "_NET_CLIENT_LIST", "WINDOW", &client_list);
        self.queue_change_property_u32(
            root,
            "_NET_ACTIVE_WINDOW",
            "WINDOW",
            &[self.active_window.unwrap_or(0)],
        );
    }

    fn update_ewmh_client_list(&mut self) {
        if self.ewmh_enabled {
            if let Some(root) = self.root {
                let list = self.client_list.clone();
                self.queue_change_property_u32(root, "_NET_CLIENT_LIST", "WINDOW", &list);
            }
        }
    }

    fn update_ewmh_active(&mut self) {
        if self.ewmh_enabled {
            if let Some(root) = self.root {
                self.queue_change_property_u32(
                    root,
                    "_NET_ACTIVE_WINDOW",
                    "WINDOW",
                    &[self.active_window.unwrap_or(0)],
                );
            }
        }
    }

    fn update_ewmh_workspace_window(&mut self, id: Window) {
        if !self.ewmh_enabled {
            return;
        }
        let Some(window) = self.windows.get(&id).cloned() else {
            return;
        };
        let value = if window.sticky {
            u32::MAX
        } else {
            window.workspace.unwrap_or(self.current_workspace)
        };
        self.queue_change_property_u32(id, "_NET_WM_DESKTOP", "CARDINAL", &[value]);
    }

    /// Insert a tracked window record (used by the session after CreateWindow).
    pub fn insert_window(&mut self, window: X11Window) {
        self.windows.insert(window.id, window);
    }

    pub fn make_window(
        &mut self,
        id: Window,
        parent: Window,
        geometry: X11Geometry,
        override_redirect: bool,
    ) -> &mut X11Window {
        self.windows.entry(id).or_insert_with(|| X11Window {
            id,
            parent,
            geometry,
            mapped: false,
            override_redirect,
            title: String::new(),
            instance_name: String::new(),
            class_name: String::new(),
            window_type: WindowType::Normal,
            type_atoms: Vec::new(),
            workspace: None,
            sticky: false,
            pid: None,
            protocols: Vec::new(),
            states: Vec::new(),
            strut: None,
            above_sibling: None,
        })
    }

    pub fn create_local_window(
        &mut self,
        id: Window,
        spec: &X11WindowSpec,
        parent: Window,
    ) -> Vec<X11SessionEvent> {
        let mut window = X11Window {
            id,
            parent,
            geometry: X11Geometry {
                x: spec.x,
                y: spec.y,
                width: spec.width,
                height: spec.height,
                border_width: spec.border_width,
            },
            mapped: false,
            override_redirect: spec.override_redirect,
            title: spec.title.clone().unwrap_or_default(),
            instance_name: spec.instance_name.clone().unwrap_or_default(),
            class_name: spec.class_name.clone().unwrap_or_default(),
            window_type: spec.window_type,
            type_atoms: Vec::new(),
            workspace: spec.workspace,
            sticky: false,
            pid: None,
            protocols: Vec::new(),
            states: Vec::new(),
            strut: None,
            above_sibling: None,
        };
        if window.window_type.is_panel_or_desktop() {
            window.workspace = Some(u32::MAX);
            window.sticky = true;
        }
        self.windows.insert(id, window);
        vec![X11SessionEvent::WindowCreated { window: id }]
    }

    pub fn mark_mapped(&mut self, id: Window) -> Vec<X11SessionEvent> {
        let mut events = Vec::new();
        if !self.windows.contains_key(&id) {
            self.make_window(id, self.root.unwrap_or(0), X11Geometry::default(), false);
        }
        let mut added_client = false;
        let mut changed_workspace = None;
        {
            let current_workspace = self.current_workspace;
            let window = self.windows.get_mut(&id).unwrap();
            if window.mapped {
                return events;
            }
            window.mapped = true;
            if !window.sticky
                && window.workspace.is_none()
                && !window.window_type.is_panel_or_desktop()
            {
                window.workspace = Some(current_workspace);
                changed_workspace = Some(window.workspace);
            }
        }
        if !self.client_list.contains(&id) {
            self.client_list.push(id);
            added_client = true;
        }
        events.push(X11SessionEvent::WindowMapped { window: id });
        if added_client {
            events.push(X11SessionEvent::ClientListChanged {
                windows: self.client_list.clone(),
            });
            self.update_ewmh_client_list();
        }
        if let Some(workspace) = changed_workspace {
            events.push(X11SessionEvent::WindowWorkspaceChanged {
                window: id,
                workspace,
            });
            self.update_ewmh_workspace_window(id);
        }
        let is_normal = self.windows.get(&id).is_some_and(|window| {
            !window.override_redirect && !window.window_type.is_panel_or_desktop()
        });
        if is_normal && (self.active_window.is_none() || self.active_window == Some(id)) {
            if self.active_window != Some(id) {
                self.active_window = Some(id);
                events.push(X11SessionEvent::ActiveWindowChanged { window: Some(id) });
                self.update_ewmh_active();
            }
        }
        events
    }

    pub fn mark_unmapped(&mut self, id: Window) -> Vec<X11SessionEvent> {
        let Some(window) = self.windows.get_mut(&id) else {
            return Vec::new();
        };
        if !window.mapped {
            return Vec::new();
        }
        window.mapped = false;
        let mut events = vec![X11SessionEvent::WindowUnmapped { window: id }];
        if self.active_window == Some(id) {
            self.active_window = None;
            events.push(X11SessionEvent::ActiveWindowChanged { window: None });
            self.update_ewmh_active();
        }
        events
    }

    pub fn remove_window(&mut self, id: Window) -> Vec<X11SessionEvent> {
        let removed = self.windows.remove(&id);
        let mut events = Vec::new();
        if removed.is_none() {
            return events;
        }
        events.push(X11SessionEvent::WindowDestroyed { window: id });
        let previous_len = self.client_list.len();
        self.client_list.retain(|window| *window != id);
        if self.client_list.len() != previous_len {
            events.push(X11SessionEvent::ClientListChanged {
                windows: self.client_list.clone(),
            });
            self.update_ewmh_client_list();
        }
        if self.active_window == Some(id) {
            self.active_window = None;
            events.push(X11SessionEvent::ActiveWindowChanged { window: None });
            self.update_ewmh_active();
        }
        events
    }

    pub fn configure_local(&mut self, id: Window, geometry: X11Geometry) -> Vec<X11SessionEvent> {
        let Some(window) = self.windows.get_mut(&id) else {
            return Vec::new();
        };
        if window.geometry == geometry {
            return Vec::new();
        }
        window.geometry = geometry;
        vec![X11SessionEvent::WindowConfigured {
            window: id,
            geometry,
        }]
    }

    /// Decode and apply one incoming X11 event.
    pub fn handle_event(&mut self, event: &X11Event) -> Vec<X11SessionEvent> {
        match event {
            X11Event::ConfigureNotify {
                window,
                above_sibling,
                x,
                y,
                width,
                height,
                border_width,
                ..
            } => {
                if self.root == Some(*window) {
                    let mut events = Vec::new();
                    if let Some(screen) = self.screens.first_mut() {
                        screen.width = *width;
                        screen.height = *height;
                    }
                    if let Some(output) = self.outputs.first_mut() {
                        output.geometry = X11Geometry {
                            x: *x,
                            y: *y,
                            width: *width,
                            height: *height,
                            border_width: *border_width,
                        };
                        events.push(X11SessionEvent::OutputChanged {
                            output: output.clone(),
                        });
                    }
                    return events;
                }
                if !self.windows.contains_key(window) {
                    self.make_window(*window, 0, X11Geometry::default(), false);
                }
                if let Some(entry) = self.windows.get_mut(window) {
                    if *above_sibling != 0 {
                        entry.above_sibling = Some(*above_sibling);
                    }
                }
                self.configure_local(
                    *window,
                    X11Geometry {
                        x: *x,
                        y: *y,
                        width: *width,
                        height: *height,
                        border_width: *border_width,
                    },
                )
            }
            X11Event::MapNotify {
                window,
                override_redirect,
                ..
            } => {
                if !self.windows.contains_key(window) {
                    self.make_window(*window, 0, X11Geometry::default(), *override_redirect);
                }
                if let Some(entry) = self.windows.get_mut(window) {
                    entry.override_redirect |= *override_redirect;
                }
                self.mark_mapped(*window)
            }
            X11Event::UnmapNotify { window, .. } => self.mark_unmapped(*window),
            X11Event::DestroyNotify { window, .. } => self.remove_window(*window),
            X11Event::PropertyNotify {
                window,
                atom,
                state,
                ..
            } => {
                let deleted = matches!(state, PropertyState::Delete);
                let mut events = Vec::new();
                if !deleted && self.root != Some(*window) && !self.windows.contains_key(window) {
                    self.make_window(*window, 0, X11Geometry::default(), false);
                }
                if deleted {
                    events.extend(self.clear_property(*window, *atom));
                } else {
                    let type_ = 0;
                    let window_copy = *window;
                    let atom_copy = *atom;
                    if self.root == Some(*window) {
                        let name = self.atoms.name(*atom).map(str::to_string);
                        if let Some(name) = name {
                            if matches!(
                                name.as_str(),
                                "_NET_CURRENT_DESKTOP"
                                    | "_NET_ACTIVE_WINDOW"
                                    | "_NET_CLIENT_LIST"
                                    | "_NET_NUMBER_OF_DESKTOPS"
                                    | "_NET_DESKTOP_NAMES"
                            ) {
                                self.queue_action(X11Action::GetProperty(GetProperty {
                                    window: window_copy,
                                    property: atom_copy,
                                    type_,
                                    delete: false,
                                    long_offset: 0,
                                    long_length: 4096,
                                }));
                            }
                        }
                    } else {
                        self.queue_action(X11Action::GetProperty(GetProperty {
                            window: window_copy,
                            property: atom_copy,
                            type_,
                            delete: false,
                            long_offset: 0,
                            long_length: 1024,
                        }));
                    }
                }
                events.push(X11SessionEvent::WindowPropertyChanged {
                    window: *window,
                    atom: *atom,
                    deleted,
                });
                events
            }
            X11Event::ClientMessage {
                window,
                format,
                message_type,
                data,
            } => {
                let event = ClientMessageEvent {
                    window: *window,
                    format: *format,
                    message_type: *message_type,
                    data: *data,
                };
                let longs = [
                    event.long(0),
                    event.long(1),
                    event.long(2),
                    event.long(3),
                    event.long(4),
                ];
                let mut events = vec![X11SessionEvent::ClientMessage {
                    window: *window,
                    message_type: *message_type,
                    data: longs,
                }];
                if self.atom_id("WM_PROTOCOLS") == Some(*message_type) {
                    if self.atom_id("WM_DELETE_WINDOW") == Some(longs[0]) {
                        events.push(X11SessionEvent::WindowCloseRequested { window: *window });
                    }
                } else if self.atom_id("_NET_ACTIVE_WINDOW") == Some(*message_type) {
                    let target = if *window != 0 && *window != self.root.unwrap_or(0) {
                        *window
                    } else {
                        longs[0]
                    };
                    if target != 0 {
                        events.extend(self.activate_window(target));
                    }
                } else if self.atom_id("_NET_CURRENT_DESKTOP") == Some(*message_type) {
                    events.extend(self.set_current_workspace(longs[0]));
                } else if self.atom_id("_NET_WM_DESKTOP") == Some(*message_type) {
                    let workspace = if longs[0] == u32::MAX || longs[0] == u32::MAX - 1 {
                        None
                    } else {
                        Some(longs[0])
                    };
                    events.extend(self.set_window_workspace(*window, workspace));
                } else if self.atom_id("_NET_CLOSE_WINDOW") == Some(*message_type) {
                    events.push(X11SessionEvent::WindowCloseRequested { window: *window });
                }
                events
            }
            X11Event::Expose {
                window,
                x,
                y,
                width,
                height,
                count,
            } => vec![X11SessionEvent::Exposed {
                window: *window,
                x: *x,
                y: *y,
                width: *width,
                height: *height,
                count: *count,
            }],
            X11Event::KeyPress { .. }
            | X11Event::KeyRelease { .. }
            | X11Event::ButtonPress { .. }
            | X11Event::ButtonRelease { .. }
            | X11Event::MotionNotify { .. }
            | X11Event::EnterNotify { .. }
            | X11Event::LeaveNotify { .. }
            | X11Event::FocusIn { .. }
            | X11Event::FocusOut { .. } => {
                let input = self.handle_input_event(event);
                vec![X11SessionEvent::Input(input)]
            }
            X11Event::CreateNotify {
                parent,
                window,
                x,
                y,
                width,
                height,
                border_width,
                override_redirect,
            } => {
                if !self.windows.contains_key(window) {
                    self.make_window(
                        *window,
                        *parent,
                        X11Geometry {
                            x: *x,
                            y: *y,
                            width: *width,
                            height: *height,
                            border_width: *border_width,
                        },
                        *override_redirect,
                    );
                    vec![X11SessionEvent::WindowCreated { window: *window }]
                } else {
                    Vec::new()
                }
            }
            X11Event::MapRequest { parent, window } => {
                vec![X11SessionEvent::MapRequest {
                    parent: *parent,
                    window: *window,
                }]
            }
            X11Event::ConfigureRequest {
                parent,
                window,
                x,
                y,
                width,
                height,
                value_mask,
                ..
            } => vec![X11SessionEvent::ConfigureRequest {
                parent: *parent,
                window: *window,
                x: *x,
                y: *y,
                width: *width,
                height: *height,
                value_mask: *value_mask,
            }],
            X11Event::MappingNotify {
                request,
                first_keycode,
                count,
            } => {
                // Keyboard/modifier mapping changed on the server: queue a
                // fresh GetKeyboardMapping read (executed by X11Session).
                // MappingNotify detail: 0=Modifier, 1=Keyboard, 2=Pointer.
                if *request == 0 || *request == 1 {
                    self.queue_action(X11Action::RefreshKeyboardMapping {
                        first_keycode: *first_keycode,
                        count: *count,
                    });
                }
                vec![X11SessionEvent::MappingChanged {
                    request: *request,
                    first_keycode: *first_keycode,
                    count: *count,
                }]
            }
            X11Event::SelectionNotify {
                requestor,
                selection,
                target,
                property,
                time,
            } => vec![X11SessionEvent::SelectionNotify {
                requestor: *requestor,
                selection: *selection,
                target: *target,
                property: *property,
                time: *time,
            }],
            X11Event::SelectionRequest {
                owner,
                requestor,
                selection,
                target,
                property,
                time,
            } => vec![X11SessionEvent::SelectionRequest {
                owner: *owner,
                requestor: *requestor,
                selection: *selection,
                target: *target,
                property: *property,
                time: *time,
            }],
            X11Event::SelectionClear {
                owner,
                selection,
                time,
            } => vec![X11SessionEvent::SelectionClear {
                owner: *owner,
                selection: *selection,
                time: *time,
            }],
            X11Event::GenericEvent {
                extension,
                evtype,
                device_id,
                data,
            } => {
                if self.extensions.xinput2_opcode == Some(*extension) {
                    match *evtype {
                        XI_RAW_KEY_PRESS | XI_RAW_KEY_RELEASE => {
                            let (_, detail) = parse_xi_raw_event(*evtype, data, *device_id)
                                .unwrap_or((*device_id, 0));
                            let keycode = detail as u8;
                            let pressed = *evtype == XI_RAW_KEY_PRESS;
                            let time = data
                                .get(0..4)
                                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                                .unwrap_or(0);
                            if pressed {
                                self.input.keys_down.insert(keycode);
                            } else {
                                self.input.keys_down.remove(&keycode);
                            }
                            let state_mask = self.input.modifiers
                                | self.keyboard_map.modifier_mask_for_keycode(keycode);
                            let keysym = self
                                .keyboard_map
                                .keysym_for(keycode, state_mask)
                                .unwrap_or(0);
                            let base_keysym = self
                                .keyboard_map
                                .base_keysym(keycode)
                                .unwrap_or(0);
                            let key = X11KeyEvent {
                                keycode,
                                time,
                                window: 0,
                                state: state_mask,
                                pressed,
                                keysym,
                                base_keysym,
                            };
                            self.input.last_key = Some(key);
                            vec![X11SessionEvent::Input(X11InputEvent::RawKey {
                                keycode,
                                time,
                                pressed,
                                state: state_mask,
                            })]
                        }
                        XI_RAW_BUTTON_PRESS | XI_RAW_BUTTON_RELEASE => {
                            let (_, detail) = parse_xi_raw_event(*evtype, data, *device_id)
                                .unwrap_or((*device_id, 0));
                            let button = detail as u8;
                            let pressed = *evtype == XI_RAW_BUTTON_PRESS;
                            let time = data
                                .get(0..4)
                                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                                .unwrap_or(0);
                            if pressed {
                                self.input.buttons_down.insert(button);
                            } else {
                                self.input.buttons_down.remove(&button);
                            }
                            vec![X11SessionEvent::Input(X11InputEvent::RawButton {
                                button,
                                time,
                                pressed,
                                x: self.input.absolute_pointer.map(|p| p.0),
                                y: self.input.absolute_pointer.map(|p| p.1),
                                state: self.input.modifiers,
                            })]
                        }
                        XI_RAW_MOTION => {
                            let time = data
                                .get(0..4)
                                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                                .unwrap_or(0);
                            vec![X11SessionEvent::Input(X11InputEvent::RawMotion {
                                time,
                                x: self.input.absolute_pointer.map(|p| p.0),
                                y: self.input.absolute_pointer.map(|p| p.1),
                                state: self.input.modifiers,
                            })]
                        }
                        XI_KEY_PRESS | XI_KEY_RELEASE | XI_BUTTON_PRESS
                        | XI_BUTTON_RELEASE | XI_MOTION | XI_TOUCH_BEGIN
                        | XI_TOUCH_UPDATE | XI_TOUCH_END => {
                            self.handle_xi_device_event(*evtype, data)
                        }
                        _ => Vec::new(),
                    }
                } else {
                    Vec::new()
                }
            }
            X11Event::ExtensionEvent { code, detail, data } => {
                if self.extensions.randr_first_event == Some(*code)
                    || self
                        .extensions
                        .randr_first_event
                        .is_some_and(|first| code == &first.wrapping_add(1))
                {
                    let mut events = vec![X11SessionEvent::RandrEvent {
                        code: *code,
                        detail: *detail,
                    }];
                    // Hotplug/output-change details trigger a RandR refresh
                    // in the session (which re-queries primary + outputs).
                    if let Some((kind, output)) = parse_randr_event(*code, *detail, data) {
                        events.push(X11SessionEvent::RandrEvent {
                            code: *code,
                            detail: kind,
                        });
                        let _ = output;
                    }
                    events
                } else {
                    Vec::new()
                }
            }
            X11Event::Unknown { .. } => Vec::new(),
        }
    }

    /// Translate an XI2 (non-raw) device event into session input events.
    /// Absolute valuators give root coordinates; valuators >= 2 are treated
    /// as scroll axes and emitted as Wheel deltas.
    fn handle_xi_device_event(&mut self, evtype: u16, data: &[u8]) -> Vec<X11SessionEvent> {
        let Some(info) = parse_xi_device_event(evtype, data) else {
            return Vec::new();
        };
        let state_mask = (info.modifiers & 0xff) as u16;
        self.input.modifiers = state_mask;
        let root_x = info.root_x.or_else(|| info.value_of(0));
        let root_y = info.root_y.or_else(|| info.value_of(1));
        if root_x.is_some() && root_y.is_some() {
            self.input.absolute_pointer = Some((root_x.unwrap(), root_y.unwrap()));
            self.input.root_pointer = (
                root_x.unwrap().round().clamp(i16::MIN as f64, i16::MAX as f64) as i16,
                root_y.unwrap().round().clamp(i16::MIN as f64, i16::MAX as f64) as i16,
            );
        }
        // Scroll valuators: any valuator beyond X/Y is a wheel axis.  The
        // first extra valuator is vertical, the second horizontal.
        let mut wheel_dx = 0.0f64;
        let mut wheel_dy = 0.0f64;
        let mut extra_index = 0usize;
        for (number, value) in &info.valuators {
            if *number < 2 {
                continue;
            }
            let previous = self.input.scroll_valuators.insert(*number, *value);
            let delta = match previous {
                Some(prev) => *value - prev,
                None => *value,
            };
            if extra_index == 0 {
                wheel_dy += delta;
            } else {
                wheel_dx += delta;
            }
            extra_index += 1;
        }
        let mut events = Vec::new();
        let input = match evtype {
            XI_KEY_PRESS | XI_KEY_RELEASE => {
                let keycode = info.detail as u8;
                let pressed = evtype == XI_KEY_PRESS;
                if pressed {
                    self.input.keys_down.insert(keycode);
                } else {
                    self.input.keys_down.remove(&keycode);
                }
                let keysym = self.keyboard_map.keysym_for(keycode, state_mask).unwrap_or(0);
                let base_keysym = self.keyboard_map.base_keysym(keycode).unwrap_or(0);
                let key = X11KeyEvent {
                    keycode,
                    time: info.time,
                    window: info.event_window,
                    state: state_mask,
                    pressed,
                    keysym,
                    base_keysym,
                };
                self.input.last_key = Some(key);
                if pressed {
                    X11InputEvent::KeyPress(key)
                } else {
                    X11InputEvent::KeyRelease(key)
                }
            }
            XI_BUTTON_PRESS | XI_BUTTON_RELEASE => {
                let button = info.detail as u8;
                let pressed = evtype == XI_BUTTON_PRESS;
                if pressed {
                    self.input.buttons_down.insert(button);
                } else {
                    self.input.buttons_down.remove(&button);
                }
                let pointer = X11PointerEvent {
                    button,
                    time: info.time,
                    window: info.event_window,
                    x: info.event_x.map(|v| v.round() as i16).unwrap_or(self.input.pointer.0),
                    y: info.event_y.map(|v| v.round() as i16).unwrap_or(self.input.pointer.1),
                    root_x: self.input.root_pointer.0,
                    root_y: self.input.root_pointer.1,
                    state: state_mask,
                };
                self.input.last_pointer = Some(pointer);
                if pressed {
                    X11InputEvent::ButtonPress(pointer)
                } else {
                    X11InputEvent::ButtonRelease(pointer)
                }
            }
            XI_TOUCH_BEGIN => X11InputEvent::TouchBegin {
                slot: info.detail,
                time: info.time,
                x: root_x,
                y: root_y,
                window: info.event_window,
            },
            XI_TOUCH_UPDATE => X11InputEvent::TouchUpdate {
                slot: info.detail,
                time: info.time,
                x: root_x,
                y: root_y,
            },
            XI_TOUCH_END => X11InputEvent::TouchEnd {
                slot: info.detail,
                time: info.time,
            },
            _ => X11InputEvent::Motion(X11PointerEvent {
                button: 0,
                time: info.time,
                window: info.event_window,
                x: info.event_x.map(|v| v.round() as i16).unwrap_or(self.input.pointer.0),
                y: info.event_y.map(|v| v.round() as i16).unwrap_or(self.input.pointer.1),
                root_x: self.input.root_pointer.0,
                root_y: self.input.root_pointer.1,
                state: state_mask,
            }),
        };
        events.push(X11SessionEvent::Input(input));
        if wheel_dx != 0.0 || wheel_dy != 0.0 {
            events.push(X11SessionEvent::Input(X11InputEvent::Wheel {
                time: info.time,
                x: root_x,
                y: root_y,
                dx: wheel_dx,
                dy: wheel_dy,
                state: state_mask,
            }));
        }
        events
    }

    fn handle_input_event(&mut self, event: &X11Event) -> X11InputEvent {
        match event {
            X11Event::KeyPress {
                keycode,
                time,
                event,
                state,
                ..
            } => {
                self.input.keys_down.insert(*keycode);
                self.input.modifiers = *state;
                let key = X11KeyEvent {
                    keycode: *keycode,
                    time: *time,
                    window: *event,
                    state: *state,
                    pressed: true,
                    keysym: self.keyboard_map.keysym_for(*keycode, *state).unwrap_or(0),
                    base_keysym: self.keyboard_map.base_keysym(*keycode).unwrap_or(0),
                };
                self.input.last_key = Some(key);
                X11InputEvent::KeyPress(key)
            }
            X11Event::KeyRelease {
                keycode,
                time,
                event,
                state,
                ..
            } => {
                self.input.keys_down.remove(keycode);
                self.input.modifiers = *state;
                let key = X11KeyEvent {
                    keycode: *keycode,
                    time: *time,
                    window: *event,
                    state: *state,
                    pressed: false,
                    keysym: self.keyboard_map.keysym_for(*keycode, *state).unwrap_or(0),
                    base_keysym: self.keyboard_map.base_keysym(*keycode).unwrap_or(0),
                };
                self.input.last_key = Some(key);
                X11InputEvent::KeyRelease(key)
            }
            X11Event::ButtonPress {
                button,
                time,
                root_x,
                root_y,
                event,
                event_x,
                event_y,
                state,
                ..
            } => {
                self.input.buttons_down.insert(*button);
                self.input.modifiers = *state;
                self.input.pointer = (*event_x, *event_y);
                self.input.root_pointer = (*root_x, *root_y);
                self.input.pointer_window = Some(*event);
                let pointer = X11PointerEvent {
                    button: *button,
                    time: *time,
                    window: *event,
                    x: *event_x,
                    y: *event_y,
                    root_x: *root_x,
                    root_y: *root_y,
                    state: *state,
                };
                self.input.last_pointer = Some(pointer);
                X11InputEvent::ButtonPress(pointer)
            }
            X11Event::ButtonRelease {
                button,
                time,
                root_x,
                root_y,
                event,
                event_x,
                event_y,
                state,
                ..
            } => {
                self.input.buttons_down.remove(button);
                self.input.modifiers = *state;
                self.input.pointer = (*event_x, *event_y);
                self.input.root_pointer = (*root_x, *root_y);
                self.input.pointer_window = Some(*event);
                let pointer = X11PointerEvent {
                    button: *button,
                    time: *time,
                    window: *event,
                    x: *event_x,
                    y: *event_y,
                    root_x: *root_x,
                    root_y: *root_y,
                    state: *state,
                };
                self.input.last_pointer = Some(pointer);
                X11InputEvent::ButtonRelease(pointer)
            }
            X11Event::MotionNotify {
                time,
                root_x,
                root_y,
                event,
                event_x,
                event_y,
                state,
                ..
            } => {
                self.input.modifiers = *state;
                self.input.pointer = (*event_x, *event_y);
                self.input.root_pointer = (*root_x, *root_y);
                self.input.pointer_window = Some(*event);
                let pointer = X11PointerEvent {
                    button: 0,
                    time: *time,
                    window: *event,
                    x: *event_x,
                    y: *event_y,
                    root_x: *root_x,
                    root_y: *root_y,
                    state: *state,
                };
                self.input.last_pointer = Some(pointer);
                X11InputEvent::Motion(pointer)
            }
            X11Event::FocusIn { event, .. } => {
                self.input.focus = Some(*event);
                X11InputEvent::FocusIn { window: *event }
            }
            X11Event::FocusOut { event, .. } => {
                if self.input.focus == Some(*event) {
                    self.input.focus = None;
                }
                X11InputEvent::FocusOut { window: *event }
            }
            X11Event::EnterNotify {
                event,
                event_x,
                event_y,
                ..
            } => {
                self.input.pointer = (*event_x, *event_y);
                self.input.pointer_window = Some(*event);
                X11InputEvent::Enter {
                    window: *event,
                    x: *event_x,
                    y: *event_y,
                }
            }
            X11Event::LeaveNotify { event, .. } => {
                if self.input.pointer_window == Some(*event) {
                    self.input.pointer_window = None;
                }
                X11InputEvent::Leave { window: *event }
            }
            _ => X11InputEvent::FocusOut { window: 0 },
        }
    }

    pub fn activate_window(&mut self, window: Window) -> Vec<X11SessionEvent> {
        if self.active_window == Some(window) {
            return Vec::new();
        }
        self.active_window = Some(window);
        self.update_ewmh_active();
        vec![X11SessionEvent::ActiveWindowChanged {
            window: Some(window),
        }]
    }

    pub fn set_current_workspace(&mut self, workspace: u32) -> Vec<X11SessionEvent> {
        if self.current_workspace == workspace {
            return Vec::new();
        }
        self.current_workspace = workspace;
        if self.ewmh_enabled {
            if let Some(root) = self.root {
                self.queue_change_property_u32(
                    root,
                    "_NET_CURRENT_DESKTOP",
                    "CARDINAL",
                    &[workspace],
                );
            }
        }
        vec![X11SessionEvent::WorkspaceChanged { workspace }]
    }

    pub fn set_window_workspace(
        &mut self,
        window: Window,
        workspace: Option<u32>,
    ) -> Vec<X11SessionEvent> {
        let Some(entry) = self.windows.get_mut(&window) else {
            return Vec::new();
        };
        let sticky = workspace.is_none();
        let next = if sticky { Some(u32::MAX) } else { workspace };
        if entry.workspace == next && entry.sticky == sticky {
            return Vec::new();
        }
        entry.workspace = next;
        entry.sticky = sticky;
        self.update_ewmh_workspace_window(window);
        vec![X11SessionEvent::WindowWorkspaceChanged { window, workspace }]
    }

    pub fn apply_property_reply(
        &mut self,
        window: Window,
        property: Atom,
        reply: &PropertyReply,
    ) -> Vec<X11SessionEvent> {
        if reply.type_ == 0 && reply.format == 0 && reply.value.is_empty() {
            return Vec::new();
        }
        self.apply_property_value(window, property, reply.type_, reply.format, &reply.value)
    }

    /// Apply a property value (from GetProperty or a test/injected reply).
    pub fn apply_property_value(
        &mut self,
        window: Window,
        property: Atom,
        type_: Atom,
        format: u8,
        data: &[u8],
    ) -> Vec<X11SessionEvent> {
        let _ = (type_, format);
        let Some(name) = self.atoms.name(property).map(str::to_string) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        if self.root == Some(window) {
            let rendered = match format {
                32 => decode_property_u32(data)
                    .iter()
                    .map(|value| value.to_string())
                    .collect::<Vec<_>>()
                    .join(","),
                16 => data
                    .chunks_exact(2)
                    .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]).to_string())
                    .collect::<Vec<_>>()
                    .join(","),
                _ => decode_property_string(data),
            };
            if self.root_properties.get(&name).map(String::as_str) != Some(rendered.as_str()) {
                self.root_properties.insert(name.clone(), rendered);
            }
        }
        match name.as_str() {
            "WM_NAME" | "_NET_WM_NAME" | "_NET_WM_VISIBLE_NAME" => {
                if self.root == Some(window) {
                    return events;
                }
                let text = decode_property_string(data);
                if !self.windows.contains_key(&window) {
                    self.make_window(window, 0, X11Geometry::default(), false);
                }
                if let Some(entry) = self.windows.get_mut(&window) {
                    if entry.title != text {
                        entry.title = text.clone();
                        events.push(X11SessionEvent::WindowTitleChanged {
                            window,
                            title: text,
                        });
                    }
                }
            }
            "WM_CLASS" => {
                if self.root == Some(window) {
                    return events;
                }
                let mut parts = data.split(|byte| *byte == 0);
                let instance = parts
                    .next()
                    .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
                    .unwrap_or_default();
                let class = parts
                    .next()
                    .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
                    .unwrap_or_default();
                if !self.windows.contains_key(&window) {
                    self.make_window(window, 0, X11Geometry::default(), false);
                }
                if let Some(entry) = self.windows.get_mut(&window) {
                    if entry.instance_name != instance || entry.class_name != class {
                        entry.instance_name = instance.clone();
                        entry.class_name = class.clone();
                        events.push(X11SessionEvent::WindowClassChanged {
                            window,
                            instance_name: instance,
                            class_name: class,
                        });
                    }
                }
            }
            "_NET_WM_WINDOW_TYPE" | "WM_WINDOW_TYPE" => {
                if self.root == Some(window) {
                    return events;
                }
                let atoms = decode_property_u32(data);
                if !self.windows.contains_key(&window) {
                    self.make_window(window, 0, X11Geometry::default(), false);
                }
                let first = atoms.first().copied().unwrap_or(0);
                let type_name = self.atoms.name(first).unwrap_or("").to_string();
                let new_type = WindowType::from_atom_name(&type_name, first);
                if let Some(entry) = self.windows.get_mut(&window) {
                    if entry.window_type != new_type || entry.type_atoms != atoms {
                        entry.window_type = new_type;
                        entry.type_atoms = atoms;
                        events.push(X11SessionEvent::WindowTypeChanged {
                            window,
                            window_type: new_type,
                        });
                    }
                }
            }
            "_NET_WM_DESKTOP" => {
                let value = decode_property_u32(data).first().copied().unwrap_or(0);
                let workspace = if value == u32::MAX || value == u32::MAX - 1 {
                    None
                } else {
                    Some(value)
                };
                events.extend(self.set_window_workspace(window, workspace));
            }
            "_NET_WM_PID" => {
                let pid = decode_property_u32(data).first().copied();
                if !self.windows.contains_key(&window) {
                    self.make_window(window, 0, X11Geometry::default(), false);
                }
                if let Some(entry) = self.windows.get_mut(&window) {
                    entry.pid = pid;
                }
            }
            "WM_PROTOCOLS" => {
                let protocols = decode_property_u32(data);
                if let Some(entry) = self.windows.get_mut(&window) {
                    entry.protocols = protocols;
                }
            }
            "_NET_WM_STATE" => {
                let states = decode_property_u32(data);
                if let Some(entry) = self.windows.get_mut(&window) {
                    entry.states = states;
                }
            }
            "_NET_WM_STRUT" | "_NET_WM_STRUT_PARTIAL" => {
                let values = decode_property_u32(data);
                if values.len() >= 4 {
                    let strut = (values[0], values[1], values[2], values[3]);
                    if let Some(entry) = self.windows.get_mut(&window) {
                        entry.strut = Some(strut);
                    }
                }
            }
            "_NET_CURRENT_DESKTOP" if self.root == Some(window) => {
                let workspace = decode_property_u32(data).first().copied().unwrap_or(0);
                if workspace != self.current_workspace {
                    self.current_workspace = workspace;
                    events.push(X11SessionEvent::WorkspaceChanged { workspace });
                }
            }
            "_NET_ACTIVE_WINDOW" if self.root == Some(window) => {
                let value = decode_property_u32(data).first().copied().unwrap_or(0);
                let next = if value == 0 { None } else { Some(value) };
                if next != self.active_window {
                    self.active_window = next;
                    events.push(X11SessionEvent::ActiveWindowChanged { window: next });
                }
            }
            "_NET_NUMBER_OF_DESKTOPS" if self.root == Some(window) => {
                let count = decode_property_u32(data)
                    .first()
                    .copied()
                    .unwrap_or(self.number_of_desktops)
                    .max(1);
                if count != self.number_of_desktops {
                    self.number_of_desktops = count;
                    events.push(X11SessionEvent::DesktopCountChanged { count });
                }
            }
            "_NET_DESKTOP_NAMES" if self.root == Some(window) => {
                let names: Vec<String> = data
                    .split(|byte| *byte == 0)
                    .filter(|part| !part.is_empty())
                    .map(|part| String::from_utf8_lossy(part).into_owned())
                    .collect();
                if names != self.workspace_names {
                    self.workspace_names = names.clone();
                    events.push(X11SessionEvent::WorkspaceNamesChanged { names });
                }
            }
            "_NET_CLIENT_LIST" | "_NET_CLIENT_LIST_STACKING" if self.root == Some(window) => {
                let windows = decode_property_u32(data);
                if windows != self.client_list {
                    self.client_list = windows.clone();
                    events.push(X11SessionEvent::ClientListChanged { windows });
                }
            }
            _ => {}
        }
        events
    }

    /// Clear/update the cached field when a tracked property is deleted.
    pub fn clear_property(&mut self, window: Window, property: Atom) -> Vec<X11SessionEvent> {
        let Some(name) = self.atoms.name(property).map(str::to_string) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        if self.root == Some(window) {
            self.root_properties.remove(&name);
        }
        match name.as_str() {
            "WM_NAME" | "_NET_WM_NAME" | "_NET_WM_VISIBLE_NAME" => {
                if let Some(entry) = self.windows.get_mut(&window) {
                    if !entry.title.is_empty() {
                        entry.title.clear();
                        events.push(X11SessionEvent::WindowTitleChanged {
                            window,
                            title: String::new(),
                        });
                    }
                }
            }
            "WM_CLASS" => {
                if let Some(entry) = self.windows.get_mut(&window) {
                    if !entry.instance_name.is_empty() || !entry.class_name.is_empty() {
                        entry.instance_name.clear();
                        entry.class_name.clear();
                        events.push(X11SessionEvent::WindowClassChanged {
                            window,
                            instance_name: String::new(),
                            class_name: String::new(),
                        });
                    }
                }
            }
            "_NET_WM_DESKTOP" => {
                events.extend(self.set_window_workspace(window, None));
            }
            "_NET_WM_WINDOW_TYPE" | "WM_WINDOW_TYPE" => {
                if let Some(entry) = self.windows.get_mut(&window) {
                    entry.window_type = WindowType::Normal;
                    entry.type_atoms.clear();
                    events.push(X11SessionEvent::WindowTypeChanged {
                        window,
                        window_type: WindowType::Normal,
                    });
                }
            }
            "_NET_WM_PID" => {
                if let Some(entry) = self.windows.get_mut(&window) {
                    entry.pid = None;
                }
            }
            "WM_PROTOCOLS" => {
                if let Some(entry) = self.windows.get_mut(&window) {
                    entry.protocols.clear();
                }
            }
            "_NET_WM_STATE" => {
                if let Some(entry) = self.windows.get_mut(&window) {
                    entry.states.clear();
                }
            }
            _ => {}
        }
        events
    }
}

impl AtomCache {
    fn entries_supported(&self) -> impl Iterator<Item = Atom> + '_ {
        EWMH_ATOM_NAMES
            .iter()
            .filter_map(|name| self.id(name))
            .collect::<Vec<_>>()
            .into_iter()
    }
}

fn decode_property_u32(data: &[u8]) -> Vec<u32> {
    data.chunks_exact(4)
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

fn decode_property_string(data: &[u8]) -> String {
    let trimmed = data
        .iter()
        .position(|byte| *byte == 0)
        .map(|index| &data[..index])
        .unwrap_or(data);
    String::from_utf8_lossy(trimmed).into_owned()
}

/// A live X11 session combining a [`X11Client`] with [`X11State`].
///
/// No connection is opened on construction; use [`X11Session::connect`] or
/// inject a transport with [`X11Session::from_transport`].
pub struct X11Session {
    client: Option<X11Client>,
    state: X11State,
    address: Option<DisplayTarget>,
    config: ClientConfig,
    events: VecDeque<X11SessionEvent>,
}

impl X11Session {
    /// Connect explicitly to a display string.
    pub fn connect(display: &str) -> Result<Self, X11Error> {
        Self::connect_with_config(display, ClientConfig::default())
    }

    pub fn connect_with_config(display: &str, mut config: ClientConfig) -> Result<Self, X11Error> {
        let target = DisplayTarget::parse(display)?;
        config.display_number = target.display;
        config.screen_index = target.screen;
        if config.auth.is_none() && config.read_authority {
            config.auth = load_auth(config.authority_path.as_deref(), target.display)?;
        }
        let transport = target.connect(config.timeout)?;
        let client = X11Client::from_transport(transport, config.clone())?;
        let mut state = X11State::new();
        state.apply_setup(client.setup());
        let mut events = VecDeque::new();
        events.push_back(X11SessionEvent::Connected);
        Ok(Self {
            client: Some(client),
            state,
            address: Some(target),
            config,
            events,
        })
    }

    /// Build a session from an already-connected client.
    pub fn from_client(client: X11Client) -> Self {
        let mut state = X11State::new();
        state.apply_setup(client.setup());
        let config = ClientConfig::headless();
        let mut events = VecDeque::new();
        events.push_back(X11SessionEvent::Connected);
        Self {
            client: Some(client),
            state,
            address: None,
            config,
            events,
        }
    }

    /// Perform the handshake over an injected transport (for mocks/tests).
    pub fn from_transport(
        transport: Box<dyn Transport>,
        config: ClientConfig,
    ) -> Result<Self, X11Error> {
        let client = X11Client::from_transport(transport, config.clone())?;
        let mut session = Self::from_client(client);
        session.config = config;
        Ok(session)
    }

    pub fn client(&self) -> Option<&X11Client> {
        self.client.as_ref()
    }

    pub fn client_mut(&mut self) -> Option<&mut X11Client> {
        self.client.as_mut()
    }

    pub fn state(&self) -> &X11State {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut X11State {
        &mut self.state
    }

    pub fn is_connected(&self) -> bool {
        self.client.is_some() && self.state.phase == ConnectionPhase::Connected
    }

    pub fn take_events(&mut self) -> Vec<X11SessionEvent> {
        self.events.drain(..).collect()
    }

    fn push_events(&mut self, events: Vec<X11SessionEvent>) {
        self.events.extend(events);
    }

    fn mark_disconnected(&mut self) {
        if self.state.phase != ConnectionPhase::Disconnected {
            self.state.disconnect();
            self.events.push_back(X11SessionEvent::Disconnected);
        }
        self.client = None;
    }

    fn handle_client_error(&mut self, error: &X11Error) {
        let fatal = match error {
            X11Error::ConnectionClosed | X11Error::Timeout => true,
            X11Error::Io(err) => matches!(
                err.kind(),
                std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::NotConnected
            ),
            _ => false,
        };
        if fatal {
            self.mark_disconnected();
        }
    }

    /// Explicitly drop the connection and mark the state disconnected.
    pub fn disconnect(&mut self) {
        if let Some(client) = self.client.as_mut() {
            client.close();
        }
        self.mark_disconnected();
    }

    /// Reconnect using the display/config passed to [`X11Session::connect`].
    pub fn reconnect(&mut self) -> Result<(), X11Error> {
        let Some(address) = self.address.clone() else {
            return Err(X11Error::InvalidDisplay(
                "session has no display address to reconnect".into(),
            ));
        };
        let transport = address.connect(self.config.timeout)?;
        self.reconnect_with_transport(transport, self.config.clone())
    }

    /// Reconnect over an injected transport (deterministic tests).
    pub fn reconnect_with_transport(
        &mut self,
        transport: Box<dyn Transport>,
        config: ClientConfig,
    ) -> Result<(), X11Error> {
        let client = X11Client::from_transport(transport, config.clone())?;
        self.state.reconnect(client.setup());
        self.client = Some(client);
        self.config = config;
        self.events.push_back(X11SessionEvent::Reconnected);
        Ok(())
    }

    /// Inform the state machine about a transport error.
    pub fn note_error(&mut self, error: &X11Error) {
        self.handle_client_error(error);
    }

    /// Discover RandR/XInput2 support, query RandR outputs/CRTCs and select
    /// raw input events. Missing extensions are reported in the returned
    /// status instead of failing the connection.
    pub fn enable_extensions(&mut self) -> X11ExtensionStatus {
        let mut status = X11ExtensionStatus::default();
        let root = self.state.root.unwrap_or(0);
        let setup_screen = self.state.screens.first().cloned();
        let mut randr_opcode = None;
        if let Some(client) = self.client.as_mut() {
            match client.query_extension(EXTENSION_RANDR) {
                Ok(info) if info.usable() => {
                    randr_opcode = Some(info.major_opcode);
                    status.randr_opcode = Some(info.major_opcode);
                    status.randr_first_event = Some(info.first_event);
                    match client.randr_query_version(info.major_opcode, 1, 4) {
                        Ok(version) => {
                            status.randr = true;
                            status.randr_major = version.major;
                            status.randr_minor = version.minor;
                        }
                        Err(error) => status
                            .diagnostics
                            .push(format!("RandR QueryVersion failed: {error}")),
                    }
                    if status.randr {
                        let mask = RANDR_SCREEN_CHANGE_NOTIFY_MASK
                            | RANDR_CRTC_CHANGE_NOTIFY_MASK
                            | RANDR_OUTPUT_CHANGE_NOTIFY_MASK
                            | RANDR_OUTPUT_PROPERTY_NOTIFY_MASK;
                        if let Err(error) = client.randr_select_input(info.major_opcode, root, mask)
                        {
                            status
                                .diagnostics
                                .push(format!("RandR SelectInput failed: {error}"));
                        }
                    }
                }
                Ok(_) => status
                    .diagnostics
                    .push("RandR extension not present".to_string()),
                Err(error) => status
                    .diagnostics
                    .push(format!("RandR QueryExtension failed: {error}")),
            }
            match client.query_extension(EXTENSION_XINPUT) {
                Ok(info) if info.usable() => {
                    status.xinput2_opcode = Some(info.major_opcode);
                    match client.xi_query_version(info.major_opcode, 2, 2) {
                        Ok((major, minor)) => {
                            status.xinput2 = true;
                            status.xinput2_major = major;
                            status.xinput2_minor = minor;
                        }
                        Err(error) => status
                            .diagnostics
                            .push(format!("XInput2 QueryVersion failed: {error}")),
                    }
                    if status.xinput2 {
                        // Hierarchical device events carry absolute valuators;
                        // raw events are kept as a fallback for devices that
                        // only report relative motion.  The state machine
                        // prefers XI2 device events when both arrive so core
                        // and XI2 are never double-dispatched.
                        let masks = [(
                            XI_ALL_DEVICES,
                            xi_raw_event_mask() | xi_device_event_mask(),
                        )];
                        if let Err(error) =
                            client.xi_select_events(info.major_opcode, root, &masks)
                        {
                            status
                                .diagnostics
                                .push(format!("XInput2 SelectEvents failed: {error}"));
                        }
                    }
                }
                Ok(_) => status
                    .diagnostics
                    .push("XInput2 extension not present".to_string()),
                Err(error) => status
                    .diagnostics
                    .push(format!("XInput2 QueryExtension failed: {error}")),
            }
        }
        self.state.extensions = status.clone();
        if let Some(opcode) = randr_opcode {
            if status.randr {
                if let Err(error) = self.refresh_randr_with_opcode(opcode, setup_screen.as_ref()) {
                    self.state
                        .extensions
                        .diagnostics
                        .push(format!("RandR resources query failed: {error}"));
                    self.handle_client_error(&error);
                    status = self.state.extensions.clone();
                } else {
                    status = self.state.extensions.clone();
                }
            }
        }
        if let Some(client) = self.client.as_mut() {
            let _ = client.flush();
        }
        self.events.push_back(X11SessionEvent::ExtensionsChanged {
            status: status.clone(),
        });
        status
    }

    /// Re-query RandR outputs (for hotplug/change events).
    pub fn refresh_randr(&mut self) {
        let Some(opcode) = self.state.extensions.randr_opcode else {
            return;
        };
        let setup_screen = self.state.screens.first().cloned();
        match self.refresh_randr_with_opcode(opcode, setup_screen.as_ref()) {
            Ok(()) => {}
            Err(error) => {
                self.state
                    .extensions
                    .diagnostics
                    .push(format!("RandR refresh failed: {error}"));
                self.handle_client_error(&error);
            }
        }
    }

    fn refresh_randr_with_opcode(
        &mut self,
        opcode: u8,
        setup_screen: Option<&X11Screen>,
    ) -> Result<(), X11Error> {
        let root = self.state.root.unwrap_or(0);
        let client = self
            .client
            .as_mut()
            .ok_or(X11Error::ConnectionClosed)?;
        let resources = match client.randr_get_screen_resources(opcode, root, true) {
            Ok(resources) => resources,
            Err(_) => client.randr_get_screen_resources(opcode, root, false)?,
        };
        // Server-reported primary output (RRGetOutputPrimary).  Diagnostics
        // only on failure; output marking below falls back to first output.
        let server_primary = client
            .randr_get_output_primary(opcode, root)
            .unwrap_or(0);
        self.state.randr_primary_output = server_primary;
        let mut outputs = Vec::new();
        for output_id in &resources.outputs {
            let info = match client.randr_get_output_info(
                opcode,
                *output_id,
                resources.config_timestamp,
            ) {
                Ok(info) => info,
                Err(_) => continue,
            };
            if !info.connected() {
                continue;
            }
            let Some(crtc_id) = info.crtc else { continue };
            let crtc = match client
                .randr_get_crtc_info(opcode, crtc_id, resources.config_timestamp)
            {
                Ok(crtc) => crtc,
                Err(_) => continue,
            };
            if crtc.width == 0 || crtc.height == 0 {
                continue;
            }
            let refresh_mhz = resources
                .modes
                .iter()
                .find(|mode| mode.id == crtc.mode)
                .map(|mode| mode.refresh_mhz)
                .or_else(|| {
                    let mode_id = *info.preferred.first()?;
                    resources
                        .modes
                        .iter()
                        .find(|mode| mode.id == mode_id)
                        .map(|mode| mode.refresh_mhz)
                })
                .unwrap_or(0);
            let primary = if server_primary != 0 {
                *output_id == server_primary
            } else {
                outputs.is_empty()
            };
            // Best-effort CRTC transform (rotation matrix) when RandR >= 1.3
            // reports one; failures leave the CRTC rotation untouched.
            let rotation = if self.state.extensions.randr_major > 1
                || (self.state.extensions.randr_major == 1 && self.state.extensions.randr_minor >= 3)
            {
                let _ = client.randr_get_crtc_transform(opcode, crtc_id);
                crtc.rotation
            } else {
                crtc.rotation
            };
            outputs.push(X11Output {
                index: outputs.len(),
                name: if info.name.is_empty() {
                    format!("X11-{output_id}")
                } else {
                    info.name.clone()
                },
                root,
                geometry: X11Geometry {
                    x: crtc.x,
                    y: crtc.y,
                    width: crtc.width,
                    height: crtc.height,
                    border_width: 0,
                },
                width_mm: info.mm_width.min(u16::MAX as u32) as u16,
                height_mm: info.mm_height.min(u16::MAX as u32) as u16,
                depth: setup_screen.map(|s| s.root_depth).unwrap_or(24),
                visual: setup_screen.map(|s| s.root_visual).unwrap_or(0),
                primary,
                refresh_mhz,
                output_id: *output_id,
                crtc_id,
                rotation,
            });
        }
        if outputs.is_empty() {
            // Keep the setup screen as a fallback output when RandR reports
            // nothing usable (for example during output reconfiguration).
            let _ = client.flush();
            return Ok(());
        }
        // Ensure exactly one primary: if the server primary was not among
        // the connected outputs, fall back to the first output.
        if !outputs.iter().any(|output| output.primary) {
            if let Some(first) = outputs.first_mut() {
                first.primary = true;
            }
        }
        let changed = self.state.outputs != outputs;
        self.state.randr_timestamp = resources.timestamp;
        self.state.randr_config_timestamp = resources.config_timestamp;
        if changed {
            self.state.outputs = outputs.clone();
            if let Some(primary) = outputs.iter().find(|o| o.primary).or_else(|| outputs.first()) {
                if let Some(screen) = self.state.screens.first_mut() {
                    screen.width = primary.geometry.width;
                    screen.height = primary.geometry.height;
                }
            }
            self.events
                .push_back(X11SessionEvent::OutputsChanged { outputs });
        }
        Ok(())
    }

    /// Query XRender/Composite presence for status reporting.  No rendering
    /// or redirect bridge is implemented; results are surfaced through
    /// [`X11ExtensionStatus`] diagnostics/summary so shells can see the gap.
    pub fn probe_render_extensions(&mut self) -> X11ExtensionStatus {
        let mut status = self.state.extensions.clone();
        if let Some(client) = self.client.as_mut() {
            match client.query_extension(EXTENSION_XRENDER) {
                Ok(info) if info.usable() => {
                    status.xrender = true;
                    status.xrender_opcode = Some(info.major_opcode);
                    status.diagnostics.push(
                        "XRender present; no rendering bridge (status only)".to_string(),
                    );
                }
                Ok(_) => status
                    .diagnostics
                    .push("XRender extension not present".to_string()),
                Err(error) => status.diagnostics.push(format!(
                    "XRender QueryExtension failed (no bridge): {error}"
                )),
            }
            match client.query_extension(EXTENSION_COMPOSITE) {
                Ok(info) if info.usable() => {
                    status.composite = true;
                    status.composite_opcode = Some(info.major_opcode);
                    status.diagnostics.push(
                        "Composite present; no redirect bridge (status only)".to_string(),
                    );
                }
                Ok(_) => status
                    .diagnostics
                    .push("Composite extension not present".to_string()),
                Err(error) => status.diagnostics.push(format!(
                    "Composite QueryExtension failed (no bridge): {error}"
                )),
            }
        }
        self.state.extensions = status.clone();
        self.events.push_back(X11SessionEvent::ExtensionsChanged {
            status: status.clone(),
        });
        status
    }

    /// Read the server keyboard and modifier mapping into the state model.
    /// On failure the deterministic fallback remains in place and an
    /// extension diagnostic is recorded.
    pub fn refresh_keyboard_mapping(&mut self) -> Result<X11KeyboardMap, X11Error> {
        match self.refresh_keyboard_mapping_full() {
            Ok(map) => Ok(map),
            Err(error) => {
                self.state.extensions.diagnostics.push(format!(
                    "X11 keyboard mapping query failed (US fallback): {error}"
                ));
                self.handle_client_error(&error);
                Err(error)
            }
        }
    }

    /// Request clipboard/primary text via ConvertSelection.  The reply
    /// arrives as SelectionNotify followed by PropertyNotify on the
    /// requestor window; the state machine caches the resulting text.
    pub fn request_selection_text(
        &mut self,
        selection_name: &str,
        time: u32,
    ) -> Result<(), X11Error> {
        let selection = self.intern_atom(selection_name, false)?;
        let target = self.intern_atom("UTF8_STRING", false)?;
        let property = self.intern_atom("KANI_SELECTION", false)?;
        let requestor = self.state.root.unwrap_or(0);
        if requestor == 0 {
            return Err(X11Error::InvalidProtocol("no root window".into()));
        }
        let request = ConvertSelection {
            requestor,
            selection,
            target,
            property,
            time,
        };
        let result = {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            client.convert_selection(&request)
        };
        match result {
            Ok(_) => {
                self.state.selection_pending_property = Some(property);
                Ok(())
            }
            Err(error) => {
                self.handle_client_error(&error);
                Err(error)
            }
        }
    }

    /// Cache selection text read from a property (SelectionNotify flow).
    pub fn apply_selection_text(&mut self, selection_name: &str, text: &str) {
        match selection_name {
            "PRIMARY" => self.state.selection_primary = text.to_string(),
            _ => self.state.selection_clipboard = text.to_string(),
        }
    }

    /// Set the RandR primary output on the server.
    pub fn set_randr_primary(&mut self, output_id: u32) -> Result<(), X11Error> {
        let opcode = self
            .state
            .extensions
            .randr_opcode
            .ok_or(X11Error::InvalidProtocol("RandR not available".into()))?;
        let root = self.state.root.unwrap_or(0);
        let result = {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            client.randr_set_output_primary(opcode, root, output_id)
        };
        match result {
            Ok(_) => {
                let events = self.state.set_randr_primary(output_id);
                self.push_events(events);
                Ok(())
            }
            Err(error) => {
                self.handle_client_error(&error);
                Err(error)
            }
        }
    }

    /// Read one RandR output property into the state model.
    pub fn get_randr_output_property(
        &mut self,
        output_id: u32,
        property_name: &str,
    ) -> Result<String, X11Error> {
        let opcode = self
            .state
            .extensions
            .randr_opcode
            .ok_or(X11Error::InvalidProtocol("RandR not available".into()))?;
        let property = self.intern_atom(property_name, false)?;
        let result = {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            client.randr_get_output_property(opcode, output_id, property, false, false, 0, 0, 4096)
        };
        match result {
            Ok(reply) => {
                let rendered = match reply.format {
                    8 => String::from_utf8_lossy(&reply.value).trim_end_matches('\0').to_string(),
                    32 => decode_property_u32(&reply.value)
                        .iter()
                        .map(|v| v.to_string())
                        .collect::<Vec<_>>()
                        .join(","),
                    _ => reply.value.len().to_string(),
                };
                self.state.randr_output_properties.insert(
                    format!("{output_id}:{property_name}"),
                    rendered.clone(),
                );
                Ok(rendered)
            }
            Err(error) => {
                self.handle_client_error(&error);
                Err(error)
            }
        }
    }

    pub fn allocate_id(&mut self) -> Result<Window, X11Error> {
        let Some(client) = self.client.as_mut() else {
            return Err(X11Error::ConnectionClosed);
        };
        client.allocate_id()
    }

    /// Intern an atom and cache it in the state.
    pub fn intern_atom(&mut self, name: &str, only_if_exists: bool) -> Result<Atom, X11Error> {
        if let Some(atom) = self.state.atom_id(name) {
            return Ok(atom);
        }
        let result = {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            client.intern_atom(name, only_if_exists)
        };
        match result {
            Ok(atom) => {
                if atom != 0 {
                    self.state.record_atom(name, atom);
                }
                Ok(atom)
            }
            Err(err) => {
                self.handle_client_error(&err);
                Err(err)
            }
        }
    }

    /// Intern standard atoms and initialize EWMH root properties.
    pub fn enable_ewmh(&mut self) -> Result<(), X11Error> {
        let mut names: Vec<&'static str> = EWMH_ATOM_NAMES.to_vec();
        for name in STANDARD_ATOMS {
            if !names.contains(name) {
                names.push(name);
            }
        }
        for name in names {
            let _ = self.intern_atom(name, false)?;
        }
        self.state.initialize_ewmh();
        self.flush_actions()?;
        Ok(())
    }

    /// Create a window and track it in the state model.
    pub fn create_window(&mut self, spec: &X11WindowSpec) -> Result<Window, X11Error> {
        let parent = spec.parent.unwrap_or(self.state.root.unwrap_or(0));
        if parent == 0 {
            return Err(X11Error::InvalidProtocol(
                "no root window for parent".into(),
            ));
        }
        let mut mask = 0u32;
        let mut values = Vec::new();
        if let Some(pixel) = spec.background_pixel {
            mask |= CW_BACK_PIXEL;
            values.push(pixel);
        }
        if spec.override_redirect {
            mask |= CW_OVERRIDE_REDIRECT;
            values.push(1);
        }
        let event_mask = if spec.event_mask == 0 {
            EVENT_MASK_SHELL_WINDOW
        } else {
            spec.event_mask
        };
        mask |= CW_EVENT_MASK;
        values.push(event_mask);
        let id = {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            let result = client.create_window_alloc(
                parent,
                spec.depth,
                spec.class,
                spec.visual,
                spec.x,
                spec.y,
                spec.width,
                spec.height,
                mask,
                &values,
            );
            match result {
                Ok(id) => id,
                Err(err) => {
                    self.handle_client_error(&err);
                    return Err(err);
                }
            }
        };
        let events = self.state.create_local_window(id, spec, parent);
        self.push_events(events);
        if let Some(title) = &spec.title {
            self.set_title(id, title)?;
        }
        if let (Some(instance), Some(class_name)) = (&spec.instance_name, &spec.class_name) {
            self.set_class(id, instance, class_name)?;
        }
        if spec.apply_window_type {
            self.set_window_type(id, spec.window_type)?;
        }
        if let Some(workspace) = spec.workspace {
            self.set_workspace(id, Some(workspace))?;
        }
        self.flush_actions()?;
        Ok(id)
    }

    pub fn map_window(&mut self, window: Window) -> Result<(), X11Error> {
        {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            if let Err(err) = client.map_window(window) {
                self.handle_client_error(&err);
                return Err(err);
            }
        }
        let events = self.state.mark_mapped(window);
        self.push_events(events);
        self.flush_actions()
    }

    pub fn unmap_window(&mut self, window: Window) -> Result<(), X11Error> {
        {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            if let Err(err) = client.unmap_window(window) {
                self.handle_client_error(&err);
                return Err(err);
            }
        }
        let events = self.state.mark_unmapped(window);
        self.push_events(events);
        self.flush_actions()
    }

    pub fn destroy_window(&mut self, window: Window) -> Result<(), X11Error> {
        {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            if let Err(err) = client.destroy_window(window) {
                self.handle_client_error(&err);
                return Err(err);
            }
        }
        let events = self.state.remove_window(window);
        self.push_events(events);
        self.flush_actions()
    }

    pub fn configure_window(
        &mut self,
        window: Window,
        x: i16,
        y: i16,
        width: u16,
        height: u16,
    ) -> Result<(), X11Error> {
        let request = ConfigureWindow::geometry(window, x, y, width, height);
        {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            if let Err(err) = client.configure_window(&request) {
                self.handle_client_error(&err);
                return Err(err);
            }
        }
        let events = self
            .state
            .configure_local(window, X11Geometry::new(x, y, width, height));
        self.push_events(events);
        self.flush_actions()
    }

    pub fn get_geometry(&mut self, window: Window) -> Result<X11Geometry, X11Error> {
        let result = {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            client.get_geometry(window)
        };
        match result {
            Ok(reply) => Ok(X11Geometry {
                x: reply.x,
                y: reply.y,
                width: reply.width,
                height: reply.height,
                border_width: reply.border_width,
            }),
            Err(err) => {
                self.handle_client_error(&err);
                Err(err)
            }
        }
    }

    /// Set both `_NET_WM_NAME` (UTF-8) and `WM_NAME`.
    pub fn set_title(&mut self, window: Window, title: &str) -> Result<(), X11Error> {
        let net_wm_name = self.intern_atom("_NET_WM_NAME", false)?;
        let utf8_string = self.intern_atom("UTF8_STRING", false)?;
        let wm_name = self.intern_atom("WM_NAME", false)?;
        let string = self.intern_atom("STRING", false)?;
        {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            let request = ChangeProperty::string(
                window,
                net_wm_name,
                utf8_string,
                PropertyMode::Replace,
                title,
            );
            if let Err(err) = client.change_property(&request) {
                self.handle_client_error(&err);
                return Err(err);
            }
            let request =
                ChangeProperty::string(window, wm_name, string, PropertyMode::Replace, title);
            if let Err(err) = client.change_property(&request) {
                self.handle_client_error(&err);
                return Err(err);
            }
        }
        if let Some(entry) = self.state.windows.get_mut(&window) {
            entry.title = title.to_string();
        }
        self.events.push_back(X11SessionEvent::WindowTitleChanged {
            window,
            title: title.to_string(),
        });
        Ok(())
    }

    pub fn set_class(
        &mut self,
        window: Window,
        instance: &str,
        class_name: &str,
    ) -> Result<(), X11Error> {
        let wm_class = self.intern_atom("WM_CLASS", false)?;
        let string = self.intern_atom("STRING", false)?;
        let mut data = Vec::with_capacity(instance.len() + class_name.len() + 2);
        data.extend_from_slice(instance.as_bytes());
        data.push(0);
        data.extend_from_slice(class_name.as_bytes());
        data.push(0);
        {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            let request = ChangeProperty {
                window,
                property: wm_class,
                type_: string,
                format: 8,
                mode: PropertyMode::Replace,
                data,
            };
            if let Err(err) = client.change_property(&request) {
                self.handle_client_error(&err);
                return Err(err);
            }
        }
        if let Some(entry) = self.state.windows.get_mut(&window) {
            entry.instance_name = instance.to_string();
            entry.class_name = class_name.to_string();
        }
        self.events.push_back(X11SessionEvent::WindowClassChanged {
            window,
            instance_name: instance.to_string(),
            class_name: class_name.to_string(),
        });
        Ok(())
    }

    pub fn set_window_type(
        &mut self,
        window: Window,
        window_type: WindowType,
    ) -> Result<(), X11Error> {
        let Some(type_name) = window_type.atom_name() else {
            return Ok(());
        };
        let type_atom = self.intern_atom(type_name, false)?;
        let property = self.intern_atom("_NET_WM_WINDOW_TYPE", false)?;
        let atom_type = self.intern_atom("ATOM", false)?;
        {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            let request = ChangeProperty::u32_list(window, property, atom_type, &[type_atom]);
            if let Err(err) = client.change_property(&request) {
                self.handle_client_error(&err);
                return Err(err);
            }
        }
        if let Some(entry) = self.state.windows.get_mut(&window) {
            entry.window_type = window_type;
            entry.type_atoms = vec![type_atom];
        }
        self.events.push_back(X11SessionEvent::WindowTypeChanged {
            window,
            window_type,
        });
        Ok(())
    }

    pub fn set_workspace(
        &mut self,
        window: Window,
        workspace: Option<u32>,
    ) -> Result<(), X11Error> {
        let property = self.intern_atom("_NET_WM_DESKTOP", false)?;
        let cardinal = self.intern_atom("CARDINAL", false)?;
        let value = workspace.unwrap_or(u32::MAX);
        {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            let request = ChangeProperty::u32_list(window, property, cardinal, &[value]);
            if let Err(err) = client.change_property(&request) {
                self.handle_client_error(&err);
                return Err(err);
            }
        }
        let events = self.state.set_window_workspace(window, workspace);
        self.push_events(events);
        Ok(())
    }

    pub fn set_property_string(
        &mut self,
        window: Window,
        property: &str,
        type_name: &str,
        value: &str,
    ) -> Result<(), X11Error> {
        let property_atom = self.intern_atom(property, false)?;
        let type_atom = self.intern_atom(type_name, false)?;
        {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            let request = ChangeProperty::string(
                window,
                property_atom,
                type_atom,
                PropertyMode::Replace,
                value,
            );
            if let Err(err) = client.change_property(&request) {
                self.handle_client_error(&err);
                return Err(err);
            }
        }
        let events =
            self.state
                .apply_property_value(window, property_atom, type_atom, 8, value.as_bytes());
        self.push_events(events);
        Ok(())
    }

    pub fn set_property_u32(
        &mut self,
        window: Window,
        property: &str,
        type_name: &str,
        values: &[u32],
    ) -> Result<(), X11Error> {
        let property_atom = self.intern_atom(property, false)?;
        let type_atom = self.intern_atom(type_name, false)?;
        {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            let request = ChangeProperty::u32_list(window, property_atom, type_atom, values);
            if let Err(err) = client.change_property(&request) {
                self.handle_client_error(&err);
                return Err(err);
            }
        }
        let mut data = Vec::with_capacity(values.len() * 4);
        for value in values {
            data.extend_from_slice(&value.to_le_bytes());
        }
        let events = self
            .state
            .apply_property_value(window, property_atom, type_atom, 32, &data);
        self.push_events(events);
        Ok(())
    }

    pub fn get_property(
        &mut self,
        window: Window,
        property: &str,
    ) -> Result<PropertyReply, X11Error> {
        let property_atom = self.intern_atom(property, false)?;
        let request = GetProperty {
            window,
            property: property_atom,
            type_: 0,
            delete: false,
            long_offset: 0,
            long_length: 4096,
        };
        let reply = {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            match client.get_property(&request) {
                Ok(reply) => reply,
                Err(err) => {
                    self.handle_client_error(&err);
                    return Err(err);
                }
            }
        };
        let events = self
            .state
            .apply_property_reply(window, property_atom, &reply);
        self.push_events(events);
        Ok(reply)
    }

    pub fn send_event(
        &mut self,
        destination: Window,
        event_mask: u32,
        propagate: bool,
        event: [u8; 32],
    ) -> Result<(), X11Error> {
        let request = SendEvent {
            destination,
            event_mask,
            propagate,
            event,
        };
        let Some(client) = self.client.as_mut() else {
            return Err(X11Error::ConnectionClosed);
        };
        if let Err(err) = client.send_event(&request) {
            self.handle_client_error(&err);
            return Err(err);
        }
        Ok(())
    }

    /// Request `_NET_ACTIVE_WINDOW` activation for a window.
    pub fn activate_window(&mut self, window: Window) -> Result<(), X11Error> {
        let event = encode_client_message_longs(
            window,
            self.state.atom_id("_NET_ACTIVE_WINDOW").unwrap_or(0),
            [1, 0, 0, 0, 0],
        );
        self.send_event(
            self.state.root.unwrap_or(0),
            SEND_EVENT_MASK_SUBSTRUCTURE_NOTIFY | SEND_EVENT_MASK_SUBSTRUCTURE_REDIRECT_COMPAT,
            false,
            event,
        )?;
        let events = self.state.activate_window(window);
        self.push_events(events);
        Ok(())
    }

    /// Flush all state-queued actions through the client.
    pub fn flush_actions(&mut self) -> Result<(), X11Error> {
        let mut guard = 0;
        while let Some(action) = self.state.pending_actions.pop_front() {
            guard += 1;
            if guard > 4096 {
                return Err(X11Error::InvalidProtocol(
                    "action loop exceeded limit".into(),
                ));
            }
            self.execute_action(action)?;
        }
        if let Some(client) = self.client.as_mut() {
            client.flush()?;
        }
        Ok(())
    }

    fn execute_action(&mut self, action: X11Action) -> Result<(), X11Error> {
        match action {
            X11Action::CreateWindow(request) => {
                let result = self
                    .client
                    .as_mut()
                    .ok_or(X11Error::ConnectionClosed)?
                    .create_window(&request);
                match result {
                    Ok(_) => Ok(()),
                    Err(err) => {
                        self.handle_client_error(&err);
                        Err(err)
                    }
                }
            }
            X11Action::ChangeWindowAttributes(request) => {
                let result = self
                    .client
                    .as_mut()
                    .ok_or(X11Error::ConnectionClosed)?
                    .change_window_attributes(&request);
                match result {
                    Ok(_) => Ok(()),
                    Err(err) => {
                        self.handle_client_error(&err);
                        Err(err)
                    }
                }
            }
            X11Action::MapWindow(window) => {
                let result = self
                    .client
                    .as_mut()
                    .ok_or(X11Error::ConnectionClosed)?
                    .map_window(window);
                match result {
                    Ok(_) => Ok(()),
                    Err(err) => {
                        self.handle_client_error(&err);
                        Err(err)
                    }
                }
            }
            X11Action::UnmapWindow(window) => {
                let result = self
                    .client
                    .as_mut()
                    .ok_or(X11Error::ConnectionClosed)?
                    .unmap_window(window);
                match result {
                    Ok(_) => Ok(()),
                    Err(err) => {
                        self.handle_client_error(&err);
                        Err(err)
                    }
                }
            }
            X11Action::ConfigureWindow(request) => {
                let result = self
                    .client
                    .as_mut()
                    .ok_or(X11Error::ConnectionClosed)?
                    .configure_window(&request);
                match result {
                    Ok(_) => Ok(()),
                    Err(err) => {
                        self.handle_client_error(&err);
                        Err(err)
                    }
                }
            }
            X11Action::DestroyWindow(window) => {
                let result = self
                    .client
                    .as_mut()
                    .ok_or(X11Error::ConnectionClosed)?
                    .destroy_window(window);
                match result {
                    Ok(_) => Ok(()),
                    Err(err) => {
                        self.handle_client_error(&err);
                        Err(err)
                    }
                }
            }
            X11Action::GetGeometry(window) => {
                let result = self
                    .client
                    .as_mut()
                    .ok_or(X11Error::ConnectionClosed)?
                    .get_geometry(window);
                match result {
                    Ok(reply) => {
                        let events = self.state.configure_local(
                            window,
                            X11Geometry {
                                x: reply.x,
                                y: reply.y,
                                width: reply.width,
                                height: reply.height,
                                border_width: reply.border_width,
                            },
                        );
                        self.push_events(events);
                        Ok(())
                    }
                    Err(err) => {
                        self.handle_client_error(&err);
                        Err(err)
                    }
                }
            }
            X11Action::GetProperty(request) => {
                let result = {
                    let Some(client) = self.client.as_mut() else {
                        return Err(X11Error::ConnectionClosed);
                    };
                    client.get_property(&request)
                };
                match result {
                    Ok(reply) => {
                        let events = self.state.apply_property_reply(
                            request.window,
                            request.property,
                            &reply,
                        );
                        self.push_events(events);
                        Ok(())
                    }
                    Err(err) => {
                        self.handle_client_error(&err);
                        Err(err)
                    }
                }
            }
            X11Action::ChangeProperty(request) => {
                let result = self
                    .client
                    .as_mut()
                    .ok_or(X11Error::ConnectionClosed)?
                    .change_property(&request);
                match result {
                    Ok(_) => Ok(()),
                    Err(err) => {
                        self.handle_client_error(&err);
                        Err(err)
                    }
                }
            }
            X11Action::InternAtom {
                name,
                only_if_exists,
            } => {
                let _ = self.intern_atom(&name, only_if_exists)?;
                Ok(())
            }
            X11Action::GetAtomName(atom) => {
                let result = {
                    let Some(client) = self.client.as_mut() else {
                        return Err(X11Error::ConnectionClosed);
                    };
                    client.get_atom_name(atom)
                };
                match result {
                    Ok(name) => {
                        self.state.record_atom(name, atom);
                        Ok(())
                    }
                    Err(err) => {
                        self.handle_client_error(&err);
                        Err(err)
                    }
                }
            }
            X11Action::SendEvent(request) => {
                let result = self
                    .client
                    .as_mut()
                    .ok_or(X11Error::ConnectionClosed)?
                    .send_event(&request);
                match result {
                    Ok(_) => Ok(()),
                    Err(err) => {
                        self.handle_client_error(&err);
                        Err(err)
                    }
                }
            }
            X11Action::SelectInput { window, event_mask } => {
                let result = self
                    .client
                    .as_mut()
                    .ok_or(X11Error::ConnectionClosed)?
                    .select_input(window, event_mask);
                match result {
                    Ok(_) => Ok(()),
                    Err(err) => {
                        self.handle_client_error(&err);
                        Err(err)
                    }
                }
            }
            X11Action::RefreshKeyboardMapping { .. } => {
                // Re-read the full mapping; failures keep the previous map
                // (and the US fallback when none was ever installed).
                match self.refresh_keyboard_mapping_full() {
                    Ok(_) => Ok(()),
                    Err(err) => {
                        self.handle_client_error(&err);
                        Err(err)
                    }
                }
            }
            X11Action::ConvertSelection {
                requestor,
                selection,
                target,
                property,
                time,
            } => {
                let request = ConvertSelection {
                    requestor,
                    selection,
                    target,
                    property,
                    time,
                };
                let result = self
                    .client
                    .as_mut()
                    .ok_or(X11Error::ConnectionClosed)?
                    .convert_selection(&request);
                match result {
                    Ok(_) => {
                        self.state.selection_pending_property = Some(property);
                        Ok(())
                    }
                    Err(err) => {
                        self.handle_client_error(&err);
                        Err(err)
                    }
                }
            }
        }
    }

    fn refresh_keyboard_mapping_full(&mut self) -> Result<X11KeyboardMap, X11Error> {
        let (min_keycode, max_keycode) = self
            .client()
            .map(|client| (client.setup().min_keycode, client.setup().max_keycode))
            .unwrap_or((8, 255));
        let first = if min_keycode == 0 { 8 } else { min_keycode };
        let span = max_keycode.saturating_sub(first).saturating_add(1);
        let count = span.min(248) as u8;
        let result = {
            let Some(client) = self.client.as_mut() else {
                return Err(X11Error::ConnectionClosed);
            };
            let keyboard = client.get_keyboard_mapping(first, count)?;
            let modifiers = client.get_modifier_mapping()?;
            Ok::<_, X11Error>(X11KeyboardMap::from_replies(first, &keyboard, &modifiers))
        };
        match result {
            Ok(map) => {
                let events = self.state.apply_keyboard_map(map.clone());
                self.push_events(events);
                Ok(map)
            }
            Err(error) => {
                self.state.extensions.diagnostics.push(format!(
                    "X11 keyboard mapping refresh failed (keeping previous map): {error}"
                ));
                Err(error)
            }
        }
    }

    /// Poll and process X11 events, executing any actions they queue.
    pub fn poll_events(&mut self, timeout: Duration) -> Result<Vec<X11SessionEvent>, X11Error> {
        let start = std::time::Instant::now();
        let mut first = true;
        loop {
            let wait = if first {
                timeout.saturating_sub(start.elapsed())
            } else {
                Duration::from_millis(1)
            };
            let result = {
                let Some(client) = self.client.as_mut() else {
                    return Ok(self.take_events());
                };
                client.poll_event(wait)
            };
            match result {
                Ok(Some(event)) => {
                    first = false;
                    let events = self.state.handle_event(&event);
                    let randr_changed = events
                        .iter()
                        .any(|event| matches!(event, X11SessionEvent::RandrEvent { .. }));
                    self.push_events(events);
                    if randr_changed {
                        self.refresh_randr();
                    }
                    self.flush_actions()?;
                }
                Ok(None) => break,
                Err(err) => {
                    self.handle_client_error(&err);
                    return Err(err);
                }
            }
        }
        Ok(self.take_events())
    }

    /// Feed an event directly (headless tests / injected events).
    pub fn dispatch_event(&mut self, event: X11Event) -> Vec<X11SessionEvent> {
        let events = self.state.handle_event(&event);
        self.push_events(events.clone());
        if self.client.is_some() {
            if let Err(err) = self.flush_actions() {
                self.handle_client_error(&err);
            }
        }
        events
    }
}

const SEND_EVENT_MASK_SUBSTRUCTURE_REDIRECT_COMPAT: u32 = 0x0010_0000;
