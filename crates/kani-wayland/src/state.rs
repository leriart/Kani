//! Pure Wayland shell state machine.
//!
//! This module knows nothing about sockets, `wl_proxy` objects or the live
//! session.  A real client translates protocol events into
//! [`CompositorEvent`]s and executes the returned [`Action`]s; tests drive the
//! same state machine through [`crate::EventLoop`] with injected events.

use std::collections::BTreeMap;

use crate::clipboard::{
    ClipboardError, ClipboardEvent, ClipboardRequest, ClipboardState, SelectionKind, SelectionOwner,
};
use crate::ime::{
    AppliedTextEdit, InputMethodEvent, InputMethodRequest, InputMethodState, TextInputEvent,
    TextInputRequest, TextInputState,
};
use crate::input::{InputRegion, Rect};
use crate::pointer::{
    GestureEvent, GestureState, InputRouter, PointerEvent, PointerFrame, PointerState,
    TouchEvent, TouchFrame, TouchState,
};
use crate::pool::{SurfaceKey, SurfacePool};
use crate::xkb::{KeyOutput, Modifiers as XkbModifiers, XkbError, XkbState};
use crate::popup::{
    Anchor, ConstraintAdjustment, ConstraintSolution, Gravity, PopupRect, Positioner,
};
use crate::scale::{ScaleSnapshot, ScaleState, configured_size, xdg_configured_size};
use crate::spec::{
    NamespaceClass, ResolvedSpec, SpecError, SurfaceKind, WindowSpec,
};

/// Stable identifier of a surface slot (may be reused with a new generation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SurfaceId(pub u64);

impl SurfaceId {
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Identifier of a bound `wl_output`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OutputId(pub u64);

/// Identifier of an xdg popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PopupId(pub u64);

/// Target of keyboard/pointer focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FocusTarget {
    Surface(SurfaceId),
    Popup(PopupId),
}

/// Key/button press state mirroring `wl_keyboard.key` state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyState {
    Released,
    Pressed,
}

impl KeyState {
    pub const fn from_u32(value: u32) -> Self {
        if value == 1 {
            KeyState::Pressed
        } else {
            KeyState::Released
        }
    }
}

/// Last key event seen by the state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: u32,
    pub state: KeyState,
    pub time: u32,
    pub serial: u32,
}

/// Global advertised by `wl_registry`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalInfo {
    pub name: u32,
    pub interface: String,
    pub version: u32,
}

/// State of a `wl_output`.
#[derive(Debug, Clone, PartialEq)]
pub struct OutputInfo {
    pub id: OutputId,
    pub name: Option<String>,
    pub description: Option<String>,
    pub make: String,
    pub model: String,
    pub transform: u32,
    pub scale: i32,
    /// Synthetic/output-reported fractional scale in 1/120 units.
    pub fractional_scale: Option<u32>,
    /// Logical layout position on the compositor canvas.
    pub position: (i32, i32),
    /// Physical size in millimetres, when advertised.
    pub physical_size: Option<(i32, i32)>,
    pub mode: Option<(i32, i32)>,
    pub refresh_mhz: Option<i32>,
    pub done: bool,
}

impl OutputInfo {
    fn new(id: OutputId) -> Self {
        Self {
            id,
            name: None,
            description: None,
            make: String::new(),
            model: String::new(),
            transform: 0,
            scale: 1,
            fractional_scale: None,
            position: (0, 0),
            physical_size: None,
            mode: None,
            refresh_mhz: None,
            done: false,
        }
    }

    /// Physical mode size in pixels (before transform/scale).
    pub fn physical_size(&self) -> Option<(u32, u32)> {
        let (w, h) = self.mode?;
        if w <= 0 || h <= 0 {
            None
        } else {
            Some((w as u32, h as u32))
        }
    }

    /// Effective scale factor, preferring a fractional-scale numerator.
    pub fn effective_scale(&self) -> f32 {
        if let Some(numerator) = self.fractional_scale {
            if numerator > 0 {
                return numerator as f32 / 120.0;
            }
        }
        self.scale.max(1) as f32
    }

    /// True for 90/270/flipped rotations where width and height swap.
    pub fn swaps_axes(&self) -> bool {
        matches!(self.transform, 1 | 3 | 5 | 7)
    }

    /// Logical mode size in surface-local pixels, accounting for rotation and
    /// integer/fractional scale.
    pub fn logical_size(&self) -> Option<(u32, u32)> {
        let (w, h) = self.mode?;
        if w <= 0 || h <= 0 {
            return None;
        }
        let (w, h) = if self.swaps_axes() {
            (h as f64, w as f64)
        } else {
            (w as f64, h as f64)
        };
        let scale = self.effective_scale().max(0.01) as f64;
        Some((
            (w / scale).round().max(1.0) as u32,
            (h / scale).round().max(1.0) as u32,
        ))
    }
}

/// Lifecycle phase of a shell surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SurfacePhase {
    /// Role created and initial buffer-less commit sent, waiting for the
    /// compositor configure event.
    PendingInitialConfigure,
    /// Configured and mapped; buffer callbacks are flowing.
    Mapped,
    /// Spec changed in place; waiting for the next configure event.
    Reloading,
    /// Compositor sent `closed` (or the shell closed it); role destroyed.
    Closed,
    /// Client destroyed the surface explicitly.
    Destroyed,
}

/// State of one layer/utility surface slot.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceState {
    pub id: SurfaceId,
    pub generation: u32,
    pub key: SurfaceKey,
    pub spec: WindowSpec,
    pub resolved: ResolvedSpec,
    pub kind: SurfaceKind,
    pub phase: SurfacePhase,
    pub mapped: bool,
    pub last_serial: Option<u32>,
    pub logical_size: (u32, u32),
    pub scale: ScaleState,
    pub input_region: InputRegion,
    pub pending_frame: bool,
    /// Content changed since the last presented frame callback.
    pub dirty: bool,
    pub focused: bool,
    pub bound_output: Option<OutputId>,
    pub frames_presented: u64,
    pub reloads: u32,
    pub pending_xdg_size: Option<(i32, i32)>,
}

impl SurfaceState {
    /// Snapshot of derived scale values.
    pub fn scale_snapshot(&self) -> ScaleSnapshot {
        self.scale.snapshot()
    }
}

/// Phase of an xdg popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PopupPhase {
    PendingConfigure,
    Mapped,
    Closed,
}

/// Configuration for an xdg popup attached to a parent surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupSpec {
    pub parent: SurfaceId,
    pub width: u32,
    pub height: u32,
    /// Legacy anchor offset relative to the parent, used by callers that only
    /// provide a plain position.
    pub position: (i32, i32),
    /// Request an xdg_popup grab (menus) after mapping.
    pub grab: bool,
    /// Whether the popup accepts keyboard focus.
    pub focusable: bool,
    /// Anchor rectangle in parent-local coordinates `(x, y, width, height)`.
    pub anchor_rect: (i32, i32, u32, u32),
    /// Anchor point on `anchor_rect`.
    pub anchor: Anchor,
    /// Preferred growth direction.
    pub gravity: Gravity,
    /// Additional offset added to the resolved geometry.
    pub offset: (i32, i32),
    /// Constraint adjustment policy (slide/flip/resize).
    pub constraint_adjustment: ConstraintAdjustment,
    /// Reactive popups are repositioned by the compositor on parent resize.
    pub reactive: bool,
}

impl PopupSpec {
    pub fn new(parent: SurfaceId, width: u32, height: u32) -> Self {
        Self {
            parent,
            width,
            height,
            position: (0, 0),
            grab: false,
            focusable: true,
            anchor_rect: (0, 0, 0, 0),
            anchor: Anchor::None,
            gravity: Gravity::None,
            offset: (0, 0),
            constraint_adjustment: ConstraintAdjustment::DEFAULT,
            reactive: false,
        }
    }

