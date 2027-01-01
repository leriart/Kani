//! Pure models for background-effect, screen-corner overlays, global
//! shortcuts and xdg-toplevel resize/configure control.

use std::collections::BTreeMap;

use crate::input::{InputRegion, Rect};
use crate::spec::{Anchors, KeyboardInteractivity, Layer, Margins, WindowSpec};
use crate::state::SurfaceId;

// ---------------------------------------------------------------------------
// ext_background_effect_v1
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BackgroundEffectId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BackgroundEffectCapabilities {
    pub blur: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundEffect {
    pub id: BackgroundEffectId,
    pub surface: SurfaceId,
    pub blur_region: Option<InputRegion>,
    pub destroyed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackgroundEffectAction {
    CreateEffect {
        id: BackgroundEffectId,
        surface: SurfaceId,
    },
    SetBlurRegion {
        id: BackgroundEffectId,
        region: Option<InputRegion>,
    },
    DestroyEffect { id: BackgroundEffectId },
}

#[derive(Debug, Clone, Default)]
pub struct BackgroundEffectState {
    capabilities: BackgroundEffectCapabilities,
    next_id: u64,
    effects: BTreeMap<BackgroundEffectId, BackgroundEffect>,
    actions: Vec<BackgroundEffectAction>,
}

impl BackgroundEffectState {
    pub fn new() -> Self {
        Self {
            capabilities: BackgroundEffectCapabilities::default(),
            next_id: 1,
            effects: BTreeMap::new(),
            actions: Vec::new(),
        }
    }

    /// Manager advertises `capabilities`.
    pub fn set_capabilities(&mut self, capabilities: BackgroundEffectCapabilities) {
        self.capabilities = capabilities;
    }

    pub fn capabilities(&self) -> BackgroundEffectCapabilities {
        self.capabilities
    }

    /// Create a background effect object for a `wl_surface`.
    pub fn create_effect(&mut self, surface: SurfaceId) -> BackgroundEffectId {
        let id = BackgroundEffectId(self.next_id);
        self.next_id += 1;
        self.effects.insert(
            id,
            BackgroundEffect {
                id,
                surface,
                blur_region: None,
                destroyed: false,
            },
        );
        self.actions
            .push(BackgroundEffectAction::CreateEffect { id, surface });
        id
    }

    /// Set or clear the blur region (`set_blur_region`); requires blur capability.
    pub fn set_blur_region(
        &mut self,
        id: BackgroundEffectId,
        region: Option<InputRegion>,
    ) -> Result<(), &'static str> {
        if !self.capabilities.blur && region.is_some() {
            return Err("background-effect blur capability not advertised");
        }
        let effect = self
            .effects
            .get_mut(&id)
            .ok_or("unknown background effect")?;
        effect.blur_region = region.clone();
        self.actions
            .push(BackgroundEffectAction::SetBlurRegion { id, region });
        Ok(())
    }

    pub fn destroy(&mut self, id: BackgroundEffectId) -> bool {
        if let Some(effect) = self.effects.get_mut(&id) {
            effect.destroyed = true;
            self.effects.remove(&id);
            self.actions
                .push(BackgroundEffectAction::DestroyEffect { id });
            true
        } else {
            false
        }
    }

    pub fn surface_destroyed(&mut self, surface: SurfaceId) {
        let ids: Vec<BackgroundEffectId> = self
            .effects
            .values()
            .filter(|effect| effect.surface == surface)
            .map(|effect| effect.id)
            .collect();
        for id in ids {
            self.destroy(id);
        }
    }

    pub fn effect(&self, id: BackgroundEffectId) -> Option<&BackgroundEffect> {
        self.effects.get(&id)
    }

    pub fn effect_for_surface(&self, surface: SurfaceId) -> Option<&BackgroundEffect> {
        self.effects.values().find(|effect| effect.surface == surface)
    }

    pub fn effects(&self) -> impl Iterator<Item = &BackgroundEffect> {
        self.effects.values()
    }

    pub fn effects_count(&self) -> usize {
        self.effects.len()
    }

    pub fn actions(&self) -> &[BackgroundEffectAction] {
        &self.actions
    }

    pub fn take_actions(&mut self) -> Vec<BackgroundEffectAction> {
        std::mem::take(&mut self.actions)
    }
}

// ---------------------------------------------------------------------------
// Screen corner overlay model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScreenCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl ScreenCorner {
    pub const ALL: [ScreenCorner; 4] = [
        ScreenCorner::TopLeft,
        ScreenCorner::TopRight,
        ScreenCorner::BottomLeft,
        ScreenCorner::BottomRight,
    ];

    pub fn anchors(self) -> Anchors {
        match self {
            ScreenCorner::TopLeft => Anchors::TOP | Anchors::LEFT,
            ScreenCorner::TopRight => Anchors::TOP | Anchors::RIGHT,
            ScreenCorner::BottomLeft => Anchors::BOTTOM | Anchors::LEFT,
            ScreenCorner::BottomRight => Anchors::BOTTOM | Anchors::RIGHT,
        }
    }

    pub const fn namespace(self) -> &'static str {
        match self {
            ScreenCorner::TopLeft => "corner-top-left",
            ScreenCorner::TopRight => "corner-top-right",
            ScreenCorner::BottomLeft => "corner-bottom-left",
            ScreenCorner::BottomRight => "corner-bottom-right",
        }
    }
}

