//! Headless `Quickshell.X11` backend and QML type registration.
//!
//! This module mirrors the `Quickshell.X11` surface (`XPanelWindow` from the
//! upstream qmltypes) plus a deterministic headless `X11Connection` /
//! `X11Window` model. It never opens a display socket, reads Xauthority or
//! spawns a process; every operation updates in-memory state and appends to an
//! inspectable action log.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use qml_runtime::{Engine, InputModifiers, ObjectId, QmlValue};
use qml_syntax::PropertyKind;

use crate::types::{add_prop, mutate_type, new_type};

/// One logical screen/output known to the headless X11 backend.
#[derive(Debug, Clone, PartialEq)]
pub struct X11HeadlessScreen {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub primary: bool,
    /// Output refresh rate in milli-Hertz (0 when unknown).
    pub refresh_mhz: u32,
    /// RandR CRTC rotation (0=normal orientations follow RandR encoding;
    /// 1 = rotate_0). 0 for setup-derived screens.
    pub rotation: u16,
    /// RandR output id (0 for setup-derived screens).
    pub output_id: u32,
    /// RandR CRTC id driving this output (0 for setup-derived screens).
    pub crtc_id: u32,
}

impl Default for X11HeadlessScreen {
    fn default() -> Self {
        Self {
            name: "X11-0".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale: 1.0,
            primary: true,
            refresh_mhz: 60_000,
            rotation: 1,
            output_id: 0,
            crtc_id: 0,
        }
    }
}

/// Tracked X11 window in the headless model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct X11HeadlessWindow {
    pub id: u32,
    pub parent: u32,
    pub title: String,
    pub class_name: String,
    pub instance_name: String,
    pub app_id: String,
    pub window_type: String,
    pub workspace: Option<u32>,
    pub mapped: bool,
    pub override_redirect: bool,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub pid: Option<u32>,
    pub properties: BTreeMap<String, String>,
}

impl X11HeadlessWindow {
    pub fn new(id: u32, width: u32, height: u32) -> Self {
        Self {
            id,
            parent: 0,
            title: String::new(),
            class_name: String::new(),
            instance_name: String::new(),
            app_id: String::new(),
            window_type: "normal".into(),
            workspace: None,
            mapped: false,
            override_redirect: false,
            x: 0,
            y: 0,
            width,
            height,
            pid: None,
            properties: BTreeMap::new(),
        }
    }
}

/// State of one shell `XPanelWindow`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct X11HeadlessPanel {
    pub id: u64,
    pub object: ObjectId,
    pub window_id: u32,
    pub initialized: bool,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub anchors_left: bool,
    pub anchors_right: bool,
    pub anchors_top: bool,
    pub anchors_bottom: bool,
    pub margins_top: i32,
    pub margins_bottom: i32,
    pub margins_left: i32,
    pub margins_right: i32,
    pub exclusive_zone: i32,
    pub exclusion_mode: i32,
    pub above_windows: bool,
    pub focusable: bool,
    pub visible: bool,
    pub screen: String,
}

/// Actions issued by the headless X11 backend. They are recorded instead of
/// being sent over a socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum X11HeadlessAction {
    Connect {
        display: String,
    },
    Disconnect,
    Reconnect,
    CreateWindow {
        window: u32,
        parent: u32,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        title: String,
        class_name: String,
        window_type: String,
        override_redirect: bool,
        workspace: Option<u32>,
    },
    MapWindow {
        window: u32,
    },
    UnmapWindow {
        window: u32,
    },
    ConfigureWindow {
        window: u32,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    DestroyWindow {
        window: u32,
    },
    ChangeProperty {
        window: u32,
        property: String,
        value: String,
    },
    SetWorkspace {
        window: u32,
        workspace: Option<u32>,
    },
    ActivateWindow {
        window: u32,
    },
    SetCurrentWorkspace {
        workspace: u32,
    },
    SetWorkspaceCount {
        count: u32,
    },
    SendEvent {
        destination: u32,
        message_type: String,
    },
    InternAtom {
        name: String,
    },
    /// Request clipboard/primary selection text from the live session.
    ConvertSelection {
        selection: String,
    },
    UpdatePanelStack {
        panel: u64,
        window: u32,
    },
    UpdateDimensionsSlot {
        panel: u64,
        window: u32,
    },
    OnScreenVirtualGeometryChanged {
        panel: u64,
        window: u32,
    },
}

/// Headless X11 backend shared by the QML types and `Runtime` inspection.
#[derive(Debug, Clone, PartialEq)]
pub struct X11HeadlessBackend {
    pub connected: bool,
    pub display: String,
    pub name: String,
    pub reconnect_count: u32,
    pub screens: Vec<X11HeadlessScreen>,
    pub windows: BTreeMap<u32, X11HeadlessWindow>,
    pub panels: BTreeMap<u64, X11HeadlessPanel>,
    pub active_window: Option<u32>,
    pub current_workspace: u32,
    pub workspace_count: u32,
    pub atoms: BTreeMap<String, u32>,
    pub root_properties: BTreeMap<String, String>,
    pub extension_status: String,
    pub actions: Vec<X11HeadlessAction>,
    pub error: String,
    /// Server keyboard map mirrored from the live session (empty = US fallback).
    pub keyboard_map: X11RuntimeKeyboardMap,
    /// Pending dead-key keysym awaiting its base character.
    pub pending_dead_key: Option<u32>,
    next_atom: u32,
    next_window: u32,
    next_panel: u64,
}

impl Default for X11HeadlessBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl X11HeadlessBackend {
    pub fn new() -> Self {
        Self {
            connected: false,
            display: String::new(),
            name: String::new(),
            reconnect_count: 0,
            screens: vec![X11HeadlessScreen::default()],
            windows: BTreeMap::new(),
            panels: BTreeMap::new(),
            active_window: None,
            current_workspace: 0,
            workspace_count: 1,
            atoms: BTreeMap::new(),
            root_properties: BTreeMap::new(),
            extension_status: String::new(),
            actions: Vec::new(),
            error: String::new(),
            keyboard_map: X11RuntimeKeyboardMap::default(),
            pending_dead_key: None,
            next_atom: 100,
            next_window: 1,
            next_panel: 1,
        }
    }

    pub fn set_screens(&mut self, screens: Vec<X11HeadlessScreen>) {
        if !screens.is_empty() {
            self.screens = screens;
        }
    }

    pub fn actions(&self) -> &[X11HeadlessAction] {
        &self.actions
    }

    pub fn take_actions(&mut self) -> Vec<X11HeadlessAction> {
        std::mem::take(&mut self.actions)
    }

    pub fn connect(&mut self, display: impl Into<String>) -> bool {
        let display = display.into();
        self.display = display.clone();
        self.connected = true;
        self.error.clear();
        self.actions.push(X11HeadlessAction::Connect { display });
        true
    }

    pub fn disconnect(&mut self) {
        if self.connected {
            self.connected = false;
            self.actions.push(X11HeadlessAction::Disconnect);
        }
    }

    pub fn reconnect(&mut self) {
        self.connected = true;
        self.reconnect_count = self.reconnect_count.saturating_add(1);
        self.windows.clear();
        self.active_window = None;
        self.error.clear();
        for panel in self.panels.values_mut() {
            panel.initialized = false;
        }
        self.actions.push(X11HeadlessAction::Reconnect);
    }

    pub fn allocate_window_id(&mut self) -> u32 {
        let id = self.next_window;
        self.next_window = self.next_window.saturating_add(1);
        id
    }

    pub fn insert_window(&mut self, mut window: X11HeadlessWindow) -> u32 {
        if window.id == 0 {
            window.id = self.allocate_window_id();
        } else if window.id >= self.next_window {
            self.next_window = window.id.saturating_add(1);
        }
        if window.workspace.is_none()
            && window.window_type != "dock"
            && window.window_type != "desktop"
        {
            window.workspace = Some(self.current_workspace);
        }
        let id = window.id;
        self.actions.push(X11HeadlessAction::CreateWindow {
            window: id,
            parent: window.parent,
            x: window.x,
            y: window.y,
            width: window.width,
            height: window.height,
            title: window.title.clone(),
            class_name: window.class_name.clone(),
            window_type: window.window_type.clone(),
            override_redirect: window.override_redirect,
            workspace: window.workspace,
        });
        self.windows.insert(id, window);
        id
    }

    pub fn inject_window(&mut self, window: X11HeadlessWindow) -> u32 {
        self.insert_window(window)
    }

    pub fn window(&self, id: u32) -> Option<&X11HeadlessWindow> {
        self.windows.get(&id)
    }

    pub fn map_window(&mut self, id: u32) -> bool {
        let Some(window) = self.windows.get_mut(&id) else {
            self.error = format!("unknown X11 window {id}");
            return false;
        };
        if !window.mapped {
            window.mapped = true;
            if window.workspace.is_none()
                && window.window_type != "dock"
                && window.window_type != "desktop"
            {
                window.workspace = Some(self.current_workspace);
            }
            let is_normal = !window.override_redirect
                && window.window_type != "dock"
                && window.window_type != "desktop";
            self.actions
                .push(X11HeadlessAction::MapWindow { window: id });
            if is_normal && self.active_window.is_none() {
                self.active_window = Some(id);
            }
        }
        true
    }

    pub fn unmap_window(&mut self, id: u32) -> bool {
        let Some(window) = self.windows.get_mut(&id) else {
            self.error = format!("unknown X11 window {id}");
            return false;
        };
        if window.mapped {
            window.mapped = false;
            self.actions
                .push(X11HeadlessAction::UnmapWindow { window: id });
        }
        if self.active_window == Some(id) {
            self.active_window = None;
        }
        true
    }

    pub fn destroy_window(&mut self, id: u32) -> bool {
        if self.windows.remove(&id).is_none() {
            self.error = format!("unknown X11 window {id}");
            return false;
        }
        if self.active_window == Some(id) {
            self.active_window = None;
        }
        self.actions
            .push(X11HeadlessAction::DestroyWindow { window: id });
        true
    }