    pub fn with_anchor_rect(mut self, x: i32, y: i32, width: u32, height: u32) -> Self {
        self.anchor_rect = (x, y, width, height);
        self
    }

    pub fn with_anchor(mut self, anchor: Anchor) -> Self {
        self.anchor = anchor;
        self
    }

    pub fn with_gravity(mut self, gravity: Gravity) -> Self {
        self.gravity = gravity;
        self
    }

    pub fn with_offset(mut self, x: i32, y: i32) -> Self {
        self.offset = (x, y);
        self
    }

    pub fn with_constraint_adjustment(mut self, adjustment: ConstraintAdjustment) -> Self {
        self.constraint_adjustment = adjustment;
        self
    }

    pub fn with_reactive(mut self, reactive: bool) -> Self {
        self.reactive = reactive;
        self
    }

    pub fn with_focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }

    pub fn with_grab(mut self, grab: bool) -> Self {
        self.grab = grab;
        self
    }

    /// Build the wire-level positioner description for this popup.
    pub fn positioner(&self) -> Positioner {
        Positioner {
            size: (self.width, self.height),
            anchor_rect: self.anchor_rect,
            anchor: self.anchor,
            gravity: self.gravity,
            offset: self.offset,
            constraint_adjustment: self.constraint_adjustment,
            reactive: self.reactive,
            parent_size: None,
            parent_configure: None,
        }
    }

    /// Solve the popup geometry against `bounds` using the positioner rules.
    pub fn resolve_geometry(&self, bounds: PopupRect) -> ConstraintSolution {
        self.positioner().resolve(bounds)
    }
}

/// State of an xdg popup.
#[derive(Debug, Clone, PartialEq)]
pub struct PopupState {
    pub id: PopupId,
    pub parent: SurfaceId,
    pub spec: PopupSpec,
    pub phase: PopupPhase,
    pub geometry: Option<(i32, i32, u32, u32)>,
    pub focused: bool,
    pub grabbed: bool,
    /// Latest positioner used for creation or repositioning.
    pub positioner: Positioner,
    /// Last locally solved constraint solution, if resolved.
    pub constraint_solution: Option<ConstraintSolution>,
    /// Reposition token awaiting `xdg_popup.repositioned`.
    pub pending_reposition: Option<u32>,
    /// Most recently acknowledged reposition token.
    pub last_reposition_token: Option<u32>,
    pub reposition_count: u64,
}

/// Input event queued by the compositor state for host routing into QML.
///
/// Unlike [`Action`]s (which the live client consumes to drive protocol
/// objects), these are drained by the shell host/frontend and dispatched to the
/// QML scene of the focused surface.
#[derive(Debug, Clone, PartialEq)]
pub enum CompositorInputEvent {
    Key {
        target: Option<FocusTarget>,
        keycode: u32,
        state: KeyState,
        output: Option<KeyOutput>,
        modifiers: XkbModifiers,
    },
    PointerFrame {
        frame: PointerFrame,
        modifiers: XkbModifiers,
    },
    TouchFrame(TouchFrame),
    PointerCancel,
}

/// Events that can be injected into [`CompositorState`].
#[derive(Debug, Clone, PartialEq)]
pub enum CompositorEvent {
    GlobalAdded {
        name: u32,
        interface: String,
        version: u32,
    },
    GlobalRemoved {
        name: u32,
    },
    OutputAdded {
        output: OutputId,
    },
    OutputName {
        output: OutputId,
        name: String,
    },
    OutputDescription {
        output: OutputId,
        description: String,
    },
    OutputGeometry {
        output: OutputId,
        make: String,
        model: String,
        transform: u32,
    },
    OutputPosition {
        output: OutputId,
        x: i32,
        y: i32,
    },
    OutputPhysicalSize {
        output: OutputId,
        width: i32,
        height: i32,
    },
    OutputMode {
        output: OutputId,
        width: i32,
        height: i32,
    },
    OutputScale {
        output: OutputId,
        factor: i32,
    },
    OutputFractionalScale {
        output: OutputId,
        numerator: u32,
    },
    OutputRefresh {
        output: OutputId,
        refresh_mhz: i32,
    },
    OutputDone {
        output: OutputId,
    },
    OutputRemoved {
        output: OutputId,
    },
    LayerConfigure {
        surface: SurfaceId,
        serial: u32,
        width: u32,
        height: u32,
    },
    LayerClosed {
        surface: SurfaceId,
    },
    XdgToplevelConfigure {
        surface: SurfaceId,
        width: i32,
        height: i32,
    },
    XdgSurfaceConfigure {
        surface: SurfaceId,
        serial: u32,
    },
    XdgToplevelClose {
        surface: SurfaceId,
    },
    FractionalScalePreferred {
        surface: SurfaceId,
        numerator: u32,
    },
    PreferredBufferScale {
        surface: SurfaceId,
        factor: i32,
    },
    FrameDone {
        surface: SurfaceId,
    },
    KeyboardEnter {
        target: FocusTarget,
    },
    KeyboardLeave {
        target: FocusTarget,
    },
    Key {
        key: u32,
        state: KeyState,
        time: u32,
        serial: u32,
    },
    PointerEnter {
        target: FocusTarget,
        x: f64,
        y: f64,
    },
    PointerLeave {
        target: FocusTarget,
    },
    PointerMotion {
        x: f64,
        y: f64,
    },
    PointerButton {
        button: u32,
        state: KeyState,
        time: u32,
        serial: u32,
    },
    PopupConfigure {
        popup: PopupId,
        serial: u32,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    PopupDone {
        popup: PopupId,
    },
    KeyboardKeymap {
        keymap: String,
    },
    KeyboardModifiers {
        serial: u32,
        depressed: u32,
        latched: u32,
        locked: u32,
        group: u32,
    },
    PointerAxis {
        time: u32,
        axis: crate::pointer::PointerAxis,
        value: f64,
        source: crate::pointer::AxisSource,
        discrete: Option<i32>,
    },
    PointerAxisStop {
        time: u32,
        axis: crate::pointer::PointerAxis,
    },
    PointerFrame,
    PointerCancel,
    Touch(TouchEvent),
    Gesture(GestureEvent),
    TextInput(TextInputEvent),
    InputMethod(InputMethodEvent),
    Clipboard(ClipboardEvent),
    PopupRepositioned {
        popup: PopupId,
        token: u32,
    },
}

/// Side effects produced by [`CompositorState`] for the real client.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Create the role objects and perform the initial buffer-less commit.
    CreateSurface {
        surface: SurfaceId,
        generation: u32,
        config: ResolvedSpec,
        kind: SurfaceKind,
        recycled: bool,
    },
    /// Destroy the role and `wl_surface` objects for a slot generation.
    DestroySurface {
        surface: SurfaceId,
        generation: u32,
    },
    /// Apply updated double-buffered layer-shell properties.
    ApplySpec {
        surface: SurfaceId,
        config: ResolvedSpec,
    },
    AckConfigure {
        surface: SurfaceId,
        serial: u32,
    },
    AckXdgConfigure {
        surface: SurfaceId,
        serial: u32,
    },
    /// Allocate/attach a buffer (shm fallback) with the given physical size.
    AttachBuffer {
        surface: SurfaceId,
        size: (u32, u32),
    },
    CommitSurface {
        surface: SurfaceId,
    },
    RequestFrame {
        surface: SurfaceId,
    },
    FrameReady {
        surface: SurfaceId,
        logical_size: (u32, u32),
        buffer_size: (u32, u32),
        scale: f32,
        fractional: bool,
    },
    UpdateScale {
        surface: SurfaceId,
        scale: ScaleState,
    },
    SetInputRegion {
        surface: SurfaceId,
        region: InputRegion,
    },
    CreatePopup {
        popup: PopupId,
        parent: SurfaceId,
        spec: PopupSpec,
    },
    DestroyPopup {
        popup: PopupId,
    },
    AckPopupConfigure {
        popup: PopupId,
        serial: u32,
    },
    CommitPopup {
        popup: PopupId,
    },
    GrabPopup {
        popup: PopupId,
    },
    PointerFrame(PointerFrame),
    TouchFrame(TouchFrame),
    TextInputRequest(TextInputRequest),
    TextInputEdit(AppliedTextEdit),
    InputMethodRequest(InputMethodRequest),
    ClipboardRequest(ClipboardRequest),
    ClipboardSelectionChanged {
        selection: SelectionKind,
        owner: SelectionOwner,
    },
    RepositionPopup {
        popup: PopupId,
        token: u32,
        positioner: Positioner,
    },
    PopupRepositioned {
        popup: PopupId,
        token: u32,
    },
}