/// A screen-corner overlay specification: an Overlay layer surface anchored
/// to one corner, click-through by default (`InputRegion::Empty`), with a
/// rounded hit mask when interaction is requested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenCornerSpec {
    pub corner: ScreenCorner,
    pub output: Option<String>,
    pub size: (u32, u32),
    pub radius: u32,
    pub click_through: bool,
    pub layer: Layer,
    pub margins: Margins,
}

impl ScreenCornerSpec {
    pub fn new(corner: ScreenCorner, width: u32, height: u32, radius: u32) -> Self {
        Self {
            corner,
            output: None,
            size: (width, height),
            radius,
            click_through: true,
            layer: Layer::Overlay,
            margins: Margins::ZERO,
        }
    }

    pub fn with_output(mut self, output: impl Into<String>) -> Self {
        self.output = Some(output.into());
        self
    }

    pub fn with_click_through(mut self, click_through: bool) -> Self {
        self.click_through = click_through;
        self
    }

    pub fn input_region(&self) -> InputRegion {
        if self.click_through {
            InputRegion::Empty
        } else {
            InputRegion::rounded_rect(self.size.0, self.size.1, self.radius)
        }
    }

    pub fn to_window_spec(&self) -> WindowSpec {
        WindowSpec {
            layer: self.layer,
            namespace: self.corner.namespace().to_string(),
            anchors: self.corner.anchors(),
            size: Some(self.size),
            margins: self.margins,
            exclusive_zone: Some(0),
            keyboard_interactivity: KeyboardInteractivity::None,
            output: self.output.clone(),
            scale: 1.0,
            xdg: false,
        }
    }

    /// Resolve logical placement within an output of `output_size`.
    pub fn placement(&self, output_size: (u32, u32)) -> Rect {
        let (w, h) = (self.size.0 as i32, self.size.1 as i32);
        let ow = output_size.0 as i32;
        let oh = output_size.1 as i32;
        let x = match self.corner {
            ScreenCorner::TopLeft | ScreenCorner::BottomLeft => self.margins.left,
            ScreenCorner::TopRight | ScreenCorner::BottomRight => {
                ow - w - self.margins.right
            }
        };
        let y = match self.corner {
            ScreenCorner::TopLeft | ScreenCorner::TopRight => self.margins.top,
            ScreenCorner::BottomLeft | ScreenCorner::BottomRight => {
                oh - h - self.margins.bottom
            }
        };
        Rect::new(x, y, w, h)
    }
}

#[derive(Debug, Clone, Default)]
pub struct ScreenCornerState {
    corners: BTreeMap<&'static str, ScreenCornerSpec>,
}

impl ScreenCornerState {
    pub fn new() -> Self {
        Self {
            corners: BTreeMap::new(),
        }
    }

    pub fn set(&mut self, spec: ScreenCornerSpec) {
        self.corners.insert(spec.corner.namespace(), spec);
    }

    pub fn get(&self, corner: ScreenCorner) -> Option<&ScreenCornerSpec> {
        self.corners.get(corner.namespace())
    }

    pub fn remove(&mut self, corner: ScreenCorner) -> Option<ScreenCornerSpec> {
        self.corners.remove(corner.namespace())
    }