    pub fn configure_window(&mut self, id: u32, x: i32, y: i32, width: u32, height: u32) -> bool {
        let Some(window) = self.windows.get_mut(&id) else {
            self.error = format!("unknown X11 window {id}");
            return false;
        };
        window.x = x;
        window.y = y;
        window.width = width;
        window.height = height;
        self.actions.push(X11HeadlessAction::ConfigureWindow {
            window: id,
            x,
            y,
            width,
            height,
        });
        true
    }

    pub fn set_title(&mut self, id: u32, title: impl Into<String>) -> bool {
        let title = title.into();
        let Some(window) = self.windows.get_mut(&id) else {
            self.error = format!("unknown X11 window {id}");
            return false;
        };
        window.title = title.clone();
        window
            .properties
            .insert("_NET_WM_NAME".into(), title.clone());
        self.actions.push(X11HeadlessAction::ChangeProperty {
            window: id,
            property: "_NET_WM_NAME".into(),
            value: title,
        });
        true
    }

    pub fn set_class(&mut self, id: u32, instance: &str, class_name: &str) -> bool {
        let Some(window) = self.windows.get_mut(&id) else {
            self.error = format!("unknown X11 window {id}");
            return false;
        };
        window.instance_name = instance.to_string();
        window.class_name = class_name.to_string();
        let value = format!("{instance}\0{class_name}");
        window.properties.insert("WM_CLASS".into(), value.clone());
        self.actions.push(X11HeadlessAction::ChangeProperty {
            window: id,
            property: "WM_CLASS".into(),
            value,
        });
        true
    }

    pub fn set_window_type(&mut self, id: u32, window_type: impl Into<String>) -> bool {
        let window_type = window_type.into();
        let Some(window) = self.windows.get_mut(&id) else {
            self.error = format!("unknown X11 window {id}");
            return false;
        };
        window.window_type = window_type.clone();
        self.actions.push(X11HeadlessAction::ChangeProperty {
            window: id,
            property: "_NET_WM_WINDOW_TYPE".into(),
            value: window_type,
        });
        true
    }

    pub fn set_workspace(&mut self, id: u32, workspace: Option<u32>) -> bool {
        let Some(window) = self.windows.get_mut(&id) else {
            self.error = format!("unknown X11 window {id}");
            return false;
        };
        window.workspace = workspace;
        self.actions.push(X11HeadlessAction::SetWorkspace {
            window: id,
            workspace,
        });
        true
    }

    pub fn activate_window(&mut self, id: u32) -> bool {
        if !self.windows.contains_key(&id) {
            self.error = format!("unknown X11 window {id}");
            return false;
        }
        self.active_window = Some(id);
        self.actions
            .push(X11HeadlessAction::ActivateWindow { window: id });
        true
    }

    pub fn set_current_workspace(&mut self, workspace: u32) -> bool {
        self.current_workspace = workspace;
        self.actions
            .push(X11HeadlessAction::SetCurrentWorkspace { workspace });
        true
    }

    pub fn set_workspace_count(&mut self, count: u32) -> bool {
        self.workspace_count = count.max(1);
        self.actions.push(X11HeadlessAction::SetWorkspaceCount {
            count: self.workspace_count,
        });
        true
    }

    pub fn intern_atom(&mut self, name: &str) -> u32 {
        if let Some(atom) = self.atoms.get(name) {
            return *atom;
        }
        let atom = self.next_atom;
        self.next_atom = self.next_atom.saturating_add(1);
        self.atoms.insert(name.to_string(), atom);
        self.actions.push(X11HeadlessAction::InternAtom {
            name: name.to_string(),
        });
        atom
    }

    pub fn get_atom_name(&self, id: u32) -> Option<&str> {
        self.atoms
            .iter()
            .find(|(_, atom)| **atom == id)
            .map(|(name, _)| name.as_str())
    }

    pub fn send_event(&mut self, destination: u32, message_type: &str) -> bool {
        if !self.windows.contains_key(&destination) {
            self.error = format!("unknown X11 window {destination}");
            return false;
        }
        self.actions.push(X11HeadlessAction::SendEvent {
            destination,
            message_type: message_type.to_string(),
        });
        true
    }

    pub fn set_property(&mut self, id: u32, property: &str, value: &str) -> bool {
        let Some(window) = self.windows.get_mut(&id) else {
            self.error = format!("unknown X11 window {id}");
            return false;
        };
        window
            .properties
            .insert(property.to_string(), value.to_string());
        self.actions.push(X11HeadlessAction::ChangeProperty {
            window: id,
            property: property.to_string(),
            value: value.to_string(),
        });
        true
    }

    // ------------------------------------------------------------------
    // Panel tracking
    // ------------------------------------------------------------------

    pub fn register_panel(&mut self, object: ObjectId) -> u64 {
        if let Some((id, _)) = self.panels.iter().find(|(_, panel)| panel.object == object) {
            return *id;
        }
        let id = self.next_panel;
        self.next_panel += 1;
        let window_id = self.allocate_window_id();
        let mut window = X11HeadlessWindow::new(window_id, 0, 0);
        window.window_type = "dock".into();
        window.class_name = "KaniPanel".into();
        window.instance_name = "kani".into();
        window.workspace = Some(u32::MAX);
        window.properties.insert(
            "_NET_WM_WINDOW_TYPE".into(),
            "_NET_WM_WINDOW_TYPE_DOCK".into(),
        );
        window
            .properties
            .insert("WM_CLASS".into(), "kani\0KaniPanel".into());
        self.windows.insert(window_id, window);
        let panel = X11HeadlessPanel {
            id,
            object,
            window_id,
            initialized: false,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            anchors_left: false,
            anchors_right: false,
            anchors_top: false,
            anchors_bottom: false,
            margins_top: 0,
            margins_bottom: 0,
            margins_left: 0,
            margins_right: 0,
            exclusive_zone: -1,
            exclusion_mode: 0,
            above_windows: true,
            focusable: false,
            visible: true,
            screen: String::new(),
        };
        self.panels.insert(id, panel);
        id
    }

    pub fn panel_for_object(&self, object: ObjectId) -> Option<&X11HeadlessPanel> {
        self.panels.values().find(|panel| panel.object == object)
    }