/// Errors from state-machine operations.
#[derive(Debug, Clone, PartialEq)]
pub enum StateError {
    UnknownSurface(SurfaceId),
    UnknownPopup(PopupId),
    UnknownOutput(OutputId),
    SurfaceDestroyed(SurfaceId),
    PopupRequiresParent,
    PopupParentNotActive(SurfaceId),
    PopupNotMapped(PopupId),
    Spec(SpecError),
}

impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StateError::UnknownSurface(id) => write!(f, "unknown surface {}", id.0),
            StateError::UnknownPopup(id) => write!(f, "unknown popup {}", id.0),
            StateError::UnknownOutput(id) => write!(f, "unknown output {}", id.0),
            StateError::SurfaceDestroyed(id) => write!(f, "surface {} was destroyed", id.0),
            StateError::PopupRequiresParent => {
                write!(f, "popup surfaces require a parent via create_popup")
            }
            StateError::PopupParentNotActive(id) => {
                write!(f, "popup parent surface {} is not active", id.0)
            }
            StateError::PopupNotMapped(id) => {
                write!(f, "popup {} is not mapped", id.0)
            }
            StateError::Spec(err) => write!(f, "invalid window spec: {err}"),
        }
    }
}

impl std::error::Error for StateError {}

impl From<SpecError> for StateError {
    fn from(value: SpecError) -> Self {
        StateError::Spec(value)
    }
}

/// Configuration of the pure state machine.
#[derive(Debug, Clone, PartialEq)]
pub struct StateConfig {
    /// Recreate a surface automatically when the compositor closes it.
    pub recreate_on_close: bool,
    /// Maximum number of idle pooled slots.
    pub pool_max_free: usize,
    /// Commit CPU shm placeholder buffers on configure/scale changes. Disable
    /// for GPU renderers: Vulkan/EGL swapchains own the surface buffers and
    /// explicit-sync protocols reject app-side shm commits.
    pub shm_fallback: bool,
}

impl Default for StateConfig {
    fn default() -> Self {
        Self {
            recreate_on_close: true,
            pool_max_free: 8,
            shm_fallback: true,
        }
    }
}

/// Pure shell state machine.
#[derive(Debug, Clone)]
pub struct CompositorState {
    config: StateConfig,
    pool: SurfacePool,
    next_popup_id: u64,
    next_reposition_token: u32,
    surfaces: BTreeMap<SurfaceId, SurfaceState>,
    popups: BTreeMap<PopupId, PopupState>,
    outputs: BTreeMap<OutputId, OutputInfo>,
    globals: BTreeMap<u32, GlobalInfo>,
    keyboard_focus: Option<FocusTarget>,
    pointer_focus: Option<FocusTarget>,
    last_key: Option<KeyEvent>,
    pointer_position: (f64, f64),
    actions: Vec<Action>,
    xkb: XkbState,
    pointer: PointerState,
    touch: TouchState,
    gestures: GestureState,
    text_input: TextInputState,
    input_method: InputMethodState,
    clipboard: ClipboardState,
    input_router: InputRouter,
    last_key_output: Option<KeyOutput>,
    last_pointer_frame: Option<PointerFrame>,
    last_touch_frame: Option<TouchFrame>,
    last_text_input_edit: Option<AppliedTextEdit>,
    input_events: Vec<CompositorInputEvent>,
}

impl Default for CompositorState {
    fn default() -> Self {
        Self::new(StateConfig::default())
    }
}

impl CompositorState {
    /// Create a state machine with the given configuration.
    pub fn new(config: StateConfig) -> Self {
        let pool = SurfacePool::new(config.pool_max_free);
        Self {
            config,
            pool,
            next_popup_id: 1,
            next_reposition_token: 1,
            surfaces: BTreeMap::new(),
            popups: BTreeMap::new(),
            outputs: BTreeMap::new(),
            globals: BTreeMap::new(),
            keyboard_focus: None,
            pointer_focus: None,
            last_key: None,
            pointer_position: (0.0, 0.0),
            actions: Vec::new(),
            xkb: XkbState::new(),
            pointer: PointerState::new(),
            touch: TouchState::new(),
            gestures: GestureState::new(),
            text_input: TextInputState::new(),
            input_method: InputMethodState::new(),
            clipboard: ClipboardState::new(),
            input_router: InputRouter::new(),
            last_key_output: None,
            last_pointer_frame: None,
            last_touch_frame: None,
            last_text_input_edit: None,
            input_events: Vec::new(),
        }
    }

    pub fn config(&self) -> &StateConfig {
        &self.config
    }

    /// Pending side effects since the last [`take_actions`](Self::take_actions).
    pub fn actions(&self) -> &[Action] {
        &self.actions
    }

    /// Drain pending side effects.
    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    /// Input events queued for QML host routing since the last drain.
    pub fn pending_input_events(&self) -> &[CompositorInputEvent] {
        &self.input_events
    }

    /// Drain queued input events for host routing into the QML tree.
    pub fn take_input_events(&mut self) -> Vec<CompositorInputEvent> {
        std::mem::take(&mut self.input_events)
    }

    pub fn pool(&self) -> &SurfacePool {
        &self.pool
    }

    pub fn surface(&self, id: SurfaceId) -> Option<&SurfaceState> {
        self.surfaces.get(&id)
    }

    /// Iterate over all known surfaces (including closed/destroyed records).
    pub fn surfaces(&self) -> impl Iterator<Item = &SurfaceState> {
        self.surfaces.values()
    }

    /// Iterate over surfaces that are not closed or destroyed.
    pub fn active_surfaces(&self) -> impl Iterator<Item = &SurfaceState> {
        self.surfaces
            .values()
            .filter(|s| !matches!(s.phase, SurfacePhase::Closed | SurfacePhase::Destroyed))
    }

    pub fn popup(&self, id: PopupId) -> Option<&PopupState> {
        self.popups.get(&id)
    }

    pub fn popups(&self) -> impl Iterator<Item = &PopupState> {
        self.popups.values()
    }

    pub fn output(&self, id: OutputId) -> Option<&OutputInfo> {
        self.outputs.get(&id)
    }

    pub fn outputs(&self) -> impl Iterator<Item = &OutputInfo> {
        self.outputs.values()
    }

    pub fn output_by_name(&self, name: &str) -> Option<OutputId> {
        self.outputs
            .values()
            .find(|out| out.name.as_deref() == Some(name))
            .map(|out| out.id)
    }

    pub fn globals(&self) -> impl Iterator<Item = &GlobalInfo> {
        self.globals.values()
    }