    pub fn specs(&self) -> impl Iterator<Item = &ScreenCornerSpec> {
        self.corners.values()
    }

    /// Build a plan for all four corners of an output.
    pub fn standard(
        output: Option<&str>,
        size: (u32, u32),
        radius: u32,
        click_through: bool,
    ) -> Self {
        let mut state = Self::new();
        for corner in ScreenCorner::ALL {
            let mut spec = ScreenCornerSpec::new(corner, size.0, size.1, radius)
                .with_click_through(click_through);
            if let Some(output) = output {
                spec = spec.with_output(output);
            }
            state.set(spec);
        }
        state
    }

    pub fn window_specs(&self) -> Vec<WindowSpec> {
        self.corners.values().map(ScreenCornerSpec::to_window_spec).collect()
    }
}

// ---------------------------------------------------------------------------
// Global shortcuts (Hyprland global shortcuts / Wayland global shortcuts)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GlobalShortcutId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlobalShortcutPhase {
    Pending,
    Bound,
    Denied,
    Revoked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalShortcut {
    pub id: GlobalShortcutId,
    pub name: String,
    pub description: String,
    pub trigger: String,
    /// Optional surface scoping the shortcut; `None` is global.
    pub surface: Option<SurfaceId>,
    pub phase: GlobalShortcutPhase,
    pub pressed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlobalShortcutAction {
    Bind {
        id: GlobalShortcutId,
        name: String,
        description: String,
        trigger: String,
        surface: Option<SurfaceId>,
    },
    Unbind { id: GlobalShortcutId },
}

/// Signals delivered to QML/consumers on shortcut activation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlobalShortcutSignal {
    Pressed {
        id: GlobalShortcutId,
        name: String,
        timestamp_ms: u64,
    },
    Released {
        id: GlobalShortcutId,
        name: String,
        timestamp_ms: u64,
    },
    Activated {
        id: GlobalShortcutId,
        name: String,
    },
    Denied {
        id: GlobalShortcutId,
        name: String,
        reason: Option<String>,
    },
    Revoked {
        id: GlobalShortcutId,
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlobalShortcutError {
    UnknownShortcut(GlobalShortcutId),
    DuplicateName(String),
}

impl std::fmt::Display for GlobalShortcutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GlobalShortcutError::UnknownShortcut(id) => {
                write!(f, "unknown global shortcut {}", id.0)
            }
            GlobalShortcutError::DuplicateName(name) => {
                write!(f, "global shortcut '{name}' is already registered")
            }
        }
    }
}

impl std::error::Error for GlobalShortcutError {}

#[derive(Debug, Clone, Default)]
pub struct GlobalShortcutsState {
    next_id: u64,
    shortcuts: BTreeMap<GlobalShortcutId, GlobalShortcut>,
    actions: Vec<GlobalShortcutAction>,
    signals: Vec<GlobalShortcutSignal>,
}