    pub fn panel_for_window(&self, window: u32) -> Option<&X11HeadlessPanel> {
        self.panels.values().find(|panel| panel.window_id == window)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sync_panel(
        &mut self,
        object: ObjectId,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        anchors_left: bool,
        anchors_right: bool,
        anchors_top: bool,
        anchors_bottom: bool,
        margins_top: i32,
        margins_bottom: i32,
        margins_left: i32,
        margins_right: i32,
        exclusive_zone: i32,
        exclusion_mode: i32,
        above_windows: bool,
        focusable: bool,
        visible: bool,
        screen: String,
    ) -> u64 {
        let panel_id = self.register_panel(object);
        let window_id = self.panels.get(&panel_id).unwrap().window_id;
        if let Some(panel) = self.panels.get_mut(&panel_id) {
            panel.x = x;
            panel.y = y;
            panel.width = width;
            panel.height = height;
            panel.anchors_left = anchors_left;
            panel.anchors_right = anchors_right;
            panel.anchors_top = anchors_top;
            panel.anchors_bottom = anchors_bottom;
            panel.margins_top = margins_top;
            panel.margins_bottom = margins_bottom;
            panel.margins_left = margins_left;
            panel.margins_right = margins_right;
            panel.exclusive_zone = exclusive_zone;
            panel.exclusion_mode = exclusion_mode;
            panel.above_windows = above_windows;
            panel.focusable = focusable;
            panel.visible = visible;
            panel.screen = screen;
        }
        if let Some(window) = self.windows.get_mut(&window_id) {
            window.x = x;
            window.y = y;
            window.width = width;
            window.height = height;
            window.mapped = visible && self.panels.get(&panel_id).is_some_and(|p| p.initialized);
        }
        panel_id
    }

    pub fn init_panel(&mut self, object: ObjectId) -> u64 {
        let panel_id = self.register_panel(object);
        let (window_id, initialized, x, y, width, height, visible, title) = {
            let panel = self.panels.get(&panel_id).unwrap();
            let title = self
                .windows
                .get(&panel.window_id)
                .map(|window| window.title.clone())
                .unwrap_or_default();
            (
                panel.window_id,
                panel.initialized,
                panel.x,
                panel.y,
                panel.width,
                panel.height,
                panel.visible,
                title,
            )
        };
        if initialized {
            return panel_id;
        }
        if let Some(panel) = self.panels.get_mut(&panel_id) {
            panel.initialized = true;
        }
        if let Some(window) = self.windows.get_mut(&window_id) {
            window.mapped = visible;
        }
        self.actions.push(X11HeadlessAction::CreateWindow {
            window: window_id,
            parent: 0,
            x,
            y,
            width,
            height,
            title,
            class_name: "KaniPanel".into(),
            window_type: "dock".into(),
            override_redirect: false,
            workspace: Some(u32::MAX),
        });
        if visible {
            self.actions
                .push(X11HeadlessAction::MapWindow { window: window_id });
        }
        panel_id
    }

    pub fn panel_update_stack(&mut self, object: ObjectId) -> bool {
        let Some(panel) = self.panel_for_object(object).cloned() else {
            return false;
        };
        self.actions.push(X11HeadlessAction::UpdatePanelStack {
            panel: panel.id,
            window: panel.window_id,
        });
        true
    }

    pub fn panel_update_dimensions(&mut self, object: ObjectId) -> bool {
        let Some(panel) = self.panel_for_object(object).cloned() else {
            return false;
        };
        self.actions.push(X11HeadlessAction::UpdateDimensionsSlot {
            panel: panel.id,
            window: panel.window_id,
        });
        true
    }

    pub fn panel_screen_geometry_changed(&mut self, object: ObjectId) -> bool {
        let Some(panel) = self.panel_for_object(object).cloned() else {
            return false;
        };
        self.actions
            .push(X11HeadlessAction::OnScreenVirtualGeometryChanged {
                panel: panel.id,
                window: panel.window_id,
            });
        true
    }
}

/// One logical output reported by a live X11/RandR connection.
#[derive(Debug, Clone, PartialEq)]
pub struct X11LiveSnapshot {
    pub display: String,
    pub server_name: String,
    pub connected: bool,
    pub error: String,
    pub reconnect_count: u32,
    pub screens: Vec<X11HeadlessScreen>,
    pub windows: Vec<X11HeadlessWindow>,
    pub active_window: Option<u32>,
    pub current_workspace: u32,
    pub workspace_count: u32,
    pub atoms: BTreeMap<String, u32>,
    pub root_properties: BTreeMap<String, String>,
    pub extension_status: String,
    pub diagnostics: Vec<String>,
    /// Server keyboard map (empty = deterministic US fallback).
    pub keyboard_map: X11RuntimeKeyboardMap,
    /// RandR output properties as `"<output_id>:<property>" -> value`.
    pub randr_output_properties: BTreeMap<String, String>,
    /// Selection text cached by the live session.
    pub selection_clipboard: String,
    pub selection_primary: String,
}

impl Default for X11LiveSnapshot {
    fn default() -> Self {
        Self {
            display: String::new(),
            server_name: String::new(),
            connected: false,
            error: String::new(),
            reconnect_count: 0,
            screens: Vec::new(),
            windows: Vec::new(),
            active_window: None,
            current_workspace: 0,
            workspace_count: 1,
            atoms: BTreeMap::new(),
            root_properties: BTreeMap::new(),
            extension_status: String::new(),
            diagnostics: Vec::new(),
            keyboard_map: X11RuntimeKeyboardMap::default(),
            randr_output_properties: BTreeMap::new(),
            selection_clipboard: String::new(),
            selection_primary: String::new(),
        }
    }
}

/// Input event delivered by the live X11 reader (core, XI2 device or raw).
#[derive(Debug, Clone, PartialEq)]
pub enum X11LiveInput {
    Key {
        keycode: u8,
        time: u32,
        state: u16,
        pressed: bool,
        /// Server keysym resolved under `state` (0 = unknown).
        keysym: u32,
        /// Unmodified keysym (0 = unknown).
        base_keysym: u32,
    },
    Button {
        button: u8,
        time: u32,
        x: i16,
        y: i16,
        state: u16,
        pressed: bool,
    },
    Motion {
        time: u32,
        x: i16,
        y: i16,
        state: u16,
    },
    RawKey {
        keycode: u8,
        time: u32,
        pressed: bool,
        state: u16,
    },
    RawButton {
        button: u8,
        time: u32,
        pressed: bool,
        x: Option<f64>,
        y: Option<f64>,
        state: u16,
    },
    RawMotion {
        time: u32,
        x: Option<f64>,
        y: Option<f64>,
        state: u16,
    },
    TouchBegin {
        slot: u32,
        time: u32,
        x: Option<f64>,
        y: Option<f64>,
        window: u32,
    },
    TouchUpdate {
        slot: u32,
        time: u32,
        x: Option<f64>,
        y: Option<f64>,
    },
    TouchEnd {
        slot: u32,
        time: u32,
    },
    Wheel {
        time: u32,
        x: Option<f64>,
        y: Option<f64>,
        dx: f64,
        dy: f64,
        state: u16,
    },
    Focus {
        window: u32,
        focused: bool,
    },
}

/// Server keyboard mapping mirrored into the runtime from the live session.
/// Levels are per-keycode keysyms from `GetKeyboardMapping`; `None` means
/// the deterministic US fallback is in use.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct X11RuntimeKeyboardMap {
    pub keysyms: BTreeMap<u8, Vec<u32>>,
    /// X11 state bit selecting level 2 (AltGr), typically bit 7 (Mod5).
    pub altgr_bit: u16,
}

/// Convert an X11 keysym to a Qt key code + text using the server keysym.
/// Returns `(qt_key, text)`; text is empty for non-printable keysyms.
pub fn translate_keysym_to_qt(keysym: u32, base_keysym: u32, state: u16) -> (u32, String) {
    // Non-printable / special keys first (mirrors host qt_key_from_keysym).
    let special = match keysym {
        0xff1b => Some(0x0100_0000), // Escape
        0xff09 => Some(0x0100_0001), // Tab
        0xff08 => Some(0x0100_0003), // BackSpace
        0xff0d | 0xff8d => Some(0x0100_0004), // Return / KP_Enter
        0xffff | 0xff9f => Some(0x0100_0007), // Delete / KP_Delete
        0xff63 => Some(0x0100_0006), // Insert
        0xff50 => Some(0x0100_0010), // Home
        0xff57 => Some(0x0100_0011), // End
        0xff51 => Some(0x0100_0012), // Left
        0xff52 => Some(0x0100_0013), // Up
        0xff53 => Some(0x0100_0014), // Right
        0xff54 => Some(0x0100_0015), // Down
        0xff55 => Some(0x0100_0016), // Page_Up
        0xff56 => Some(0x0100_0017), // Page_Down
        0xffbe => Some(0x0100_0030), // F1
        0xffbf => Some(0x0100_0031),
        0xffc0 => Some(0x0100_0032),
        0xffc1 => Some(0x0100_0033),
        0xffc2 => Some(0x0100_0034),
        0xffc3 => Some(0x0100_0035),
        0xffc4 => Some(0x0100_0036),
        0xffc5 => Some(0x0100_0037),
        0xffc6 => Some(0x0100_0038),
        0xffc7 => Some(0x0100_0039),
        0xffc8 => Some(0x0100_003a),
        0xffc9 => Some(0x0100_003b),
        _ => None,
    };
    if let Some(code) = special {
        return (code, String::new());
    }
    if let Some(ch) = keysym_to_char(keysym) {
        let text = if state & 0x0004 != 0 && (0x61..=0x7a).contains(&(ch as u32)) {
            String::new()
        } else {
            ch.to_string()
        };
        let key = if ch.is_ascii_alphabetic() {
            ch.to_ascii_uppercase() as u32
        } else if (ch as u32) < 128 {
            ch as u32
        } else if base_keysym != 0
            && keysym_to_char(base_keysym).is_some_and(|c| c.is_ascii_alphabetic())
        {
            keysym_to_char(base_keysym).unwrap().to_ascii_uppercase() as u32
        } else {
            0x0100_0000 | (ch as u32)
        };
        return (key, text);
    }
    // Dead keys and other non-printable keysyms: use the raw keysym as the
    // Qt key; text is produced by the compose state machine when the
    // sequence completes.
    (keysym, String::new())
}

/// Convert an X11 keysym to a Unicode scalar (Latin-1 + Unicode keysyms +
/// keypad digits), mirroring `kani_wayland::Keysym::to_char`.
pub fn keysym_to_char(keysym: u32) -> Option<char> {
    if keysym == 0 {
        return None;
    }
    if (0x20..=0x7e).contains(&keysym) || (0xa0..=0xff).contains(&keysym) {
        return char::from_u32(keysym);
    }
    if (0x0100_0000..=0x0110_ffff).contains(&keysym) {
        return char::from_u32(keysym & 0x00ff_ffff);
    }
    match keysym {
        0xffb0 => Some('0'),
        0xffb1 => Some('1'),
        0xffb2 => Some('2'),
        0xffb3 => Some('3'),
        0xffb4 => Some('4'),
        0xffb5 => Some('5'),
        0xffb6 => Some('6'),
        0xffb7 => Some('7'),
        0xffb8 => Some('8'),
        0xffb9 => Some('9'),
        0xffae => Some('.'),
        0xffab => Some('+'),
        0xffad => Some('-'),
        0xffaa => Some('*'),
        0xffaf => Some('/'),
        _ => None,
    }
}

/// Resolve a server keysym under an X11 state mask from the runtime mirror.
/// Mirrors `X11KeyboardMap` level selection (shift/altgr/caps).
pub fn keysym_from_map(map: &X11RuntimeKeyboardMap, keycode: u8, state: u16) -> Option<u32> {
    let levels = map.keysyms.get(&keycode)?;
    if levels.is_empty() {
        return None;
    }
    let altgr = map.altgr_bit != 0 && state & map.altgr_bit != 0;
    let shifted = state & 0x0001 != 0;
    let locked = state & 0x0002 != 0;
    let base = levels.first().copied().unwrap_or(0);
    let is_alpha = matches!(base, 0x41..=0x5a | 0x61..=0x7a)
        || (0xa0..=0xff).contains(&base);
    let use_shift = if is_alpha { shifted ^ locked } else { shifted };
    let index = match (altgr, use_shift) {
        (true, true) => 3.min(levels.len().saturating_sub(1)),
        (true, false) => 2.min(levels.len().saturating_sub(1)),
        (false, true) => 1.min(levels.len().saturating_sub(1)),
        (false, false) => 0,
    };
    let sym = levels.get(index).copied().unwrap_or(base);
    if sym != 0 {
        Some(sym)
    } else {
        None
    }
}