    pub fn keyboard_focus(&self) -> Option<FocusTarget> {
        self.keyboard_focus
    }

    pub fn pointer_focus(&self) -> Option<FocusTarget> {
        self.pointer_focus
    }

    pub fn focused_popup(&self) -> Option<PopupId> {
        match self.keyboard_focus {
            Some(FocusTarget::Popup(id)) => Some(id),
            _ => match self.pointer_focus {
                Some(FocusTarget::Popup(id)) if self.popup_focused(id) => Some(id),
                _ => None,
            },
        }
    }

    fn popup_focused(&self, id: PopupId) -> bool {
        self.popups.get(&id).is_some_and(|p| p.focused)
    }

    pub fn last_key(&self) -> Option<KeyEvent> {
        self.last_key
    }

    pub fn pointer_position(&self) -> (f64, f64) {
        self.pointer_position
    }

    pub fn xkb(&self) -> &XkbState {
        &self.xkb
    }

    pub fn xkb_mut(&mut self) -> &mut XkbState {
        &mut self.xkb
    }

    pub fn last_key_output(&self) -> Option<&KeyOutput> {
        self.last_key_output.as_ref()
    }

    pub fn set_keymap_text(&mut self, text: &str) -> Result<(), XkbError> {
        self.xkb.set_keymap_text(text)
    }

    pub fn pointer(&self) -> &PointerState {
        &self.pointer
    }

    pub fn pointer_mut(&mut self) -> &mut PointerState {
        &mut self.pointer
    }

    pub fn last_pointer_frame(&self) -> Option<&PointerFrame> {
        self.last_pointer_frame.as_ref()
    }

    pub fn touch(&self) -> &TouchState {
        &self.touch
    }

    pub fn touch_mut(&mut self) -> &mut TouchState {
        &mut self.touch
    }

    pub fn last_touch_frame(&self) -> Option<&TouchFrame> {
        self.last_touch_frame.as_ref()
    }

    pub fn gestures(&self) -> &GestureState {
        &self.gestures
    }

    pub fn gestures_mut(&mut self) -> &mut GestureState {
        &mut self.gestures
    }

    pub fn text_input(&self) -> &TextInputState {
        &self.text_input
    }

    pub fn text_input_mut(&mut self) -> &mut TextInputState {
        &mut self.text_input
    }

    pub fn input_method(&self) -> &InputMethodState {
        &self.input_method
    }

    pub fn input_method_mut(&mut self) -> &mut InputMethodState {
        &mut self.input_method
    }

    pub fn last_text_input_edit(&self) -> Option<&AppliedTextEdit> {
        self.last_text_input_edit.as_ref()
    }

    pub fn clipboard(&self) -> &ClipboardState {
        &self.clipboard
    }

    pub fn clipboard_mut(&mut self) -> &mut ClipboardState {
        &mut self.clipboard
    }

    pub fn input_router(&self) -> &InputRouter {
        &self.input_router
    }

    /// Topmost surface whose input region contains the point.
    pub fn hit_test_input(&self, x: f64, y: f64) -> Option<FocusTarget> {
        self.input_router.hit_test(x, y)
    }

    /// Enable text input for a surface and emit protocol request actions.
    pub fn enable_text_input(&mut self, surface: SurfaceId) {
        self.text_input.enable(surface);
        self.drain_text_input_requests();
    }

    /// Disable text input and emit protocol request actions.
    pub fn disable_text_input(&mut self) {
        self.text_input.disable();
        self.drain_text_input_requests();
    }

    /// Copy text to the clipboard and emit protocol offer actions.
    pub fn copy_to_clipboard(
        &mut self,
        text: impl Into<String>,
        now_ms: u64,
    ) -> Result<(), ClipboardError> {
        self.clipboard.copy_text(text, now_ms)?;
        self.drain_clipboard_requests();
        Ok(())
    }

    /// Claim the primary selection and emit protocol offer actions.
    pub fn set_primary_selection(
        &mut self,
        text: impl Into<String>,
        now_ms: u64,
    ) -> Result<(), ClipboardError> {
        self.clipboard.set_primary_text(text, now_ms)?;
        self.drain_clipboard_requests();
        Ok(())
    }

    pub fn clear_clipboard_selection(&mut self, selection: SelectionKind) {
        self.clipboard.clear_selection(selection);
        self.drain_clipboard_requests();
    }

    /// Emit pending text-input requests as actions (call after mutating the
    /// `text_input_mut()` state directly).
    pub fn drain_text_input_requests(&mut self) {
        for request in self.text_input.take_requests() {
            self.actions.push(Action::TextInputRequest(request));
        }
    }

    /// Emit pending input-method requests as actions.
    pub fn drain_input_method_requests(&mut self) {
        for request in self.input_method.take_requests() {
            self.actions.push(Action::InputMethodRequest(request));
        }
    }

    /// Emit pending clipboard requests as actions.
    pub fn drain_clipboard_requests(&mut self) {
        for request in self.clipboard.take_requests() {
            self.actions.push(Action::ClipboardRequest(request));
        }
    }

    /// Set the cursor rectangle for the active text input and emit requests.
    pub fn set_text_input_cursor_rectangle(&mut self, rect: Rect) {
        self.text_input.set_cursor_rectangle(rect);
        self.drain_text_input_requests();
    }

    /// Commit pending text-input state and emit requests.
    pub fn commit_text_input(&mut self) {
        self.text_input.commit();
        self.drain_text_input_requests();
    }

    /// Allocate a fresh [`OutputId`] for a newly bound `wl_output`.
    pub fn new_output_id(&self) -> OutputId {
        let next = self
            .outputs
            .keys()
            .map(|id| id.0)
            .max()
            .unwrap_or(0)
            + 1;
        OutputId(next)
    }

    /// Allocate a fresh [`PopupId`].
    pub fn new_popup_id(&self) -> PopupId {
        PopupId(self.next_popup_id)
    }

    /// Create a layer-shell or xdg-toplevel surface from a [`WindowSpec`].
    pub fn create_surface(&mut self, spec: WindowSpec) -> Result<SurfaceId, StateError> {
        if matches!(spec.kind(), SurfaceKind::Popup) {
            return Err(StateError::PopupRequiresParent);
        }
        let resolved = spec.resolve()?;
        Ok(self.create_surface_resolved(spec, resolved))
    }

    fn create_surface_resolved(&mut self, spec: WindowSpec, resolved: ResolvedSpec) -> SurfaceId {
        let key = spec.pool_key();
        let acquired = self.pool.acquire(key.clone());
        let kind = spec.kind();
        let bound_output = self.output_by_name_opt(resolved.output.as_deref());
        let mut scale = ScaleState::new(resolved.scale);
        if let Some(output) = bound_output.and_then(|id| self.outputs.get(&id)) {
            scale.set_output_scale(output.scale);
        }
        let class = NamespaceClass::from_namespace(&spec.namespace);
        let input_region = if class.click_through_by_default() {
            InputRegion::Empty
        } else {
            InputRegion::Full
        };
        let record = SurfaceState {
            id: acquired.id,
            generation: acquired.generation,
            key,
            spec,
            resolved: resolved.clone(),
            kind,
            phase: SurfacePhase::PendingInitialConfigure,
            mapped: false,
            last_serial: None,
            logical_size: (0, 0),
            scale,
            input_region: input_region.clone(),
            pending_frame: false,
            dirty: true,
            focused: false,
            bound_output,
            frames_presented: 0,
            reloads: 0,
            pending_xdg_size: None,
        };
        self.surfaces.insert(acquired.id, record);
        self.input_router.set_region(
            FocusTarget::Surface(acquired.id),
            input_region.clone(),
        );
        self.actions.push(Action::CreateSurface {
            surface: acquired.id,
            generation: acquired.generation,
            config: resolved,
            kind,
            recycled: acquired.reused,
        });
        self.actions.push(Action::SetInputRegion {
            surface: acquired.id,
            region: input_region,
        });
        self.actions.push(Action::CommitSurface {
            surface: acquired.id,
        });
        acquired.id
    }