impl GlobalShortcutsState {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            shortcuts: BTreeMap::new(),
            actions: Vec::new(),
            signals: Vec::new(),
        }
    }

    pub fn bind(
        &mut self,
        name: impl Into<String>,
        description: impl Into<String>,
        trigger: impl Into<String>,
        surface: Option<SurfaceId>,
    ) -> Result<GlobalShortcutId, GlobalShortcutError> {
        let name = name.into();
        if self.shortcuts.values().any(|shortcut| shortcut.name == name) {
            return Err(GlobalShortcutError::DuplicateName(name));
        }
        let id = GlobalShortcutId(self.next_id);
        self.next_id += 1;
        let description = description.into();
        let trigger = trigger.into();
        self.shortcuts.insert(
            id,
            GlobalShortcut {
                id,
                name: name.clone(),
                description: description.clone(),
                trigger: trigger.clone(),
                surface,
                phase: GlobalShortcutPhase::Pending,
                pressed: false,
            },
        );
        self.actions.push(GlobalShortcutAction::Bind {
            id,
            name,
            description,
            trigger,
            surface,
        });
        Ok(id)
    }

    pub fn unbind(&mut self, id: GlobalShortcutId) -> Result<(), GlobalShortcutError> {
        if self.shortcuts.remove(&id).is_none() {
            return Err(GlobalShortcutError::UnknownShortcut(id));
        }
        self.actions.push(GlobalShortcutAction::Unbind { id });
        Ok(())
    }

    /// Compositor confirms the shortcut is bound.
    pub fn bound(&mut self, id: GlobalShortcutId) -> Result<(), GlobalShortcutError> {
        let shortcut = self
            .shortcuts
            .get_mut(&id)
            .ok_or(GlobalShortcutError::UnknownShortcut(id))?;
        shortcut.phase = GlobalShortcutPhase::Bound;
        Ok(())
    }

    pub fn denied(
        &mut self,
        id: GlobalShortcutId,
        reason: Option<String>,
    ) -> Result<(), GlobalShortcutError> {
        let shortcut = self
            .shortcuts
            .get_mut(&id)
            .ok_or(GlobalShortcutError::UnknownShortcut(id))?;
        shortcut.phase = GlobalShortcutPhase::Denied;
        shortcut.pressed = false;
        let name = shortcut.name.clone();
        self.signals.push(GlobalShortcutSignal::Denied {
            id,
            name,
            reason,
        });
        Ok(())
    }

    pub fn revoked(&mut self, id: GlobalShortcutId) -> Result<(), GlobalShortcutError> {
        let shortcut = self
            .shortcuts
            .get_mut(&id)
            .ok_or(GlobalShortcutError::UnknownShortcut(id))?;
        shortcut.phase = GlobalShortcutPhase::Revoked;
        shortcut.pressed = false;
        let name = shortcut.name.clone();
        self.signals
            .push(GlobalShortcutSignal::Revoked { id, name });
        Ok(())
    }

    pub fn pressed(
        &mut self,
        id: GlobalShortcutId,
        timestamp_ms: u64,
    ) -> Result<(), GlobalShortcutError> {
        let shortcut = self
            .shortcuts
            .get_mut(&id)
            .ok_or(GlobalShortcutError::UnknownShortcut(id))?;
        shortcut.pressed = true;
        let name = shortcut.name.clone();
        self.signals.push(GlobalShortcutSignal::Pressed {
            id,
            name,
            timestamp_ms,
        });
        Ok(())
    }

    pub fn released(
        &mut self,
        id: GlobalShortcutId,
        timestamp_ms: u64,
    ) -> Result<(), GlobalShortcutError> {
        let shortcut = self
            .shortcuts
            .get_mut(&id)
            .ok_or(GlobalShortcutError::UnknownShortcut(id))?;
        shortcut.pressed = false;
        let name = shortcut.name.clone();
        self.signals.push(GlobalShortcutSignal::Released {
            id,
            name,
            timestamp_ms,
        });
        Ok(())
    }

    pub fn activated(&mut self, id: GlobalShortcutId) -> Result<(), GlobalShortcutError> {
        let shortcut = self
            .shortcuts
            .get_mut(&id)
            .ok_or(GlobalShortcutError::UnknownShortcut(id))?;
        let name = shortcut.name.clone();
        self.signals
            .push(GlobalShortcutSignal::Activated { id, name });
        Ok(())
    }

    pub fn shortcut(&self, id: GlobalShortcutId) -> Option<&GlobalShortcut> {
        self.shortcuts.get(&id)
    }

    pub fn shortcut_by_name(&self, name: &str) -> Option<&GlobalShortcut> {
        self.shortcuts.values().find(|shortcut| shortcut.name == name)
    }

    pub fn shortcuts(&self) -> impl Iterator<Item = &GlobalShortcut> {
        self.shortcuts.values()
    }

    pub fn signals(&self) -> &[GlobalShortcutSignal] {
        &self.signals
    }

    pub fn take_signals(&mut self) -> Vec<GlobalShortcutSignal> {
        std::mem::take(&mut self.signals)
    }

    pub fn actions(&self) -> &[GlobalShortcutAction] {
        &self.actions
    }

    pub fn take_actions(&mut self) -> Vec<GlobalShortcutAction> {
        std::mem::take(&mut self.actions)
    }
}

// ---------------------------------------------------------------------------
// xdg-toplevel resize/configure control
// ---------------------------------------------------------------------------

/// `xdg_toplevel.resize_edge` bitfield.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ResizeEdge(u32);