/// Dead-key composition: given a dead keysym and a base character, produce
/// the composed character when one exists (covers the common Latin accents
/// produced by server keymaps with `dead_*` keysyms).
pub fn compose_dead_key(dead: u32, ch: char) -> Option<char> {
    let lower = ch.to_ascii_lowercase();
    let composed = match (dead, lower) {
        (0xfe50, 'a') => 'à', (0xfe50, 'e') => 'è', (0xfe50, 'i') => 'ì',
        (0xfe50, 'o') => 'ò', (0xfe50, 'u') => 'ù', (0xfe50, '`') => '`',
        (0xfe50, 'A') => 'À', (0xfe50, 'E') => 'È', (0xfe50, 'I') => 'Ì',
        (0xfe50, 'O') => 'Ò', (0xfe50, 'U') => 'Ù',
        (0xfe51, 'a') => 'á', (0xfe51, 'e') => 'é', (0xfe51, 'i') => 'í',
        (0xfe51, 'o') => 'ó', (0xfe51, 'u') => 'ú', (0xfe51, 'y') => 'ý',
        (0xfe51, 'A') => 'Á', (0xfe51, 'E') => 'É', (0xfe51, 'I') => 'Í',
        (0xfe51, 'O') => 'Ó', (0xfe51, 'U') => 'Ú', (0xfe51, 'Y') => 'Ý',
        (0xfe52, 'a') => 'â', (0xfe52, 'e') => 'ê', (0xfe52, 'i') => 'î',
        (0xfe52, 'o') => 'ô', (0xfe52, 'u') => 'û',
        (0xfe52, 'A') => 'Â', (0xfe52, 'E') => 'Ê', (0xfe52, 'I') => 'Î',
        (0xfe52, 'O') => 'Ô', (0xfe52, 'U') => 'Û',
        (0xfe53, 'a') => 'ã', (0xfe53, 'n') => 'ñ', (0xfe53, 'o') => 'õ',
        (0xfe53, 'A') => 'Ã', (0xfe53, 'N') => 'Ñ', (0xfe53, 'O') => 'Õ',
        (0xfe57, 'a') => 'ä', (0xfe57, 'e') => 'ë', (0xfe57, 'i') => 'ï',
        (0xfe57, 'o') => 'ö', (0xfe57, 'u') => 'ü', (0xfe57, 'y') => 'ÿ',
        (0xfe57, 'A') => 'Ä', (0xfe57, 'E') => 'Ë', (0xfe57, 'I') => 'Ï',
        (0xfe57, 'O') => 'Ö', (0xfe57, 'U') => 'Ü',
        (0xfe58, 'a') => 'å', (0xfe58, 'A') => 'Å',
        (0xfe5b, 'c') => 'ç', (0xfe5b, 'C') => 'Ç',
        (0xfe56, 'b') => 'ḃ', (0xfe56, 'd') => 'ḋ', (0xfe56, 'n') => 'ṅ',
        (0xfe56, 's') => 'ṡ', (0xfe56, 't') => 'ṫ', (0xfe56, 'x') => 'ẋ',
        (0xfe56, 'B') => 'Ḃ', (0xfe56, 'D') => 'Ḋ', (0xfe56, 'N') => 'Ṅ',
        (0xfe56, 'S') => 'Ṡ', (0xfe56, 'T') => 'Ṫ', (0xfe56, 'X') => 'Ẋ',
        (0xfe55, 'a') => 'ă', (0xfe55, 'g') => 'ğ', (0xfe55, 'G') => 'Ğ',
        (0xfe55, 'A') => 'Ă',
        (0xfe59, 'o') => 'ő', (0xfe59, 'u') => 'ű', (0xfe59, 'O') => 'Ő',
        (0xfe59, 'U') => 'Ű',
        (0xfe5a, 'c') => 'č', (0xfe5a, 'n') => 'ň', (0xfe5a, 'r') => 'ř',
        (0xfe5a, 's') => 'š', (0xfe5a, 'z') => 'ž', (0xfe5a, 't') => 'ť',
        (0xfe5a, 'C') => 'Č', (0xfe5a, 'N') => 'Ň', (0xfe5a, 'R') => 'Ř',
        (0xfe5a, 'S') => 'Š', (0xfe5a, 'Z') => 'Ž', (0xfe5a, 'T') => 'Ť',
        _ => return None,
    };
    Some(composed)
}

/// Whether a keysym starts a dead-key/compose sequence.
pub fn is_dead_keysym(keysym: u32) -> bool {
    (0xfe50..=0xfe93).contains(&keysym) || keysym == 0xff20 // dead_* / Multi_key
}

/// Events sent from a live X11 worker thread to the runtime.
#[derive(Debug, Clone, PartialEq)]
pub enum X11LiveEvent {
    Snapshot(Box<X11LiveSnapshot>),
    Input(X11LiveInput),
    Diagnostic(String),
}

/// Translate an X11 keyboard state mask (Shift/Control/Mod1/Mod4) into the
/// QML/Qt modifier flag bits.
pub fn x11_modifier_mask(state: u16) -> InputModifiers {
    let mut mask = InputModifiers::NONE;
    if state & 0x0001 != 0 {
        mask = mask | InputModifiers::SHIFT;
    }
    if state & 0x0004 != 0 {
        mask = mask | InputModifiers::CTRL;
    }
    if state & 0x0008 != 0 {
        mask = mask | InputModifiers::ALT;
    }
    if state & 0x0040 != 0 {
        mask = mask | InputModifiers::META;
    }
    mask
}

/// Translate a keycode to `(Qt key, text)` preferring the server keymap.
/// `map` may be empty (fallback); `keysym`/`base_keysym` are the per-event
/// server values when known (0 = unknown, fall back to the map/US table).
/// Dead-key composition is applied via `pending_dead` when provided.
pub fn translate_x11_key_with_map(
    keycode: u8,
    state: u16,
    keysym: u32,
    base_keysym: u32,
    map: Option<&X11RuntimeKeyboardMap>,
    pending_dead: &mut Option<u32>,
) -> (u32, String) {
    let ctrl = state & 0x0004 != 0;
    let (sym, base) = if keysym != 0 {
        (keysym, if base_keysym != 0 { base_keysym } else { keysym })
    } else if let Some(map) = map.filter(|m| !m.keysyms.is_empty()) {
        match keysym_from_map(map, keycode, state) {
            Some(sym) => (sym, map.keysyms.get(&keycode).and_then(|l| l.first().copied()).unwrap_or(sym)),
            None => return translate_x11_key(keycode, state),
        }
    } else {
        return translate_x11_key(keycode, state);
    };
    if is_dead_keysym(sym) {
        *pending_dead = Some(sym);
        return (sym, String::new());
    }
    if let Some(dead) = pending_dead.take() {
        if let Some(ch) = keysym_to_char(sym) {
            if let Some(composed) = compose_dead_key(dead, ch) {
                let text = if ctrl { String::new() } else { composed.to_string() };
                let key = if composed.is_ascii_alphabetic() {
                    composed.to_ascii_uppercase() as u32
                } else {
                    0x0100_0000 | (composed as u32)
                };
                return (key, text);
            }
            // No composition: the dead key is dropped and the character
            // passes through (matches Xlib dead-key fallback loosely).
        }
    }
    let (key, mut text) = translate_keysym_to_qt(sym, base, state);
    if ctrl && !text.is_empty() && text.chars().all(|c| c.is_ascii_alphabetic()) {
        text.clear();
    }
    (key, text)
}