    fn output_by_name_opt(&self, name: Option<&str>) -> Option<OutputId> {
        let name = name?;
        self.outputs
            .values()
            .find(|out| out.name.as_deref() == Some(name))
            .map(|out| out.id)
    }

    /// Reload a surface with a new spec.
    ///
    /// Active surfaces apply the new double-buffered properties and wait for a
    /// fresh configure; closed surfaces are recreated.  A role change
    /// (layer-shell <-> xdg toplevel) destroys and recreates the surface.
    pub fn reload_surface(
        &mut self,
        id: SurfaceId,
        spec: WindowSpec,
    ) -> Result<(), StateError> {
        let existing = self
            .surfaces
            .get(&id)
            .cloned()
            .ok_or(StateError::UnknownSurface(id))?;
        if existing.phase == SurfacePhase::Destroyed {
            return Err(StateError::SurfaceDestroyed(id));
        }
        let resolved = spec.resolve()?;
        if matches!(spec.kind(), SurfaceKind::Popup) {
            return Err(StateError::PopupRequiresParent);
        }
        if existing.phase == SurfacePhase::Closed {
            // Recreate the role; the pool may hand the same id back.
            self.create_surface_resolved(spec, resolved);
            return Ok(());
        }
        let new_bound_output = self.output_by_name_opt(resolved.output.as_deref());
        let output_changed = existing.bound_output != new_bound_output;
        if existing.kind != spec.kind() || output_changed {
            // Role or output changes cannot be applied in place on
            // layer-shell; destroy the role and recreate it.
            self.destroy_role(&existing);
            self.create_surface_resolved(spec, resolved);
            return Ok(());
        }

        let new_key = spec.pool_key();
        let record = self
            .surfaces
            .get_mut(&id)
            .ok_or(StateError::UnknownSurface(id))?;
        record.spec = spec;
        record.resolved = resolved.clone();
        record.key = new_key.clone();
        self.pool.rekey(id, new_key);
        record.reloads += 1;
        record.phase = SurfacePhase::Reloading;
        record.dirty = true;
        record.bound_output = new_bound_output;
        record.scale.base_scale = resolved.scale;
        if let Some(output) = new_bound_output.and_then(|oid| self.outputs.get(&oid)) {
            record.scale.set_output_scale(output.scale);
        }
        let class = NamespaceClass::from_namespace(&resolved.namespace);
        let new_region = if class.click_through_by_default() {
            InputRegion::Empty
        } else {
            InputRegion::Full
        };
        let region_changed = record.input_region != new_region;
        if region_changed {
            record.input_region = new_region.clone();
            self.input_router
                .set_region(FocusTarget::Surface(id), new_region.clone());
        }
        let scale = record.scale;
        self.actions.push(Action::ApplySpec {
            surface: id,
            config: resolved,
        });
        self.actions.push(Action::UpdateScale { surface: id, scale });
        if region_changed {
            self.actions.push(Action::SetInputRegion {
                surface: id,
                region: new_region,
            });
        }
        self.actions.push(Action::CommitSurface { surface: id });
        Ok(())
    }

    /// Explicitly close/destroy a surface (client side).
    pub fn close_surface(&mut self, id: SurfaceId) -> Result<(), StateError> {
        let record = self
            .surfaces
            .get(&id)
            .cloned()
            .ok_or(StateError::UnknownSurface(id))?;
        if matches!(record.phase, SurfacePhase::Closed | SurfacePhase::Destroyed) {
            return Ok(());
        }
        self.destroy_popups_for_parent(id);
        self.destroy_role(&record);
        if let Some(record) = self.surfaces.get_mut(&id) {
            record.phase = SurfacePhase::Destroyed;
            record.mapped = false;
            record.focused = false;
            record.pending_frame = false;
        }
        Ok(())
    }

    fn destroy_role(&mut self, record: &SurfaceState) {
        self.input_router.remove(FocusTarget::Surface(record.id));
        self.actions.push(Action::DestroySurface {
            surface: record.id,
            generation: record.generation,
        });
        self.pool.release(record.id);
    }

    fn handle_closed(&mut self, id: SurfaceId) -> Result<(), StateError> {
        let record = self
            .surfaces
            .get(&id)
            .cloned()
            .ok_or(StateError::UnknownSurface(id))?;
        if matches!(record.phase, SurfacePhase::Closed | SurfacePhase::Destroyed) {
            return Ok(());
        }
        self.destroy_popups_for_parent(id);
        self.clear_focus_for(FocusTarget::Surface(id));
        self.destroy_role(&record);
        let spec = record.spec.clone();
        if let Some(record) = self.surfaces.get_mut(&id) {
            record.phase = SurfacePhase::Closed;
            record.mapped = false;
            record.focused = false;
            record.pending_frame = false;
        }
        if self.config.recreate_on_close {
            let resolved = spec.resolve()?;
            self.create_surface_resolved(spec, resolved);
        }
        Ok(())
    }

    /// Update the input region (mask) of a surface.
    pub fn set_input_region(
        &mut self,
        id: SurfaceId,
        region: InputRegion,
    ) -> Result<(), StateError> {
        let record = self
            .surfaces
            .get_mut(&id)
            .ok_or(StateError::UnknownSurface(id))?;
        if matches!(record.phase, SurfacePhase::Closed | SurfacePhase::Destroyed) {
            return Err(StateError::SurfaceDestroyed(id));
        }
        record.input_region = region.clone();
        self.input_router
            .set_region(FocusTarget::Surface(id), region.clone());
        record.dirty = true;
        self.actions.push(Action::SetInputRegion {
            surface: id,
            region,
        });
        self.actions.push(Action::CommitSurface { surface: id });
        Ok(())
    }

    /// Mark a surface's content dirty and schedule a frame callback.
    ///
    /// Returns `true` when a new frame callback was requested.
    pub fn mark_dirty(&mut self, surface: SurfaceId) -> Result<bool, StateError> {
        let Some(record) = self.surfaces.get_mut(&surface) else {
            return Err(StateError::UnknownSurface(surface));
        };
        if matches!(record.phase, SurfacePhase::Closed | SurfacePhase::Destroyed) {
            return Err(StateError::SurfaceDestroyed(surface));
        }
        record.dirty = true;
        self.request_frame(surface)
    }

    /// Request an xdg popup reposition with a fresh token.
    pub fn reposition_popup(
        &mut self,
        popup: PopupId,
        positioner: Positioner,
    ) -> Result<u32, StateError> {
        let record = self
            .popups
            .get_mut(&popup)
            .ok_or(StateError::UnknownPopup(popup))?;
        if record.phase == PopupPhase::Closed {
            return Err(StateError::PopupNotMapped(popup));
        }
        if record.phase != PopupPhase::Mapped {
            return Err(StateError::PopupNotMapped(popup));
        }
        let token = self.next_reposition_token;
        self.next_reposition_token = self.next_reposition_token.wrapping_add(1).max(1);
        record.positioner = positioner.clone();
        record.pending_reposition = Some(token);
        record.spec.width = positioner.size.0;
        record.spec.height = positioner.size.1;
        record.spec.anchor_rect = positioner.anchor_rect;
        record.spec.anchor = positioner.anchor;
        record.spec.gravity = positioner.gravity;
        record.spec.offset = positioner.offset;
        record.spec.constraint_adjustment = positioner.constraint_adjustment;
        record.spec.reactive = positioner.reactive;
        self.actions.push(Action::RepositionPopup {
            popup,
            token,
            positioner,
        });
        Ok(token)
    }