impl ResizeEdge {
    pub const NONE: Self = Self(0);
    pub const TOP: Self = Self(1);
    pub const BOTTOM: Self = Self(2);
    pub const LEFT: Self = Self(4);
    pub const RIGHT: Self = Self(8);
    pub const TOP_LEFT: Self = Self(1 | 4);
    pub const BOTTOM_LEFT: Self = Self(2 | 4);
    pub const TOP_RIGHT: Self = Self(1 | 8);
    pub const BOTTOM_RIGHT: Self = Self(2 | 8);

    pub const fn from_bits(bits: u32) -> Option<Self> {
        if bits & !0x0f == 0 {
            Some(Self(bits))
        } else {
            None
        }
    }

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToplevelState {
    Maximized,
    Fullscreen,
    Resizing,
    Activated,
    TiledLeft,
    TiledRight,
    TiledTop,
    TiledBottom,
    Suspended,
}

/// xdg-toplevel configure payload.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ToplevelConfigure {
    pub width: u32,
    pub height: u32,
    pub states: Vec<ToplevelState>,
    pub bounds: Option<(u32, u32)>,
}

impl ToplevelConfigure {
    pub fn is_maximized(&self) -> bool {
        self.states.contains(&ToplevelState::Maximized)
    }

    pub fn is_fullscreen(&self) -> bool {
        self.states.contains(&ToplevelState::Fullscreen)
    }

    pub fn is_activated(&self) -> bool {
        self.states.contains(&ToplevelState::Activated)
    }

    pub fn is_tiled(&self) -> bool {
        self.states.iter().any(|state| {
            matches!(
                state,
                ToplevelState::TiledLeft
                    | ToplevelState::TiledRight
                    | ToplevelState::TiledTop
                    | ToplevelState::TiledBottom
            )
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowControlAction {
    Resize {
        surface: SurfaceId,
        seat: Option<String>,
        serial: u32,
        edge: ResizeEdge,
    },
    Move {
        surface: SurfaceId,
        seat: Option<String>,
        serial: u32,
    },
    AckConfigure { surface: SurfaceId, serial: u32 },
    Close { surface: SurfaceId },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowControlError {
    ZeroSerial,
    EmptyResizeEdge,
    InvalidSize,
    InvalidBounds,
    UnknownSurface(SurfaceId),
}

impl std::fmt::Display for WindowControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WindowControlError::ZeroSerial => write!(f, "serial must be non-zero"),
            WindowControlError::EmptyResizeEdge => write!(f, "resize edge must not be empty"),
            WindowControlError::InvalidSize => write!(f, "invalid window size"),
            WindowControlError::InvalidBounds => write!(f, "invalid window bounds"),
            WindowControlError::UnknownSurface(id) => write!(f, "unknown surface {}", id.0),
        }
    }
}

impl std::error::Error for WindowControlError {}

/// Per-window xdg-toplevel configure/resize state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowControlState {
    pub surface: SurfaceId,
    pub min_size: Option<(u32, u32)>,
    pub max_size: Option<(u32, u32)>,
    pub bounds: Option<(u32, u32)>,
    pub configure: ToplevelConfigure,
    pub last_serial: Option<u32>,
    pub pending_configure: Option<ToplevelConfigure>,
    pub close_requested: bool,
}

impl WindowControlState {
    pub fn new(surface: SurfaceId) -> Self {
        Self {
            surface,
            min_size: None,
            max_size: None,
            bounds: None,
            configure: ToplevelConfigure::default(),
            last_serial: None,
            pending_configure: None,
            close_requested: false,
        }
    }

    /// `xdg_toplevel.set_min_size`; zero axes mean unconstrained.
    pub fn set_min_size(&mut self, width: u32, height: u32) -> Result<(), WindowControlError> {
        if width == 0 && height != 0 || height == 0 && width != 0 {
            return Err(WindowControlError::InvalidSize);
        }
        if let Some((max_w, max_h)) = self.max_size {
            if width > 0 && max_w > 0 && width > max_w {
                return Err(WindowControlError::InvalidSize);
            }
            if height > 0 && max_h > 0 && height > max_h {
                return Err(WindowControlError::InvalidSize);
            }
        }
        self.min_size = if width == 0 && height == 0 {
            None
        } else {
            Some((width, height))
        };
        Ok(())
    }