/// Built-in US-layout X11 keycode translation to `(Qt key code, text)`.
/// This is deliberately tiny and deterministic: it covers printable ASCII,
/// navigation keys, function keys and modifier keys without requiring an XKB
/// keymap file.
pub fn translate_x11_key(keycode: u8, state: u16) -> (u32, String) {
    let shifted = state & 0x0001 != 0;
    let caps = state & 0x0002 != 0;
    let ctrl = state & 0x0004 != 0;
    let (key, normal, shift): (u32, Option<&str>, Option<&str>) = match keycode {
        9 => (0x0100_0000, Some(""), Some("")),          // Escape
        22 => (0x0100_0003, Some(""), Some("")),         // Backspace
        23 => (0x0100_0001, Some("	"), Some("	")),     // Tab
        36 => (0x0100_0004, Some("
"), Some("
")),     // Return
        65 => (32, Some(" "), Some(" ")),                // Space
        111 => (0x0100_0013, Some(""), Some("")),        // Up
        113 => (0x0100_0012, Some(""), Some("")),        // Left
        114 => (0x0100_0015, Some(""), Some("")),        // Down
        116 => (0x0100_0014, Some(""), Some("")),        // Right
        110 => (0x0100_0010, Some(""), Some("")),        // Home
        115 => (0x0100_0011, Some(""), Some("")),        // End
        119 => (0x0100_0007, Some(""), Some("")),        // Delete
        112 => (0x0100_0016, Some(""), Some("")),        // Prior/PageUp
        117 => (0x0100_0017, Some(""), Some("")),        // Next/PageDown
        67 => (0x0100_0030, Some(""), Some("")),         // F1
        68 => (0x0100_0031, Some(""), Some("")),
        69 => (0x0100_0032, Some(""), Some("")),
        70 => (0x0100_0033, Some(""), Some("")),
        71 => (0x0100_0034, Some(""), Some("")),
        72 => (0x0100_0035, Some(""), Some("")),
        73 => (0x0100_0036, Some(""), Some("")),
        74 => (0x0100_0037, Some(""), Some("")),
        75 => (0x0100_0038, Some(""), Some("")),
        76 => (0x0100_0039, Some(""), Some("")),
        95 => (0x0100_003a, Some(""), Some("")),
        96 => (0x0100_003b, Some(""), Some("")),
        10 => (49, Some("1"), Some("!")),
        11 => (50, Some("2"), Some("@")),
        12 => (51, Some("3"), Some("#")),
        13 => (52, Some("4"), Some("$")),
        14 => (53, Some("5"), Some("%")),
        15 => (54, Some("6"), Some("^")),
        16 => (55, Some("7"), Some("&")),
        17 => (56, Some("8"), Some("*")),
        18 => (57, Some("9"), Some("(")),
        19 => (48, Some("0"), Some(")")),
        20 => (45, Some("-"), Some("_")),
        21 => (61, Some("="), Some("+")),
        24 => (81, Some("q"), Some("Q")),
        25 => (87, Some("w"), Some("W")),
        26 => (69, Some("e"), Some("E")),
        27 => (82, Some("r"), Some("R")),
        28 => (84, Some("t"), Some("T")),
        29 => (89, Some("y"), Some("Y")),
        30 => (85, Some("u"), Some("U")),
        31 => (73, Some("i"), Some("I")),
        32 => (79, Some("o"), Some("O")),
        33 => (80, Some("p"), Some("P")),
        34 => (91, Some("["), Some("{")),
        35 => (93, Some("]"), Some("}")),
        38 => (65, Some("a"), Some("A")),
        39 => (83, Some("s"), Some("S")),
        40 => (68, Some("d"), Some("D")),
        41 => (70, Some("f"), Some("F")),
        42 => (71, Some("g"), Some("G")),
        43 => (72, Some("h"), Some("H")),
        44 => (74, Some("j"), Some("J")),
        45 => (75, Some("k"), Some("K")),
        46 => (76, Some("l"), Some("L")),
        47 => (59, Some(";"), Some(":")),
        48 => (39, Some("'"), Some("\"")),
        49 => (96, Some("`"), Some("~")),
        51 => (92, Some("\\"), Some("|")),
        52 => (90, Some("z"), Some("Z")),
        53 => (88, Some("x"), Some("X")),
        54 => (67, Some("c"), Some("C")),
        55 => (86, Some("v"), Some("V")),
        56 => (66, Some("b"), Some("B")),
        57 => (78, Some("n"), Some("N")),
        58 => (77, Some("m"), Some("M")),
        59 => (44, Some(","), Some("<")),
        60 => (46, Some("."), Some(">")),
        61 => (47, Some("/"), Some("?")),
        _ => (keycode as u32, None, None),
    };
    if matches!(keycode, 37 | 50 | 62 | 64 | 105 | 108 | 66 | 77 | 133 | 134) {
        return (key, String::new());
    }
    let mut text = if shifted { shift.unwrap_or("") } else { normal.unwrap_or("") }.to_string();
    if (65..=90).contains(&key) {
        let upper = shifted ^ caps;
        let mut ch = (key as u8) as char;
        if upper {
            ch = ch.to_ascii_uppercase();
        } else {
            ch = ch.to_ascii_lowercase();
        }
        text = ch.to_string();
    }
    if ctrl && !text.is_empty() {
        text.clear();
    }
    (key, text)
}

// ---------------------------------------------------------------------------
// QML type metadata
// ---------------------------------------------------------------------------

pub(crate) fn install_x11_types(engine: &mut Engine) {
    mutate_type(engine, "XPanelWindow", |meta| {
        if meta.default_property.is_none() {
            meta.default_property = Some("data".into());
        }
        for (name, kind, default) in [
            ("anchors", PropertyKind::Var, QmlValue::Undefined),
            ("exclusiveZone", PropertyKind::Int, QmlValue::Number(-1.0)),
            ("exclusionMode", PropertyKind::Int, QmlValue::Number(0.0)),
            ("margins", PropertyKind::Var, QmlValue::Undefined),
            ("aboveWindows", PropertyKind::Bool, QmlValue::Bool(true)),
            ("focusable", PropertyKind::Bool, QmlValue::Bool(false)),
            // ProxyWindowBase/Item properties mirrored so XPanelWindow is
            // usable as a drop-in headless panel window.
            ("x", PropertyKind::Real, QmlValue::Number(0.0)),
            ("y", PropertyKind::Real, QmlValue::Number(0.0)),
            ("width", PropertyKind::Real, QmlValue::Number(0.0)),
            ("height", PropertyKind::Real, QmlValue::Number(0.0)),
            ("implicitWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("implicitHeight", PropertyKind::Real, QmlValue::Number(0.0)),
            ("z", PropertyKind::Real, QmlValue::Number(0.0)),
            ("opacity", PropertyKind::Real, QmlValue::Number(1.0)),
            ("visible", PropertyKind::Bool, QmlValue::Bool(true)),
            ("enabled", PropertyKind::Bool, QmlValue::Bool(true)),
            (
                "color",
                PropertyKind::Color,
                QmlValue::String("transparent".into()),
            ),
            ("screen", PropertyKind::Var, QmlValue::Undefined),
            ("mask", PropertyKind::Var, QmlValue::Undefined),
            ("updatesEnabled", PropertyKind::Bool, QmlValue::Bool(true)),
            ("contentItem", PropertyKind::Var, QmlValue::Undefined),
            (
                "devicePixelRatio",
                PropertyKind::Real,
                QmlValue::Number(1.0),
            ),
            (
                "backingWindowVisible",
                PropertyKind::Bool,
                QmlValue::Bool(false),
            ),
            (
                "surfaceFormat",
                PropertyKind::Var,
                QmlValue::Map(BTreeMap::new()),
            ),
            ("layer", PropertyKind::Int, QmlValue::Number(2.0)),
            (
                "namespace",
                PropertyKind::String,
                QmlValue::String(String::new()),
            ),
            (
                "objectName",
                PropertyKind::String,
                QmlValue::String(String::new()),
            ),
            ("data", PropertyKind::List, QmlValue::Array(Vec::new())),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for signal in [
            "anchorsChanged",
            "exclusiveZoneChanged",
            "exclusionModeChanged",
            "marginsChanged",
            "aboveWindowsChanged",
            "focusableChanged",
            "exclusiveZoneChanged",
            "visibleChanged",
            "widthChanged",
            "heightChanged",
            "implicitWidthChanged",
            "implicitHeightChanged",
        ] {
            if !meta.signals.iter().any(|s| s.name == signal) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.into(),
                    params: vec![],
                });
            }
        }
        for method in [
            "xInit",
            "updatePanelStack",
            "updateDimensionsSlot",
            "onScreenVirtualGeometryChanged",
        ] {
            if !meta.methods.iter().any(|m| m.name == method) {
                meta.methods.push(qml_runtime::MethodMeta {
                    name: method.into(),
                    params: vec![],
                    description: String::new(),
                });
            }
        }
    });

    new_type(engine, "X11Connection", |meta| {
        for (name, kind, default) in [
            ("connected", PropertyKind::Bool, QmlValue::Bool(false)),
            (
                "display",
                PropertyKind::String,
                QmlValue::String(String::new()),
            ),
            (
                "name",
                PropertyKind::String,
                QmlValue::String(String::new()),
            ),
            ("screens", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("windows", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("activeWindow", PropertyKind::Int, QmlValue::Number(0.0)),
            ("currentWorkspace", PropertyKind::Int, QmlValue::Number(0.0)),
            ("workspaceCount", PropertyKind::Int, QmlValue::Number(1.0)),
            ("atoms", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("rootProperties", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("extensionStatus", PropertyKind::String, QmlValue::String(String::new())),
            ("reconnectCount", PropertyKind::Int, QmlValue::Number(0.0)),
            (
                "error",
                PropertyKind::String,
                QmlValue::String(String::new()),
            ),
            (
                "objectName",
                PropertyKind::String,
                QmlValue::String(String::new()),
            ),
        ] {
            add_prop(meta, name, kind, default, name != "display");
        }
        for (signal, params) in [
            ("connectedChanged", vec![]),
            ("disconnected", vec![]),
            ("reconnected", vec![]),
            ("windowAdded", vec!["window".to_string()]),
            ("windowRemoved", vec!["window".to_string()]),
            ("windowChanged", vec!["window".to_string()]),
            ("activeWindowChanged", vec![]),
            ("workspaceChanged", vec![]),
            ("errorOccurred", vec!["message".to_string()]),
            ("screensChanged", vec![]),
            ("windowsChanged", vec![]),
            ("atomsChanged", vec![]),
        ] {
            meta.signals.push(qml_runtime::SignalMeta {
                name: signal.into(),
                params,
            });
        }
        for (method, params) in [
            ("connect", vec!["display"]),
            ("disconnect", vec![]),
            ("reconnect", vec![]),
            ("refresh", vec![]),
            ("internAtom", vec!["name"]),
            ("getAtomName", vec!["id"]),
            ("createWindow", vec!["width", "height"]),
            ("mapWindow", vec!["id"]),
            ("unmapWindow", vec!["id"]),
            ("destroyWindow", vec!["id"]),
            ("configureWindow", vec!["id", "x", "y", "width", "height"]),
            ("setTitle", vec!["id", "title"]),
            ("activateWindow", vec!["id"]),
            ("setCurrentWorkspace", vec!["workspace"]),
            ("setWorkspaceCount", vec!["count"]),
        ] {
            meta.methods.push(qml_runtime::MethodMeta {
                name: method.into(),
                params: params.into_iter().map(str::to_string).collect(),
                description: String::new(),
            });
        }
    });

    new_type(engine, "X11Window", |meta| {
        for (name, kind, default) in [
            ("id", PropertyKind::Int, QmlValue::Number(0.0)),
            ("windowId", PropertyKind::Int, QmlValue::Number(0.0)),
            ("parent", PropertyKind::Int, QmlValue::Number(0.0)),
            (
                "title",
                PropertyKind::String,
                QmlValue::String(String::new()),
            ),
            (
                "className",
                PropertyKind::String,
                QmlValue::String(String::new()),
            ),
            (
                "instanceName",
                PropertyKind::String,
                QmlValue::String(String::new()),
            ),
            (
                "appId",
                PropertyKind::String,
                QmlValue::String(String::new()),
            ),
            (
                "windowType",
                PropertyKind::String,
                QmlValue::String("normal".into()),
            ),
            ("workspace", PropertyKind::Int, QmlValue::Number(0.0)),
            ("mapped", PropertyKind::Bool, QmlValue::Bool(false)),
            (
                "overrideRedirect",
                PropertyKind::Bool,
                QmlValue::Bool(false),
            ),
            ("x", PropertyKind::Int, QmlValue::Number(0.0)),
            ("y", PropertyKind::Int, QmlValue::Number(0.0)),
            ("width", PropertyKind::Int, QmlValue::Number(0.0)),
            ("height", PropertyKind::Int, QmlValue::Number(0.0)),
            ("active", PropertyKind::Bool, QmlValue::Bool(false)),
            ("pid", PropertyKind::Int, QmlValue::Number(0.0)),
            (
                "objectName",
                PropertyKind::String,
                QmlValue::String(String::new()),
            ),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for signal in [
            "titleChanged",
            "workspaceChanged",
            "mappedChanged",
            "geometryChanged",
            "windowTypeChanged",
            "destroyed",
        ] {
            meta.signals.push(qml_runtime::SignalMeta {
                name: signal.into(),
                params: vec![],
            });
        }
        for (method, params) in [
            ("map", vec![]),
            ("unmap", vec![]),
            ("activate", vec![]),
            ("close", vec![]),
            ("destroyWindow", vec![]),
            ("setWorkspace", vec!["workspace"]),
            ("configure", vec!["x", "y", "width", "height"]),
            ("refresh", vec![]),
        ] {
            meta.methods.push(qml_runtime::MethodMeta {
                name: method.into(),
                params: params.into_iter().map(str::to_string).collect(),
                description: String::new(),
            });
        }
    });
}

// ---------------------------------------------------------------------------
// QML native hooks
// ---------------------------------------------------------------------------

pub(crate) fn register_x11_hooks(engine: &mut Engine, backend: Rc<RefCell<X11HeadlessBackend>>) {
    let panel_objects = Rc::new(RefCell::new(BTreeSet::new()));
    let connection_objects = Rc::new(RefCell::new(BTreeSet::new()));
    let window_objects = Rc::new(RefCell::new(BTreeSet::new()));

    // XPanelWindow factory: track object and wire qmltypes methods/listeners.
    {
        let panels = panel_objects.clone();
        let shared = backend.clone();
        let factory_backend = backend.clone();
        engine.register_native_factory("XPanelWindow", move |engine, object| {
            panels.borrow_mut().insert(object);
            shared.borrow_mut().register_panel(object);
            for prop in [
                "anchors",
                "margins",
                "exclusiveZone",
                "exclusionMode",
                "aboveWindows",
                "focusable",
                "visible",
                "width",
                "height",
                "implicitWidth",
                "implicitHeight",
                "x",
                "y",
                "screen",
            ] {
                let shared = factory_backend.clone();
                engine.register_native_property_listener(
                    object,
                    prop,
                    move |engine, object, _name, _value| {
                        sync_panel_from_engine(engine, object, &shared);
                    },
                );
            }
            {
                let shared = factory_backend.clone();
                engine.register_native_method(object, "xInit", move |engine, object, _args| {
                    sync_panel_from_engine(engine, object, &shared);
                    shared.borrow_mut().init_panel(object);
                    Ok(QmlValue::Undefined)
                });
            }
            {
                let shared = factory_backend.clone();
                engine.register_native_method(
                    object,
                    "updatePanelStack",
                    move |_engine, object, _args| {
                        shared.borrow_mut().panel_update_stack(object);
                        Ok(QmlValue::Undefined)
                    },
                );
            }
            {
                let shared = factory_backend.clone();
                engine.register_native_method(
                    object,
                    "updateDimensionsSlot",
                    move |_engine, object, _args| {
                        shared.borrow_mut().panel_update_dimensions(object);
                        Ok(QmlValue::Undefined)
                    },
                );
            }
            {
                let shared = factory_backend.clone();
                engine.register_native_method(
                    object,
                    "onScreenVirtualGeometryChanged",
                    move |_engine, object, _args| {
                        shared.borrow_mut().panel_screen_geometry_changed(object);
                        Ok(QmlValue::Undefined)
                    },
                );
            }
        });
    }

    // X11Connection factory.
    {
        let connections = connection_objects.clone();
        let shared = backend.clone();
        let factory_backend = backend.clone();
        engine.register_native_factory("X11Connection", move |engine, object| {
            connections.borrow_mut().insert(object);
            sync_connection_properties(engine, object, &shared.borrow(), true);
            let shared = factory_backend.clone();
            engine.register_native_method(object, "connect", move |engine, object, args| {
                let display = args
                    .first()
                    .map(QmlValue::to_js_string)
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| ":99".to_string());
                shared.borrow_mut().connect(display);
                sync_connection_properties(engine, object, &shared.borrow(), true);
                emit_connection_event(engine, object, "connectedChanged", vec![]);
                Ok(QmlValue::Bool(true))
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "disconnect", move |engine, object, _args| {
                shared.borrow_mut().disconnect();
                sync_connection_properties(engine, object, &shared.borrow(), true);
                emit_connection_event(engine, object, "disconnected", vec![]);
                Ok(QmlValue::Undefined)
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "reconnect", move |engine, object, _args| {
                shared.borrow_mut().reconnect();
                sync_connection_properties(engine, object, &shared.borrow(), true);
                emit_connection_event(engine, object, "reconnected", vec![]);
                Ok(QmlValue::Undefined)
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "refresh", move |engine, object, _args| {
                sync_connection_properties(engine, object, &shared.borrow(), true);
                Ok(QmlValue::Undefined)
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "internAtom", move |_engine, _object, args| {
                let name = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                let atom = shared.borrow_mut().intern_atom(&name);
                Ok(QmlValue::Number(atom as f64))
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "getAtomName", move |_engine, _object, args| {
                let id = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
                let name = shared
                    .borrow()
                    .get_atom_name(id)
                    .map(str::to_string)
                    .unwrap_or_default();
                Ok(QmlValue::String(name))
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "createWindow", move |engine, object, args| {
                let width = args.first().and_then(QmlValue::as_f64).unwrap_or(320.0) as u32;
                let height = args.get(1).and_then(QmlValue::as_f64).unwrap_or(200.0) as u32;
                let id = {
                    let mut state = shared.borrow_mut();
                    let mut window = X11HeadlessWindow::new(0, width, height);
                    window.title = format!("X11 window {}", state.windows.len() + 1);
                    state.insert_window(window)
                };
                sync_connection_properties(engine, object, &shared.borrow(), true);
                emit_connection_event(
                    engine,
                    object,
                    "windowAdded",
                    vec![QmlValue::Number(id as f64)],
                );
                Ok(QmlValue::Number(id as f64))
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "mapWindow", move |engine, object, args| {
                let id = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
                let ok = shared.borrow_mut().map_window(id);
                sync_connection_properties(engine, object, &shared.borrow(), true);
                emit_connection_event(
                    engine,
                    object,
                    "windowChanged",
                    vec![QmlValue::Number(id as f64)],
                );
                Ok(QmlValue::Bool(ok))
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "unmapWindow", move |engine, object, args| {
                let id = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
                let ok = shared.borrow_mut().unmap_window(id);
                sync_connection_properties(engine, object, &shared.borrow(), true);
                emit_connection_event(
                    engine,
                    object,
                    "windowChanged",
                    vec![QmlValue::Number(id as f64)],
                );
                Ok(QmlValue::Bool(ok))
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "destroyWindow", move |engine, object, args| {
                let id = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
                let ok = shared.borrow_mut().destroy_window(id);
                sync_connection_properties(engine, object, &shared.borrow(), true);
                emit_connection_event(
                    engine,
                    object,
                    "windowRemoved",
                    vec![QmlValue::Number(id as f64)],
                );
                Ok(QmlValue::Bool(ok))
            });
            let shared = factory_backend.clone();
            engine.register_native_method(
                object,
                "configureWindow",
                move |engine, object, args| {
                    let id = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
                    let x = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0) as i32;
                    let y = args.get(2).and_then(QmlValue::as_f64).unwrap_or(0.0) as i32;
                    let width = args.get(3).and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
                    let height = args.get(4).and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
                    let ok = shared
                        .borrow_mut()
                        .configure_window(id, x, y, width, height);
                    sync_connection_properties(engine, object, &shared.borrow(), true);
                    emit_connection_event(
                        engine,
                        object,
                        "windowChanged",
                        vec![QmlValue::Number(id as f64)],
                    );
                    Ok(QmlValue::Bool(ok))
                },
            );
            let shared = factory_backend.clone();
            engine.register_native_method(object, "setTitle", move |engine, object, args| {
                let id = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
                let title = args.get(1).map(QmlValue::to_js_string).unwrap_or_default();
                let ok = shared.borrow_mut().set_title(id, title);
                sync_connection_properties(engine, object, &shared.borrow(), true);
                emit_connection_event(
                    engine,
                    object,
                    "windowChanged",
                    vec![QmlValue::Number(id as f64)],
                );
                Ok(QmlValue::Bool(ok))
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "activateWindow", move |engine, object, args| {
                let id = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
                let ok = shared.borrow_mut().activate_window(id);
                sync_connection_properties(engine, object, &shared.borrow(), true);
                emit_connection_event(engine, object, "activeWindowChanged", vec![]);
                Ok(QmlValue::Bool(ok))
            });
            let shared = factory_backend.clone();
            engine.register_native_method(
                object,
                "setCurrentWorkspace",
                move |engine, object, args| {
                    let workspace = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
                    shared.borrow_mut().set_current_workspace(workspace);
                    sync_connection_properties(engine, object, &shared.borrow(), true);
                    emit_connection_event(engine, object, "workspaceChanged", vec![]);
                    Ok(QmlValue::Undefined)
                },
            );
            let shared = factory_backend.clone();
            engine.register_native_method(
                object,
                "setWorkspaceCount",
                move |engine, object, args| {
                    let count = args.first().and_then(QmlValue::as_f64).unwrap_or(1.0) as u32;
                    shared.borrow_mut().set_workspace_count(count);
                    sync_connection_properties(engine, object, &shared.borrow(), true);
                    Ok(QmlValue::Undefined)
                },
            );
        });
    }

    // X11Window factory.
    {
        let windows = window_objects.clone();
        let shared = backend.clone();
        let factory_backend = backend.clone();
        engine.register_native_factory("X11Window", move |engine, object| {
            windows.borrow_mut().insert(object);
            sync_window_properties(engine, object, &shared.borrow(), true);
            let shared = factory_backend.clone();
            engine.register_native_method(object, "refresh", move |engine, object, _args| {
                sync_window_properties(engine, object, &shared.borrow(), true);
                Ok(QmlValue::Undefined)
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "map", move |engine, object, _args| {
                let id = window_id(engine, object);
                let ok = shared.borrow_mut().map_window(id);
                sync_window_properties(engine, object, &shared.borrow(), true);
                Ok(QmlValue::Bool(ok))
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "unmap", move |engine, object, _args| {
                let id = window_id(engine, object);
                let ok = shared.borrow_mut().unmap_window(id);
                sync_window_properties(engine, object, &shared.borrow(), true);
                Ok(QmlValue::Bool(ok))
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "activate", move |engine, object, _args| {
                let id = window_id(engine, object);
                let ok = shared.borrow_mut().activate_window(id);
                sync_window_properties(engine, object, &shared.borrow(), true);
                Ok(QmlValue::Bool(ok))
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "close", move |engine, object, _args| {
                let id = window_id(engine, object);
                let ok = shared.borrow_mut().send_event(id, "WM_DELETE_WINDOW");
                Ok(QmlValue::Bool(ok))
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "destroyWindow", move |engine, object, _args| {
                let id = window_id(engine, object);
                let ok = shared.borrow_mut().destroy_window(id);
                sync_window_properties(engine, object, &shared.borrow(), true);
                Ok(QmlValue::Bool(ok))
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "setWorkspace", move |engine, object, args| {
                let id = window_id(engine, object);
                let workspace = args.first().and_then(QmlValue::as_f64).map(|v| v as u32);
                let ok = shared.borrow_mut().set_workspace(id, workspace);
                sync_window_properties(engine, object, &shared.borrow(), true);
                Ok(QmlValue::Bool(ok))
            });
            let shared = factory_backend.clone();
            engine.register_native_method(object, "configure", move |engine, object, args| {
                let id = window_id(engine, object);
                let x = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0) as i32;
                let y = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0) as i32;
                let width = args.get(2).and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
                let height = args.get(3).and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
                let ok = shared
                    .borrow_mut()
                    .configure_window(id, x, y, width, height);
                sync_window_properties(engine, object, &shared.borrow(), true);
                Ok(QmlValue::Bool(ok))
            });
        });
    }

    // Flush hook: synthesize dimensions, auto-initialize panels on first
    // flush, and keep connection/window snapshots in sync with the backend.
    let flush_panels = panel_objects.clone();
    let flush_connections = connection_objects.clone();
    let flush_windows = window_objects.clone();
    engine.register_native_flush_hook(move |engine| {
        let live_panels: Vec<ObjectId> = flush_panels
            .borrow()
            .iter()
            .copied()
            .filter(|object| engine.object(*object).is_some())
            .collect();
        flush_panels
            .borrow_mut()
            .retain(|object| engine.object(*object).is_some());
        for object in live_panels {
            sync_panel_from_engine(engine, object, &backend);
            let needs_init = backend
                .borrow()
                .panel_for_object(object)
                .is_some_and(|panel| !panel.initialized);
            if needs_init {
                backend.borrow_mut().init_panel(object);
            }
        }
        let live_connections: Vec<ObjectId> = flush_connections
            .borrow()
            .iter()
            .copied()
            .filter(|object| engine.object(*object).is_some())
            .collect();
        flush_connections
            .borrow_mut()
            .retain(|object| engine.object(*object).is_some());
        for object in live_connections {
            sync_connection_properties(engine, object, &backend.borrow(), false);
        }
        let live_windows: Vec<ObjectId> = flush_windows
            .borrow()
            .iter()
            .copied()
            .filter(|object| engine.object(*object).is_some())
            .collect();
        flush_windows
            .borrow_mut()
            .retain(|object| engine.object(*object).is_some());
        for object in live_windows {
            sync_window_properties(engine, object, &backend.borrow(), false);
        }
    });
}

fn read_bool(engine: &Engine, object: ObjectId, name: &str) -> Option<bool> {
    engine
        .get_property(object, name)
        .ok()
        .map(|v| v.is_truthy())
}

fn read_f64(engine: &Engine, object: ObjectId, name: &str) -> Option<f64> {
    engine
        .get_property(object, name)
        .ok()
        .and_then(|v| v.as_f64())
}

fn read_screen_name(engine: &Engine, object: ObjectId) -> String {
    match engine.get_property(object, "screen").ok() {
        Some(QmlValue::Map(map)) => map
            .get("name")
            .map(QmlValue::to_js_string)
            .unwrap_or_default(),
        Some(QmlValue::Object(id)) => engine
            .get_property(id, "name")
            .map(|value| value.to_js_string())
            .unwrap_or_default(),
        Some(QmlValue::String(name)) => name,
        _ => String::new(),
    }
}

fn group_bool(engine: &Engine, object: ObjectId, group: &str, name: &str) -> Option<bool> {
    let id = engine.group_object(object, group)?;
    read_bool(engine, id, name)
}

fn group_f64(engine: &Engine, object: ObjectId, group: &str, name: &str) -> Option<f64> {
    let id = engine.group_object(object, group)?;
    read_f64(engine, id, name)
}

fn margin_value(engine: &Engine, object: ObjectId, name: &str) -> i32 {
    if let Some(value) = group_f64(engine, object, "margins", name) {
        return value as i32;
    }
    match engine.get_property(object, "margins").ok() {
        Some(QmlValue::Map(map)) => map.get(name).and_then(QmlValue::as_f64).unwrap_or(0.0) as i32,
        Some(QmlValue::Object(id)) => read_f64(engine, id, name).unwrap_or(0.0) as i32,
        _ => 0,
    }
}

fn sync_panel_from_engine(
    engine: &mut Engine,
    object: ObjectId,
    backend: &Rc<RefCell<X11HeadlessBackend>>,
) {
    if engine.object(object).is_none() {
        return;
    }
    let anchors_left = group_bool(engine, object, "anchors", "left").unwrap_or(false);
    let anchors_right = group_bool(engine, object, "anchors", "right").unwrap_or(false);
    let anchors_top = group_bool(engine, object, "anchors", "top").unwrap_or(false);
    let anchors_bottom = group_bool(engine, object, "anchors", "bottom").unwrap_or(false);
    let margins_top = margin_value(engine, object, "top");
    let margins_bottom = margin_value(engine, object, "bottom");
    let margins_left = margin_value(engine, object, "left");
    let margins_right = margin_value(engine, object, "right");
    let exclusive_zone = read_f64(engine, object, "exclusiveZone").unwrap_or(-1.0) as i32;
    let exclusion_mode = read_f64(engine, object, "exclusionMode").unwrap_or(0.0) as i32;
    let above_windows = read_bool(engine, object, "aboveWindows").unwrap_or(true);
    let focusable = read_bool(engine, object, "focusable").unwrap_or(false);
    let visible = read_bool(engine, object, "visible").unwrap_or(true);
    let screen = read_screen_name(engine, object);
    let mut width = read_f64(engine, object, "width")
        .filter(|value| *value > 0.0)
        .or_else(|| read_f64(engine, object, "implicitWidth"))
        .unwrap_or(0.0) as u32;
    let mut height = read_f64(engine, object, "height")
        .filter(|value| *value > 0.0)
        .or_else(|| read_f64(engine, object, "implicitHeight"))
        .unwrap_or(0.0) as u32;
    let (screen_width, screen_height) = {
        let state = backend.borrow();
        state
            .screens
            .first()
            .map(|screen| (screen.width, screen.height))
            .unwrap_or((1920, 1080))
    };
    if width == 0 && (anchors_left || anchors_right) {
        width = screen_width
            .saturating_sub(margins_left.max(0) as u32)
            .saturating_sub(margins_right.max(0) as u32);
    }
    if height == 0 && (anchors_top || anchors_bottom) {
        height = screen_height
            .saturating_sub(margins_top.max(0) as u32)
            .saturating_sub(margins_bottom.max(0) as u32);
    }
    let mut x = read_f64(engine, object, "x").unwrap_or(0.0) as i32;
    let mut y = read_f64(engine, object, "y").unwrap_or(0.0) as i32;
    if anchors_left {
        x = margins_left;
    } else if anchors_right {
        x = screen_width as i32 - width as i32 - margins_right;
    }
    if anchors_top {
        y = margins_top;
    } else if anchors_bottom {
        y = screen_height as i32 - height as i32 - margins_bottom;
    }
    backend.borrow_mut().sync_panel(
        object,
        x,
        y,
        width,
        height,
        anchors_left,
        anchors_right,
        anchors_top,
        anchors_bottom,
        margins_top,
        margins_bottom,
        margins_left,
        margins_right,
        exclusive_zone,
        exclusion_mode,
        above_windows,
        focusable,
        visible,
        screen,
    );
}

fn window_to_qml(id: u32, window: &X11HeadlessWindow, active: Option<u32>) -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert("id".into(), QmlValue::Number(id as f64));
    map.insert("parent".into(), QmlValue::Number(window.parent as f64));
    map.insert("title".into(), QmlValue::String(window.title.clone()));
    map.insert(
        "className".into(),
        QmlValue::String(window.class_name.clone()),
    );
    map.insert(
        "instanceName".into(),
        QmlValue::String(window.instance_name.clone()),
    );
    map.insert("appId".into(), QmlValue::String(window.app_id.clone()));
    map.insert(
        "windowType".into(),
        QmlValue::String(window.window_type.clone()),
    );
    map.insert(
        "workspace".into(),
        QmlValue::Number(window.workspace.unwrap_or(u32::MAX) as f64),
    );
    map.insert("mapped".into(), QmlValue::Bool(window.mapped));
    map.insert(
        "overrideRedirect".into(),
        QmlValue::Bool(window.override_redirect),
    );
    map.insert("x".into(), QmlValue::Number(window.x as f64));
    map.insert("y".into(), QmlValue::Number(window.y as f64));
    map.insert("width".into(), QmlValue::Number(window.width as f64));
    map.insert("height".into(), QmlValue::Number(window.height as f64));
    map.insert("active".into(), QmlValue::Bool(active == Some(id)));
    map.insert(
        "pid".into(),
        QmlValue::Number(window.pid.unwrap_or(0) as f64),
    );
    QmlValue::Map(map)
}

fn set_if_changed(engine: &mut Engine, object: ObjectId, name: &str, value: QmlValue) -> bool {
    let current = engine.get_property(object, name).ok();
    if current.as_ref() == Some(&value) {
        return false;
    }
    let _ = engine.set_property(object, name, value);
    true
}

fn emit_connection_event(engine: &mut Engine, object: ObjectId, signal: &str, args: Vec<QmlValue>) {
    let _ = engine.emit_signal(object, signal, args);
}

fn sync_connection_properties(
    engine: &mut Engine,
    object: ObjectId,
    backend: &X11HeadlessBackend,
    emit: bool,
) {
    let connected = set_if_changed(
        engine,
        object,
        "connected",
        QmlValue::Bool(backend.connected),
    );
    let display = set_if_changed(
        engine,
        object,
        "display",
        QmlValue::String(backend.display.clone()),
    );
    let _ = set_if_changed(
        engine,
        object,
        "name",
        QmlValue::String(backend.name.clone()),
    );
    let screens = backend
        .screens
        .iter()
        .map(|screen| {
            let mut map = BTreeMap::new();
            map.insert("name".into(), QmlValue::String(screen.name.clone()));
            map.insert("x".into(), QmlValue::Number(screen.x as f64));
            map.insert("y".into(), QmlValue::Number(screen.y as f64));
            map.insert("width".into(), QmlValue::Number(screen.width as f64));
            map.insert("height".into(), QmlValue::Number(screen.height as f64));
            map.insert("scale".into(), QmlValue::Number(screen.scale));
            map.insert("primary".into(), QmlValue::Bool(screen.primary));
            map.insert("refreshRate".into(), QmlValue::Number(screen.refresh_mhz as f64 / 1000.0));
            map.insert("refreshMhz".into(), QmlValue::Number(screen.refresh_mhz as f64));
            QmlValue::Map(map)
        })
        .collect::<Vec<_>>();
    let screens_changed = set_if_changed(engine, object, "screens", QmlValue::Array(screens));
    let windows = backend
        .windows
        .iter()
        .map(|(id, window)| window_to_qml(*id, window, backend.active_window))
        .collect::<Vec<_>>();
    let windows_changed = set_if_changed(engine, object, "windows", QmlValue::Array(windows));
    let active = set_if_changed(
        engine,
        object,
        "activeWindow",
        QmlValue::Number(backend.active_window.unwrap_or(0) as f64),
    );
    let workspace = set_if_changed(
        engine,
        object,
        "currentWorkspace",
        QmlValue::Number(backend.current_workspace as f64),
    );
    let workspace_count = set_if_changed(
        engine,
        object,
        "workspaceCount",
        QmlValue::Number(backend.workspace_count as f64),
    );
    let mut atoms = BTreeMap::new();
    for (name, atom) in &backend.atoms {
        atoms.insert(name.clone(), QmlValue::Number(*atom as f64));
    }
    let atoms_changed = set_if_changed(engine, object, "atoms", QmlValue::Map(atoms));
    let mut root_properties = BTreeMap::new();
    for (name, value) in &backend.root_properties {
        root_properties.insert(name.clone(), QmlValue::String(value.clone()));
    }
    let _ = set_if_changed(
        engine,
        object,
        "rootProperties",
        QmlValue::Map(root_properties),
    );
    let _ = set_if_changed(
        engine,
        object,
        "extensionStatus",
        QmlValue::String(backend.extension_status.clone()),
    );
    let reconnect = set_if_changed(
        engine,
        object,
        "reconnectCount",
        QmlValue::Number(backend.reconnect_count as f64),
    );
    let error = set_if_changed(
        engine,
        object,
        "error",
        QmlValue::String(backend.error.clone()),
    );
    if emit {
        if connected {
            emit_connection_event(engine, object, "connectedChanged", vec![]);
        }
        if display || reconnect {
            // display changes do not have a dedicated upstream signal; refresh
            // the generic error/property state via actions only.
        }
        if screens_changed {
            emit_connection_event(engine, object, "screensChanged", vec![]);
        }
        if windows_changed {
            emit_connection_event(engine, object, "windowsChanged", vec![]);
        }
        if active {
            emit_connection_event(engine, object, "activeWindowChanged", vec![]);
        }
        if workspace {
            emit_connection_event(engine, object, "workspaceChanged", vec![]);
        }
        if atoms_changed {
            emit_connection_event(engine, object, "atomsChanged", vec![]);
        }
        if error && !backend.error.is_empty() {
            emit_connection_event(
                engine,
                object,
                "errorOccurred",
                vec![QmlValue::String(backend.error.clone())],
            );
        }
    }
    let _ = workspace_count;
}

/// Synchronize and emit QML X11 signals after a live backend update.
pub(crate) fn notify_x11_live(
    engine: &mut Engine,
    backend: &X11HeadlessBackend,
    added_windows: &[u32],
    removed_windows: &[u32],
    connected_event: Option<bool>,
    reconnected: bool,
) {
    let ids = engine.object_ids();
    for id in ids {
        if engine.type_name(id) != Some("X11Connection") {
            continue;
        }
        sync_connection_properties(engine, id, backend, true);
        for window in added_windows {
            emit_connection_event(engine, id, "windowAdded", vec![QmlValue::Number(*window as f64)]);
        }
        for window in removed_windows {
            emit_connection_event(engine, id, "windowRemoved", vec![QmlValue::Number(*window as f64)]);
        }
        if let Some(connected) = connected_event {
            if connected {
                emit_connection_event(engine, id, "connectedChanged", vec![]);
            } else {
                emit_connection_event(engine, id, "disconnected", vec![]);
            }
        }
        if reconnected {
            emit_connection_event(engine, id, "reconnected", vec![]);
        }
        if !backend.error.is_empty() {
            emit_connection_event(
                engine,
                id,
                "errorOccurred",
                vec![QmlValue::String(backend.error.clone())],
            );
        }
    }
    for id in engine.object_ids() {
        if engine.type_name(id) == Some("X11Window") {
            sync_window_properties(engine, id, backend, true);
        }
    }
}

fn window_id(engine: &Engine, object: ObjectId) -> u32 {
    let window_id = read_f64(engine, object, "windowId").unwrap_or(0.0);
    if window_id > 0.0 {
        window_id as u32
    } else {
        read_f64(engine, object, "id").unwrap_or(0.0) as u32
    }
}

fn sync_window_properties(
    engine: &mut Engine,
    object: ObjectId,
    backend: &X11HeadlessBackend,
    emit: bool,
) {
    let id = window_id(engine, object);
    if id == 0 {
        return;
    }
    let Some(window) = backend.windows.get(&id) else {
        return;
    };
    let _ = set_if_changed(engine, object, "windowId", QmlValue::Number(id as f64));
    let title_changed = set_if_changed(
        engine,
        object,
        "title",
        QmlValue::String(window.title.clone()),
    );
    let class_changed = set_if_changed(
        engine,
        object,
        "className",
        QmlValue::String(window.class_name.clone()),
    );
    let instance_changed = set_if_changed(
        engine,
        object,
        "instanceName",
        QmlValue::String(window.instance_name.clone()),
    );
    let app_id = if window.app_id.is_empty() {
        if !window.instance_name.is_empty() {
            window.instance_name.clone()
        } else {
            window.class_name.clone()
        }
    } else {
        window.app_id.clone()
    };
    let _ = set_if_changed(engine, object, "appId", QmlValue::String(app_id));
    let _ = set_if_changed(
        engine,
        object,
        "pid",
        QmlValue::Number(window.pid.unwrap_or(0) as f64),
    );
    let type_changed = set_if_changed(
        engine,
        object,
        "windowType",
        QmlValue::String(window.window_type.clone()),
    );
    let workspace_changed = set_if_changed(
        engine,
        object,
        "workspace",
        QmlValue::Number(window.workspace.unwrap_or(u32::MAX) as f64),
    );
    let mapped_changed = set_if_changed(engine, object, "mapped", QmlValue::Bool(window.mapped));
    let x_changed = set_if_changed(engine, object, "x", QmlValue::Number(window.x as f64));
    let y_changed = set_if_changed(engine, object, "y", QmlValue::Number(window.y as f64));
    let w_changed = set_if_changed(
        engine,
        object,
        "width",
        QmlValue::Number(window.width as f64),
    );
    let h_changed = set_if_changed(
        engine,
        object,
        "height",
        QmlValue::Number(window.height as f64),
    );
    let active_changed = set_if_changed(
        engine,
        object,
        "active",
        QmlValue::Bool(backend.active_window == Some(id)),
    );
    let _ = (class_changed, instance_changed);
    if emit {
        if title_changed {
            emit_connection_event(engine, object, "titleChanged", vec![]);
        }
        if workspace_changed {
            emit_connection_event(engine, object, "workspaceChanged", vec![]);
        }
        if mapped_changed {
            emit_connection_event(engine, object, "mappedChanged", vec![]);
        }
        if type_changed {
            emit_connection_event(engine, object, "windowTypeChanged", vec![]);
        }
        if x_changed || y_changed || w_changed || h_changed {
            emit_connection_event(engine, object, "geometryChanged", vec![]);
        }
        let _ = active_changed;
    }
}