    /// Permanently destroy the pool slot of a closed/destroyed surface.
    pub fn discard_surface(&mut self, id: SurfaceId) -> bool {
        self.input_router.remove(FocusTarget::Surface(id));
        self.surfaces.remove(&id);
        self.popups.retain(|_, popup| popup.parent != id);
        self.pool.discard(id)
    }

    /// Create an xdg popup attached to a parent surface.
    pub fn create_popup(&mut self, spec: PopupSpec) -> Result<PopupId, StateError> {
        let parent = self
            .surfaces
            .get(&spec.parent)
            .ok_or(StateError::UnknownSurface(spec.parent))?;
        if matches!(parent.phase, SurfacePhase::Closed | SurfacePhase::Destroyed) {
            return Err(StateError::PopupParentNotActive(spec.parent));
        }
        let id = self.new_popup_id();
        self.next_popup_id += 1;
        let popup = PopupState {
            id,
            parent: spec.parent,
            spec: spec.clone(),
            phase: PopupPhase::PendingConfigure,
            geometry: None,
            focused: false,
            grabbed: false,
            positioner: spec.positioner(),
            constraint_solution: None,
            pending_reposition: None,
            last_reposition_token: None,
            reposition_count: 0,
        };
        self.popups.insert(id, popup);
        self.actions.push(Action::CreatePopup {
            popup: id,
            parent: spec.parent,
            spec,
        });
        Ok(id)
    }

    /// Close a popup explicitly (or on Escape / parent close).
    pub fn close_popup(&mut self, id: PopupId) -> Result<(), StateError> {
        let popup = self
            .popups
            .get(&id)
            .ok_or(StateError::UnknownPopup(id))?
            .clone();
        if popup.phase == PopupPhase::Closed {
            return Ok(());
        }
        self.clear_focus_for(FocusTarget::Popup(id));
        if let Some(popup) = self.popups.get_mut(&id) {
            popup.phase = PopupPhase::Closed;
            popup.focused = false;
        }
        self.actions.push(Action::DestroyPopup { popup: id });
        Ok(())
    }

    fn destroy_popups_for_parent(&mut self, parent: SurfaceId) {
        let ids: Vec<PopupId> = self
            .popups
            .values()
            .filter(|p| p.parent == parent && p.phase != PopupPhase::Closed)
            .map(|p| p.id)
            .collect();
        for id in ids {
            let _ = self.close_popup(id);
        }
    }

    fn clear_focus_for(&mut self, target: FocusTarget) {
        if self.keyboard_focus == Some(target) {
            self.keyboard_focus = None;
        }
        if self.pointer_focus == Some(target) {
            self.pointer_focus = None;
        }
        match target {
            FocusTarget::Surface(id) => {
                if let Some(surface) = self.surfaces.get_mut(&id) {
                    surface.focused = false;
                }
            }
            FocusTarget::Popup(id) => {
                if let Some(popup) = self.popups.get_mut(&id) {
                    popup.focused = false;
                }
            }
        }
    }

    fn set_keyboard_focus(&mut self, target: FocusTarget) {
        if let Some(old) = self.keyboard_focus.take() {
            match old {
                FocusTarget::Surface(id) => {
                    if let Some(surface) = self.surfaces.get_mut(&id) {
                        surface.focused = false;
                    }
                }
                FocusTarget::Popup(id) => {
                    if let Some(popup) = self.popups.get_mut(&id) {
                        popup.focused = false;
                    }
                }
            }
        }
        self.keyboard_focus = Some(target);
        match target {
            FocusTarget::Surface(id) => {
                if let Some(surface) = self.surfaces.get_mut(&id) {
                    surface.focused = true;
                }
            }
            FocusTarget::Popup(id) => {
                if let Some(popup) = self.popups.get_mut(&id) {
                    popup.focused = true;
                }
            }
        }
    }

    fn set_pointer_focus(&mut self, target: Option<FocusTarget>) {
        if let Some(old) = self.pointer_focus.take() {
            if let FocusTarget::Popup(id) = old {
                if let Some(popup) = self.popups.get_mut(&id) {
                    popup.focused = false;
                }
            }
        }
        self.pointer_focus = target;
        if let Some(FocusTarget::Popup(id)) = target {
            if let Some(popup) = self.popups.get_mut(&id) {
                if popup.phase != PopupPhase::Closed {
                    popup.focused = true;
                }
            }
        }
    }