    /// `xdg_toplevel.set_max_size`; zero axes mean unconstrained.
    pub fn set_max_size(&mut self, width: u32, height: u32) -> Result<(), WindowControlError> {
        if let Some((min_w, min_h)) = self.min_size {
            if width > 0 && min_w > 0 && width < min_w {
                return Err(WindowControlError::InvalidSize);
            }
            if height > 0 && min_h > 0 && height < min_h {
                return Err(WindowControlError::InvalidSize);
            }
        }
        self.max_size = if width == 0 && height == 0 {
            None
        } else {
            Some((width, height))
        };
        Ok(())
    }

    /// `xdg_toplevel.set_maximized` / `unmaximized`.
    pub fn set_maximized(&mut self, maximized: bool) {
        set_state(&mut self.configure.states, ToplevelState::Maximized, maximized);
    }

    /// `xdg_toplevel.set_fullscreen` / `unset_fullscreen`.
    pub fn set_fullscreen(&mut self, fullscreen: bool) {
        set_state(&mut self.configure.states, ToplevelState::Fullscreen, fullscreen);
    }

    /// Client requests an interactive resize; validates serial and edge.
    pub fn request_resize(
        &mut self,
        seat: Option<String>,
        serial: u32,
        edge: ResizeEdge,
    ) -> Result<WindowControlAction, WindowControlError> {
        if serial == 0 {
            return Err(WindowControlError::ZeroSerial);
        }
        if edge.is_empty() {
            return Err(WindowControlError::EmptyResizeEdge);
        }
        Ok(WindowControlAction::Resize {
            surface: self.surface,
            seat,
            serial,
            edge,
        })
    }

    pub fn request_move(
        &mut self,
        seat: Option<String>,
        serial: u32,
    ) -> Result<WindowControlAction, WindowControlError> {
        if serial == 0 {
            return Err(WindowControlError::ZeroSerial);
        }
        Ok(WindowControlAction::Move {
            surface: self.surface,
            seat,
            serial,
        })
    }

    /// Compositor sends `xdg_toplevel.configure` with dimensions, states and
    /// optional bounds.  Zero dimensions mean "client decides" and fall back to
    /// the current requested size; min/max/bounds clamp positive dimensions.
    pub fn apply_configure(&mut self, mut configure: ToplevelConfigure) {
        if let Some((bw, bh)) = configure.bounds {
            self.bounds = Some((bw, bh));
        }
        if configure.width > 0 {
            configure.width = self.clamp_width(configure.width);
        }
        if configure.height > 0 {
            configure.height = self.clamp_height(configure.height);
        }
        self.pending_configure = Some(configure.clone());
        self.configure = configure;
    }

    /// Acknowledge the pending configure with the xdg_surface serial.
    pub fn ack_configure(
        &mut self,
        serial: u32,
    ) -> Result<WindowControlAction, WindowControlError> {
        if serial == 0 {
            return Err(WindowControlError::ZeroSerial);
        }
        self.last_serial = Some(serial);
        Ok(WindowControlAction::AckConfigure {
            surface: self.surface,
            serial,
        })
    }

    pub fn request_close(&mut self) -> WindowControlAction {
        self.close_requested = true;
        WindowControlAction::Close {
            surface: self.surface,
        }
    }

    fn clamp_width(&self, width: u32) -> u32 {
        let mut width = width;
        if let Some((min_w, _)) = self.min_size {
            if min_w > 0 {
                width = width.max(min_w);
            }
        }
        if let Some((max_w, _)) = self.max_size {
            if max_w > 0 {
                width = width.min(max_w);
            }
        }
        if let Some((bound_w, _)) = self.bounds {
            if bound_w > 0 {
                width = width.min(bound_w);
            }
        }
        width
    }

    fn clamp_height(&self, height: u32) -> u32 {
        let mut height = height;
        if let Some((_, min_h)) = self.min_size {
            if min_h > 0 {
                height = height.max(min_h);
            }
        }
        if let Some((_, max_h)) = self.max_size {
            if max_h > 0 {
                height = height.min(max_h);
            }
        }
        if let Some((_, bound_h)) = self.bounds {
            if bound_h > 0 {
                height = height.min(bound_h);
            }
        }
        height
    }
}

fn set_state(states: &mut Vec<ToplevelState>, state: ToplevelState, enabled: bool) {
    if enabled {
        if !states.contains(&state) {
            states.push(state);
        }
    } else {
        states.retain(|existing| *existing != state);
    }
}