    /// Feed a compositor event into the state machine.
    pub fn handle_event(&mut self, event: CompositorEvent) {
        match event {
            CompositorEvent::GlobalAdded {
                name,
                interface,
                version,
            } => {
                self.globals.insert(
                    name,
                    GlobalInfo {
                        name,
                        interface,
                        version,
                    },
                );
            }
            CompositorEvent::GlobalRemoved { name } => {
                self.globals.remove(&name);
            }
            CompositorEvent::OutputAdded { output } => {
                self.outputs
                    .entry(output)
                    .or_insert_with(|| OutputInfo::new(output));
            }
            CompositorEvent::OutputName { output, name } => {
                if let Some(info) = self.outputs.get_mut(&output) {
                    info.name = Some(name.clone());
                }
                // Bind surfaces whose requested output just appeared.
                let to_bind: Vec<SurfaceId> = self
                    .surfaces
                    .values()
                    .filter(|s| {
                        s.bound_output.is_none()
                            && s.spec.output.as_deref() == Some(name.as_str())
                            && !matches!(s.phase, SurfacePhase::Closed | SurfacePhase::Destroyed)
                    })
                    .map(|s| s.id)
                    .collect();
                let scale_factor = self.outputs.get(&output).map(|o| o.scale).unwrap_or(1);
                for id in to_bind {
                    if let Some(surface) = self.surfaces.get_mut(&id) {
                        surface.bound_output = Some(output);
                        surface.scale.set_output_scale(scale_factor);
                        let scale = surface.scale;
                        self.actions.push(Action::UpdateScale { surface: id, scale });
                    }
                }
            }
            CompositorEvent::OutputDescription { output, description } => {
                if let Some(info) = self.outputs.get_mut(&output) {
                    info.description = Some(description);
                }
            }
            CompositorEvent::OutputGeometry {
                output,
                make,
                model,
                transform,
            } => {
                if let Some(info) = self.outputs.get_mut(&output) {
                    info.make = make;
                    info.model = model;
                    info.transform = transform;
                }
            }
            CompositorEvent::OutputPosition { output, x, y } => {
                if let Some(info) = self.outputs.get_mut(&output) {
                    info.position = (x, y);
                }
            }
            CompositorEvent::OutputPhysicalSize {
                output,
                width,
                height,
            } => {
                if let Some(info) = self.outputs.get_mut(&output) {
                    info.physical_size = Some((width, height));
                }
            }
            CompositorEvent::OutputMode {
                output,
                width,
                height,
            } => {
                if let Some(info) = self.outputs.get_mut(&output) {
                    info.mode = Some((width, height));
                }
            }
            CompositorEvent::OutputFractionalScale { output, numerator } => {
                if let Some(info) = self.outputs.get_mut(&output) {
                    info.fractional_scale = if numerator == 0 {
                        None
                    } else {
                        Some(numerator)
                    };
                }
            }
            CompositorEvent::OutputRefresh {
                output,
                refresh_mhz,
            } => {
                if let Some(info) = self.outputs.get_mut(&output) {
                    info.refresh_mhz = Some(refresh_mhz);
                }
            }
            CompositorEvent::OutputScale { output, factor } => {
                if let Some(info) = self.outputs.get_mut(&output) {
                    info.scale = factor.max(1);
                }
                let factor = factor.max(1);
                let affected: Vec<SurfaceId> = self
                    .surfaces
                    .values()
                    .filter(|s| {
                        s.bound_output == Some(output)
                            && !matches!(s.phase, SurfacePhase::Closed | SurfacePhase::Destroyed)
                    })
                    .map(|s| s.id)
                    .collect();
                for id in affected {
                    let snapshot = {
                        let Some(surface) = self.surfaces.get_mut(&id) else {
                            continue;
                        };
                        surface.scale.set_output_scale(factor);
                        (surface.scale, surface.mapped)
                    };
                    let (scale, mapped) = snapshot;
                    self.actions.push(Action::UpdateScale { surface: id, scale });
                    if mapped {
                        if self.config.shm_fallback {
                            self.actions.push(Action::AttachBuffer {
                                surface: id,
                                size: scale.buffer_size(),
                            });
                            self.actions.push(Action::CommitSurface { surface: id });
                        }
                        let _ = self.request_frame(id);
                    }
                }
            }
            CompositorEvent::OutputDone { output } => {
                if let Some(info) = self.outputs.get_mut(&output) {
                    info.done = true;
                }
            }
            CompositorEvent::OutputRemoved { output } => {
                let removed_name = self
                    .outputs
                    .remove(&output)
                    .and_then(|info| info.name);
                let affected: Vec<SurfaceId> = self
                    .surfaces
                    .values()
                    .filter(|s| {
                        s.bound_output == Some(output)
                            || (s.bound_output.is_none()
                                && removed_name.is_some()
                                && s.spec.output.is_some()
                                && s.spec.output == removed_name)
                    })
                    .filter(|s| {
                        !matches!(s.phase, SurfacePhase::Closed | SurfacePhase::Destroyed)
                    })
                    .map(|s| s.id)
                    .collect();
                for id in affected {
                    let Some(record) = self.surfaces.get(&id).cloned() else {
                        continue;
                    };
                    self.destroy_popups_for_parent(id);
                    self.clear_focus_for(FocusTarget::Surface(id));
                    self.destroy_role(&record);
                    let mut spec = record.spec;
                    spec.output = None;
                    let resolved = match spec.resolve() {
                        Ok(resolved) => resolved,
                        Err(_) => continue,
                    };
                    self.create_surface_resolved(spec, resolved);
                }
            }
            CompositorEvent::LayerConfigure {
                surface,
                serial,
                width,
                height,
            } => {
                self.handle_configure(surface, serial, Some((width, height)));
            }
            CompositorEvent::LayerClosed { surface } => {
                let _ = self.handle_closed(surface);
            }
            CompositorEvent::XdgToplevelConfigure {
                surface,
                width,
                height,
            } => {
                if let Some(record) = self.surfaces.get_mut(&surface) {
                    if record.kind == SurfaceKind::Utility
                        && !matches!(record.phase, SurfacePhase::Closed | SurfacePhase::Destroyed)
                    {
                        record.pending_xdg_size = Some((width, height));
                    }
                }
            }
            CompositorEvent::XdgSurfaceConfigure { surface, serial } => {
                self.handle_xdg_configure(surface, serial);
            }
            CompositorEvent::XdgToplevelClose { surface } => {
                let _ = self.handle_closed(surface);
            }
            CompositorEvent::FractionalScalePreferred { surface, numerator } => {
                let Some(record) = self.surfaces.get_mut(&surface) else {
                    return;
                };
                if matches!(record.phase, SurfacePhase::Closed | SurfacePhase::Destroyed) {
                    return;
                }
                record.scale.set_fractional_preferred(numerator);
                record.dirty = true;
                let scale = record.scale;
                let mapped = record.mapped;
                self.actions.push(Action::UpdateScale {
                    surface,
                    scale,
                });
                if mapped {
                    if self.config.shm_fallback {
                        self.actions.push(Action::AttachBuffer {
                            surface,
                            size: scale.buffer_size(),
                        });
                        self.actions.push(Action::CommitSurface { surface });
                    }
                    let _ = self.request_frame(surface);
                }
            }
            CompositorEvent::PreferredBufferScale { surface, factor } => {
                let Some(record) = self.surfaces.get_mut(&surface) else {
                    return;
                };
                if matches!(record.phase, SurfacePhase::Closed | SurfacePhase::Destroyed) {
                    return;
                }
                record.scale.set_preferred_buffer_scale(factor);
                record.dirty = true;
                let scale = record.scale;
                let mapped = record.mapped;
                self.actions.push(Action::UpdateScale {
                    surface,
                    scale,
                });
                if mapped {
                    if self.config.shm_fallback {
                        self.actions.push(Action::AttachBuffer {
                            surface,
                            size: scale.buffer_size(),
                        });
                        self.actions.push(Action::CommitSurface { surface });
                    }
                    let _ = self.request_frame(surface);
                }
            }
            CompositorEvent::FrameDone { surface } => {
                let Some(record) = self.surfaces.get_mut(&surface) else {
                    return;
                };
                if !record.pending_frame {
                    return;
                }
                record.pending_frame = false;
                record.dirty = false;
                record.frames_presented += 1;
                let snapshot = record.scale.snapshot();
                self.actions.push(Action::FrameReady {
                    surface,
                    logical_size: snapshot.logical_size,
                    buffer_size: snapshot.buffer_size,
                    scale: snapshot.effective_scale,
                    fractional: snapshot.fractional,
                });
            }
            CompositorEvent::KeyboardEnter { target } => {
                self.set_keyboard_focus(target);
            }
            CompositorEvent::KeyboardLeave { target } => {
                if self.keyboard_focus == Some(target) {
                    self.keyboard_focus = None;
                }
                match target {
                    FocusTarget::Surface(id) => {
                        if let Some(surface) = self.surfaces.get_mut(&id) {
                            surface.focused = false;
                        }
                    }
                    FocusTarget::Popup(id) => {
                        if let Some(popup) = self.popups.get_mut(&id) {
                            popup.focused = false;
                        }
                    }
                }
            }
            CompositorEvent::Key {
                key,
                state,
                time,
                serial,
            } => {
                let key_event = KeyEvent {
                    key,
                    state,
                    time,
                    serial,
                };
                self.last_key = Some(key_event);
                self.last_key_output = self.xkb.handle_key(key, state);
                let modifiers = self.xkb.modifiers();
                self.input_events.push(CompositorInputEvent::Key {
                    target: self.keyboard_focus,
                    keycode: key,
                    state,
                    output: self.last_key_output.clone(),
                    modifiers,
                });
                // Escape (evdev keycode 1) dismisses a focused popup.
                if state == KeyState::Pressed && key == 1 {
                    if let Some(FocusTarget::Popup(id)) = self.keyboard_focus {
                        let _ = self.close_popup(id);
                    }
                }
            }
            CompositorEvent::PointerEnter { target, x, y } => {
                self.pointer_position = (x, y);
                self.set_pointer_focus(Some(target));
                let _ = self.pointer.handle_event(PointerEvent::Enter { target, x, y });
            }
            CompositorEvent::PointerLeave { target } => {
                if self.pointer_focus == Some(target) {
                    self.set_pointer_focus(None);
                }
                let _ = self.pointer.handle_event(PointerEvent::Leave { target });
            }
            CompositorEvent::PointerMotion { x, y } => {
                self.pointer_position = (x, y);
                let _ = self.pointer.handle_event(PointerEvent::Motion {
                    time: self.pointer.time(),
                    x,
                    y,
                });
            }
            CompositorEvent::PointerButton {
                button,
                state,
                time,
                serial,
            } => {
                let _ = self.pointer.handle_event(PointerEvent::Button {
                    time,
                    button,
                    state,
                    serial,
                });
            }
            CompositorEvent::PopupConfigure {
                popup,
                serial,
                x,
                y,
                width,
                height,
            } => {
                let Some(record) = self.popups.get_mut(&popup) else {
                    return;
                };
                if record.phase == PopupPhase::Closed {
                    return;
                }
                record.phase = PopupPhase::Mapped;
                record.geometry = Some((x, y, width, height));
                let grab = record.spec.grab && !record.grabbed;
                let focusable = record.spec.focusable;
                if grab {
                    record.grabbed = true;
                }
                self.actions.push(Action::AckPopupConfigure { popup, serial });
                self.actions.push(Action::CommitPopup { popup });
                if grab {
                    self.actions.push(Action::GrabPopup { popup });
                    if focusable {
                        self.set_keyboard_focus(FocusTarget::Popup(popup));
                    }
                }
            }
            CompositorEvent::PopupDone { popup } => {
                let _ = self.close_popup(popup);
            }
            CompositorEvent::KeyboardKeymap { keymap } => {
                let _ = self.xkb.set_keymap_text(&keymap);
            }
            CompositorEvent::KeyboardModifiers {
                serial,
                depressed,
                latched,
                locked,
                group,
            } => {
                self.xkb
                    .update_modifiers(serial, depressed, latched, locked, group);
            }
            CompositorEvent::PointerAxis {
                time,
                axis,
                value,
                source,
                discrete,
            } => {
                let _ = self.pointer.handle_event(PointerEvent::Axis {
                    time,
                    axis,
                    value,
                    source,
                    discrete,
                });
            }
            CompositorEvent::PointerAxisStop { time, axis } => {
                let _ = self
                    .pointer
                    .handle_event(PointerEvent::AxisStop { time, axis });
            }
            CompositorEvent::PointerFrame => {
                if let Some(frame) = self.pointer.handle_event(PointerEvent::Frame) {
                    self.pointer_position = frame.position;
                    self.last_pointer_frame = Some(frame.clone());
                    let modifiers = self.xkb.modifiers();
                    self.input_events.push(CompositorInputEvent::PointerFrame {
                        frame: frame.clone(),
                        modifiers,
                    });
                    self.actions.push(Action::PointerFrame(frame));
                }
            }
            CompositorEvent::PointerCancel => {
                let _ = self.pointer.handle_event(PointerEvent::Cancel);
                self.input_events.push(CompositorInputEvent::PointerCancel);
            }
            CompositorEvent::Touch(event) => {
                if let Some(frame) = self.touch.handle_event(event) {
                    self.last_touch_frame = Some(frame.clone());
                    self.input_events
                        .push(CompositorInputEvent::TouchFrame(frame.clone()));
                    self.actions.push(Action::TouchFrame(frame));
                }
            }
            CompositorEvent::Gesture(event) => {
                let _ = self.gestures.handle_event(event);
            }
            CompositorEvent::TextInput(event) => {
                if let Some(edit) = self.text_input.handle_event(event) {
                    self.last_text_input_edit = Some(edit.clone());
                    self.actions.push(Action::TextInputEdit(edit));
                }
            }
            CompositorEvent::InputMethod(event) => {
                self.input_method.handle_event(event);
                self.drain_input_method_requests();
            }
            CompositorEvent::Clipboard(event) => {
                let selection_change = match &event {
                    ClipboardEvent::Selection { selection, .. } => {
                        let before = self.clipboard.selection_owner(*selection);
                        Some((*selection, before))
                    }
                    _ => None,
                };
                self.clipboard.handle_event(event);
                self.drain_clipboard_requests();
                if let Some((selection, before)) = selection_change {
                    let after = self.clipboard.selection_owner(selection);
                    if before != after {
                        self.actions
                            .push(Action::ClipboardSelectionChanged {
                                selection,
                                owner: after,
                            });
                    }
                }
            }
            CompositorEvent::PopupRepositioned { popup, token } => {
                let Some(record) = self.popups.get_mut(&popup) else {
                    return;
                };
                if record.phase == PopupPhase::Closed {
                    return;
                }
                if record.pending_reposition != Some(token) && record.last_reposition_token != Some(token) {
                    return;
                }
                record.pending_reposition = None;
                record.last_reposition_token = Some(token);
                record.reposition_count += 1;
                self.actions.push(Action::PopupRepositioned { popup, token });
            }
        }
    }

    fn handle_configure(
        &mut self,
        surface: SurfaceId,
        serial: u32,
        configure: Option<(u32, u32)>,
    ) {
        let Some(record) = self.surfaces.get_mut(&surface) else {
            return;
        };
        if matches!(record.phase, SurfacePhase::Closed | SurfacePhase::Destroyed) {
            return;
        }
        let (width, height) = match configure {
            Some((w, h)) => configured_size(&record.resolved, (w, h)),
            None => xdg_configured_size(&record.resolved, (0, 0)),
        };
        record.logical_size = (width, height);
        record.scale.set_logical_size(width, height);
        record.last_serial = Some(serial);
        record.phase = SurfacePhase::Mapped;
        record.mapped = true;
        record.dirty = true;
        let scale = record.scale;
        let kind = record.kind;

        match kind {
            SurfaceKind::Utility => {
                self.actions.push(Action::AckXdgConfigure { surface, serial });
            }
            _ => {
                self.actions.push(Action::AckConfigure { surface, serial });
            }
        }
        self.actions.push(Action::UpdateScale {
            surface,
            scale,
        });
        if self.config.shm_fallback {
            self.actions.push(Action::AttachBuffer {
                surface,
                size: scale.buffer_size(),
            });
            self.actions.push(Action::CommitSurface { surface });
        }
        let _ = self.request_frame(surface);
    }

    fn handle_xdg_configure(&mut self, surface: SurfaceId, serial: u32) {
        let Some(record) = self.surfaces.get_mut(&surface) else {
            return;
        };
        if record.kind != SurfaceKind::Utility
            || matches!(record.phase, SurfacePhase::Closed | SurfacePhase::Destroyed)
        {
            return;
        }
        let pending = record.pending_xdg_size.take().unwrap_or((0, 0));
        let (width, height) = xdg_configured_size(&record.resolved, pending);
        record.logical_size = (width, height);
        record.scale.set_logical_size(width, height);
        record.last_serial = Some(serial);
        record.phase = SurfacePhase::Mapped;
        record.mapped = true;
        record.dirty = true;
        let scale = record.scale;
        self.actions.push(Action::AckXdgConfigure { surface, serial });
        self.actions.push(Action::UpdateScale { surface, scale });
        if self.config.shm_fallback {
            self.actions.push(Action::AttachBuffer {
                surface,
                size: scale.buffer_size(),
            });
            self.actions.push(Action::CommitSurface { surface });
        }
        let _ = self.request_frame(surface);
    }

    /// Schedule a frame callback request for a surface.
    ///
    /// Returns `true` when a new callback was requested, `false` when one is
    /// already pending.  Closed/destroyed/unknown surfaces are errors so
    /// frontends can react to stale window ids instead of silently spinning.
    pub fn request_frame(&mut self, surface: SurfaceId) -> Result<bool, StateError> {
        let Some(record) = self.surfaces.get_mut(&surface) else {
            return Err(StateError::UnknownSurface(surface));
        };
        if matches!(record.phase, SurfacePhase::Closed | SurfacePhase::Destroyed) {
            return Err(StateError::SurfaceDestroyed(surface));
        }
        if record.pending_frame {
            return Ok(false);
        }
        record.pending_frame = true;
        self.actions.push(Action::RequestFrame { surface });
        Ok(true)
    }
}
