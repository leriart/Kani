//! Pure pointer, touch, gesture and input-routing state machines.
//!
//! Wayland delivers pointer/touch updates as a series of events followed by
//! a `frame` event.  These lightweight state machines accumulate the events
//! of one frame, track focus/buttons/axes/active touches, and implement a
//! deterministic pinch/swipe/hold recognizer plus input-region hit testing.
//! Everything here is socket-free and can be driven by synthetic events.

use std::collections::{BTreeMap, BTreeSet};

use crate::input::InputRegion;
use crate::state::{FocusTarget, KeyState};

/// Linux evdev button codes used by `wl_pointer.button`.
pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;
pub const BTN_MIDDLE: u32 = 0x112;
pub const BTN_SIDE: u32 = 0x113;
pub const BTN_EXTRA: u32 = 0x114;
pub const BTN_FORWARD: u32 = 0x115;
pub const BTN_BACK: u32 = 0x116;
pub const BTN_TASK: u32 = 0x117;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PointerAxis {
    VerticalScroll,
    HorizontalScroll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AxisSource {
    #[default]
    Wheel,
    Finger,
    Continuous,
    WheelTilt,
}

/// Pointer protocol input event (one per `wl_pointer` event).
#[derive(Debug, Clone, PartialEq)]
pub enum PointerEvent {
    Enter {
        target: FocusTarget,
        x: f64,
        y: f64,
    },
    Leave {
        target: FocusTarget,
    },
    Motion {
        time: u32,
        x: f64,
        y: f64,
    },
    Button {
        time: u32,
        button: u32,
        state: KeyState,
        serial: u32,
    },
    Axis {
        time: u32,
        axis: PointerAxis,
        value: f64,
        source: AxisSource,
        discrete: Option<i32>,
    },
    AxisStop {
        time: u32,
        axis: PointerAxis,
    },
    Frame,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AxisValue {
    pub axis: PointerAxis,
    pub value: f64,
    pub source: AxisSource,
    pub discrete: Option<i32>,
}

/// Coalesced pointer state at a `wl_pointer.frame` boundary.
#[derive(Debug, Clone, PartialEq)]
pub struct PointerFrame {
    pub sequence: u64,
    pub time: u32,
    pub focus: Option<FocusTarget>,
    pub position: (f64, f64),
    pub buttons: Vec<u32>,
    pub events: Vec<PointerEvent>,
    pub axes: Vec<AxisValue>,
    pub cancelled: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct AxisAccum {
    value: f64,
    source: AxisSource,
    discrete: Option<i32>,
}

/// Stateful pointer frame accumulator.
#[derive(Debug, Clone, Default)]
pub struct PointerState {
    focus: Option<FocusTarget>,
    position: (f64, f64),
    buttons: BTreeSet<u32>,
    pending: Vec<PointerEvent>,
    axes: BTreeMap<PointerAxis, AxisAccum>,
    time: u32,
    sequence: u64,
    cancelled: bool,
}

impl PointerState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn focus(&self) -> Option<FocusTarget> {
        self.focus
    }

    pub fn position(&self) -> (f64, f64) {
        self.position
    }

    pub fn is_button_down(&self, button: u32) -> bool {
        self.buttons.contains(&button)
    }

    pub fn pressed_buttons(&self) -> Vec<u32> {
        self.buttons.iter().copied().collect()
    }

    pub fn button_count(&self) -> usize {
        self.buttons.len()
    }

    pub fn time(&self) -> u32 {
        self.time
    }

    pub fn pending_events(&self) -> &[PointerEvent] {
        &self.pending
    }

    pub fn reset(&mut self) {
        self.focus = None;
        self.buttons.clear();
        self.pending.clear();
        self.axes.clear();
        self.cancelled = false;
    }

    /// Feed one pointer event.  Events are committed at `PointerEvent::Frame`,
    /// which returns the coalesced [`PointerFrame`].
    pub fn handle_event(&mut self, event: PointerEvent) -> Option<PointerFrame> {
        match &event {
            PointerEvent::Enter { target, x, y } => {
                self.focus = Some(*target);
                self.position = (*x, *y);
                self.pending.push(event);
            }
            PointerEvent::Leave { .. } => {
                self.focus = None;
                self.pending.push(event);
            }
            PointerEvent::Motion { time, x, y } => {
                self.time = *time;
                self.position = (*x, *y);
                self.pending.push(event);
            }
            PointerEvent::Button {
                time,
                button,
                state,
                ..
            } => {
                self.time = *time;
                match state {
                    KeyState::Pressed => {
                        self.buttons.insert(*button);
                    }
                    KeyState::Released => {
                        self.buttons.remove(button);
                    }
                }
                self.pending.push(event);
            }
            PointerEvent::Axis {
                time,
                axis,
                value,
                source,
                discrete,
            } => {
                self.time = *time;
                let accum = self.axes.entry(*axis).or_insert(AxisAccum {
                    value: 0.0,
                    source: *source,
                    discrete: None,
                });
                accum.value += *value;
                accum.source = *source;
                if let Some(discrete) = discrete {
                    accum.discrete = Some(accum.discrete.unwrap_or(0) + *discrete);
                }
                self.pending.push(event);
            }
            PointerEvent::AxisStop { time, axis } => {
                self.time = *time;
                self.pending.push(PointerEvent::AxisStop {
                    time: *time,
                    axis: *axis,
                });
            }
            PointerEvent::Frame => {
                self.sequence += 1;
                let axes = std::mem::take(&mut self.axes)
                    .into_iter()
                    .map(|(axis, accum)| AxisValue {
                        axis,
                        value: accum.value,
                        source: accum.source,
                        discrete: accum.discrete,
                    })
                    .collect();
                let frame = PointerFrame {
                    sequence: self.sequence,
                    time: self.time,
                    focus: self.focus,
                    position: self.position,
                    buttons: self.buttons.iter().copied().collect(),
                    events: std::mem::take(&mut self.pending),
                    axes,
                    cancelled: self.cancelled,
                };
                self.cancelled = false;
                return Some(frame);
            }
            PointerEvent::Cancel => {
                self.buttons.clear();
                self.cancelled = true;
                self.pending.push(PointerEvent::Cancel);
            }
        }
        None
    }
}

/// Pointer touch point state.
#[derive(Debug, Clone, PartialEq)]
pub struct TouchPoint {
    pub id: i32,
    pub target: FocusTarget,
    pub position: (f64, f64),
    pub start_position: (f64, f64),
    pub start_time: u32,
    pub serial: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TouchEvent {
    Down {
        id: i32,
        target: FocusTarget,
        x: f64,
        y: f64,
        time: u32,
        serial: u32,
    },
    Up {
        id: i32,
        time: u32,
        serial: u32,
    },
    Motion {
        id: i32,
        x: f64,
        y: f64,
        time: u32,
    },
    Frame {
        time: u32,
    },
    Cancel,
}

/// Coalesced touch state at a `wl_touch.frame` boundary.
#[derive(Debug, Clone, PartialEq)]
pub struct TouchFrame {
    pub sequence: u64,
    pub time: u32,
    pub events: Vec<TouchEvent>,
    pub active: Vec<TouchPoint>,
    pub cancelled: bool,
}

/// Stateful multi-touch tracker.
#[derive(Debug, Clone, Default)]
pub struct TouchState {
    points: BTreeMap<i32, TouchPoint>,
    pending: Vec<TouchEvent>,
    time: u32,
    sequence: u64,
    cancelled: bool,
}

impl TouchState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active_points(&self) -> impl Iterator<Item = &TouchPoint> {
        self.points.values()
    }

    pub fn point(&self, id: i32) -> Option<&TouchPoint> {
        self.points.get(&id)
    }

    pub fn is_down(&self, id: i32) -> bool {
        self.points.contains_key(&id)
    }

    pub fn point_count(&self) -> usize {
        self.points.len()
    }

    pub fn pending_events(&self) -> &[TouchEvent] {
        &self.pending
    }

    pub fn reset(&mut self) {
        self.points.clear();
        self.pending.clear();
        self.cancelled = false;
    }

    /// Feed one touch event; emits a [`TouchFrame`] on `TouchEvent::Frame`.
    pub fn handle_event(&mut self, event: TouchEvent) -> Option<TouchFrame> {
        match &event {
            TouchEvent::Down {
                id,
                target,
                x,
                y,
                time,
                serial,
            } => {
                self.time = *time;
                self.points.insert(
                    *id,
                    TouchPoint {
                        id: *id,
                        target: *target,
                        position: (*x, *y),
                        start_position: (*x, *y),
                        start_time: *time,
                        serial: *serial,
                    },
                );
                self.pending.push(event);
            }
            TouchEvent::Up { id, time, .. } => {
                self.time = *time;
                self.points.remove(id);
                self.pending.push(event);
            }
            TouchEvent::Motion {
                id,
                x,
                y,
                time,
            } => {
                self.time = *time;
                if let Some(point) = self.points.get_mut(id) {
                    point.position = (*x, *y);
                }
                self.pending.push(event);
            }
            TouchEvent::Cancel => {
                self.points.clear();
                self.cancelled = true;
                self.pending.push(TouchEvent::Cancel);
            }
            TouchEvent::Frame { time } => {
                self.time = *time;
                self.sequence += 1;
                let frame = TouchFrame {
                    sequence: self.sequence,
                    time: self.time,
                    events: std::mem::take(&mut self.pending),
                    active: self.points.values().cloned().collect(),
                    cancelled: self.cancelled,
                };
                self.cancelled = false;
                return Some(frame);
            }
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GestureKind {
    Pinch,
    Swipe,
    Hold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GesturePhase {
    Begin,
    Update,
    End,
}

/// Protocol-style gesture event (zwp_pointer_gesture_* and touch gesture
/// equivalents).
#[derive(Debug, Clone, PartialEq)]
pub enum GestureEvent {
    PinchBegin {
        time: u32,
        fingers: u32,
        target: FocusTarget,
    },
    PinchUpdate {
        time: u32,
        delta: (f64, f64),
        scale: f64,
        rotation: f64,
    },
    PinchEnd {
        time: u32,
        cancelled: bool,
    },
    SwipeBegin {
        time: u32,
        fingers: u32,
        target: FocusTarget,
    },
    SwipeUpdate {
        time: u32,
        delta: (f64, f64),
    },
    SwipeEnd {
        time: u32,
        cancelled: bool,
    },
    HoldBegin {
        time: u32,
        fingers: u32,
        target: FocusTarget,
    },
    HoldEnd {
        time: u32,
        cancelled: bool,
    },
}

impl GestureEvent {
    pub fn kind(&self) -> GestureKind {
        match self {
            GestureEvent::PinchBegin { .. }
            | GestureEvent::PinchUpdate { .. }
            | GestureEvent::PinchEnd { .. } => GestureKind::Pinch,
            GestureEvent::SwipeBegin { .. }
            | GestureEvent::SwipeUpdate { .. }
            | GestureEvent::SwipeEnd { .. } => GestureKind::Swipe,
            GestureEvent::HoldBegin { .. } | GestureEvent::HoldEnd { .. } => GestureKind::Hold,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActiveGesture {
    pub kind: GestureKind,
    pub fingers: u32,
    pub target: FocusTarget,
    pub started_at: u32,
    pub updated_at: u32,
    pub translation: (f64, f64),
    pub scale: f64,
    pub rotation: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GestureSummary {
    pub kind: GestureKind,
    pub fingers: u32,
    pub target: FocusTarget,
    pub started_at: u32,
    pub ended_at: u32,
    pub translation: (f64, f64),
    pub scale: f64,
    pub rotation: f64,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureError {
    AlreadyActive,
    NotActive,
    WrongGestureKind,
    NoFingers,
}

/// State machine for pinch/swipe/hold gesture streams.
#[derive(Debug, Clone, Default)]
pub struct GestureState {
    active: Option<ActiveGesture>,
    history: Vec<GestureSummary>,
}

impl GestureState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active(&self) -> Option<&ActiveGesture> {
        self.active.as_ref()
    }

    pub fn active_kind(&self) -> Option<GestureKind> {
        self.active.as_ref().map(|g| g.kind)
    }

    pub fn history(&self) -> &[GestureSummary] {
        &self.history
    }

    pub fn reset(&mut self) {
        self.active = None;
    }

    /// Feed a protocol gesture event.  Returns true when accepted.
    pub fn handle_event(&mut self, event: GestureEvent) -> bool {
        match event {
            GestureEvent::PinchBegin {
                time,
                fingers,
                target,
            } => self.begin(GestureKind::Pinch, time, fingers, target).is_ok(),
            GestureEvent::SwipeBegin {
                time,
                fingers,
                target,
            } => self.begin(GestureKind::Swipe, time, fingers, target).is_ok(),
            GestureEvent::HoldBegin {
                time,
                fingers,
                target,
            } => self.begin(GestureKind::Hold, time, fingers, target).is_ok(),
            GestureEvent::PinchUpdate {
                time,
                delta,
                scale,
                rotation,
            } => self.update_pinch(time, delta, scale, rotation).is_ok(),
            GestureEvent::SwipeUpdate { time, delta } => self.update_swipe(time, delta).is_ok(),
            GestureEvent::PinchEnd { time, cancelled } => self.end(time, cancelled).is_ok(),
            GestureEvent::SwipeEnd { time, cancelled } => self.end(time, cancelled).is_ok(),
            GestureEvent::HoldEnd { time, cancelled } => self.end(time, cancelled).is_ok(),
        }
    }

    pub fn begin(
        &mut self,
        kind: GestureKind,
        time: u32,
        fingers: u32,
        target: FocusTarget,
    ) -> Result<(), GestureError> {
        if fingers == 0 {
            return Err(GestureError::NoFingers);
        }
        if self.active.is_some() {
            return Err(GestureError::AlreadyActive);
        }
        self.active = Some(ActiveGesture {
            kind,
            fingers,
            target,
            started_at: time,
            updated_at: time,
            translation: (0.0, 0.0),
            scale: 1.0,
            rotation: 0.0,
        });
        Ok(())
    }

    pub fn update_pinch(
        &mut self,
        time: u32,
        delta: (f64, f64),
        scale: f64,
        rotation: f64,
    ) -> Result<&ActiveGesture, GestureError> {
        let Some(active) = self.active.as_mut() else {
            return Err(GestureError::NotActive);
        };
        if active.kind != GestureKind::Pinch {
            return Err(GestureError::WrongGestureKind);
        }
        active.updated_at = time;
        active.translation.0 += delta.0;
        active.translation.1 += delta.1;
        active.scale *= scale;
        active.rotation += rotation;
        Ok(active)
    }

    pub fn update_swipe(
        &mut self,
        time: u32,
        delta: (f64, f64),
    ) -> Result<&ActiveGesture, GestureError> {
        let Some(active) = self.active.as_mut() else {
            return Err(GestureError::NotActive);
        };
        if active.kind != GestureKind::Swipe {
            return Err(GestureError::WrongGestureKind);
        }
        active.updated_at = time;
        active.translation.0 += delta.0;
        active.translation.1 += delta.1;
        Ok(active)
    }

    pub fn end(&mut self, time: u32, cancelled: bool) -> Result<GestureSummary, GestureError> {
        let Some(mut active) = self.active.take() else {
            return Err(GestureError::NotActive);
        };
        active.updated_at = time;
        let summary = GestureSummary {
            kind: active.kind,
            fingers: active.fingers,
            target: active.target,
            started_at: active.started_at,
            ended_at: time,
            translation: active.translation,
            scale: active.scale,
            rotation: active.rotation,
            cancelled,
        };
        self.history.push(summary.clone());
        Ok(summary)
    }
}

/// Thresholds for the touch gesture recognizer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GestureConfig {
    pub hold_delay_ms: u32,
    pub hold_max_distance: f64,
    pub swipe_min_distance: f64,
    pub pinch_min_scale_delta: f64,
}

impl Default for GestureConfig {
    fn default() -> Self {
        Self {
            hold_delay_ms: 500,
            hold_max_distance: 8.0,
            swipe_min_distance: 32.0,
            pinch_min_scale_delta: 0.08,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DetectedGesture {
    pub kind: GestureKind,
    pub phase: GesturePhase,
    pub target: FocusTarget,
    pub fingers: u32,
    pub time: u32,
    pub translation: (f64, f64),
    pub scale: f64,
    pub rotation: f64,
    pub cancelled: bool,
}

#[derive(Debug, Clone)]
struct DetectedState {
    kind: GestureKind,
    target: FocusTarget,
    fingers: u32,
    initial_distance: Option<f64>,
    translation: (f64, f64),
    scale: f64,
}

/// Deterministic touch-to-gesture recognizer (hold, swipe, pinch).
#[derive(Debug, Clone)]
pub struct TouchGestureRecognizer {
    config: GestureConfig,
    current: BTreeMap<i32, (f64, f64)>,
    starts: BTreeMap<i32, (f64, f64)>,
    targets: BTreeMap<i32, FocusTarget>,
    start_time: Option<u32>,
    detected: Option<DetectedState>,
}

impl Default for TouchGestureRecognizer {
    fn default() -> Self {
        Self::new(GestureConfig::default())
    }
}

impl TouchGestureRecognizer {
    pub fn new(config: GestureConfig) -> Self {
        Self {
            config,
            current: BTreeMap::new(),
            starts: BTreeMap::new(),
            targets: BTreeMap::new(),
            start_time: None,
            detected: None,
        }
    }

    pub fn config(&self) -> GestureConfig {
        self.config
    }

    pub fn reset(&mut self) {
        self.current.clear();
        self.starts.clear();
        self.targets.clear();
        self.start_time = None;
        self.detected = None;
    }

    pub fn active_kind(&self) -> Option<GestureKind> {
        self.detected.as_ref().map(|d| d.kind)
    }

    fn first_target(&self) -> Option<FocusTarget> {
        self.targets.values().next().copied()
    }

    fn pinch_distance(&self) -> Option<f64> {
        if self.current.len() < 2 {
            return None;
        }
        let mut it = self.current.values();
        let a = it.next()?;
        let b = it.next()?;
        Some(((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt())
    }

    fn initial_pinch_distance(&self) -> Option<f64> {
        if self.starts.len() < 2 {
            return None;
        }
        let mut it = self.starts.values();
        let a = it.next()?;
        let b = it.next()?;
        Some(((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt())
    }

    /// Process one touch frame and return recognized gesture updates.
    pub fn process_frame(&mut self, frame: &TouchFrame) -> Vec<DetectedGesture> {
        let mut out = Vec::new();
        for event in &frame.events {
            match event {
                TouchEvent::Down {
                    id,
                    target,
                    x,
                    y,
                    time,
                    ..
                } => {
                    self.current.insert(*id, (*x, *y));
                    self.starts.insert(*id, (*x, *y));
                    self.targets.insert(*id, *target);
                    if self.start_time.is_none() {
                        self.start_time = Some(*time);
                    }
                    if self.current.len() >= 2 {
                        self.detected = None;
                        let target = self.first_target().unwrap_or(*target);
                        let initial_distance = self.initial_pinch_distance();
                        let state = DetectedState {
                            kind: GestureKind::Pinch,
                            target,
                            fingers: self.current.len() as u32,
                            initial_distance,
                            translation: (0.0, 0.0),
                            scale: 1.0,
                        };
                        self.detected = Some(state);
                        out.push(DetectedGesture {
                            kind: GestureKind::Pinch,
                            phase: GesturePhase::Begin,
                            target,
                            fingers: self.current.len() as u32,
                            time: *time,
                            translation: (0.0, 0.0),
                            scale: 1.0,
                            rotation: 0.0,
                            cancelled: false,
                        });
                    }
                }
                TouchEvent::Motion {
                    id,
                    x,
                    y,
                    time,
                } => {
                    let Some(prev) = self.current.get(id).copied() else {
                        continue;
                    };
                    let _ = prev;
                    self.current.insert(*id, (*x, *y));
                    if let Some(detected) = self.detected.clone() {
                        match detected.kind {
                            GestureKind::Pinch => {
                                let initial = detected.initial_distance.unwrap_or(0.0);
                                if initial > 0.0 {
                                    let current = self.pinch_distance().unwrap_or(initial);
                                    let scale = current / initial;
                                    let dx = *x - self.starts.get(id).copied().unwrap_or((*x, *y)).0;
                                    let dy = *y - self.starts.get(id).copied().unwrap_or((*x, *y)).1;
                                    if let Some(state) = self.detected.as_mut() {
                                        state.scale = scale;
                                        state.translation = (dx, dy);
                                    }
                                    out.push(DetectedGesture {
                                        kind: GestureKind::Pinch,
                                        phase: GesturePhase::Update,
                                        target: detected.target,
                                        fingers: detected.fingers,
                                        time: *time,
                                        translation: (dx, dy),
                                        scale,
                                        rotation: 0.0,
                                        cancelled: false,
                                    });
                                }
                            }
                            GestureKind::Swipe => {
                                let start = self.starts.get(id).copied().unwrap_or((*x, *y));
                                let dx = *x - start.0;
                                let dy = *y - start.1;
                                if let Some(state) = self.detected.as_mut() {
                                    state.translation = (dx, dy);
                                }
                                out.push(DetectedGesture {
                                    kind: GestureKind::Swipe,
                                    phase: GesturePhase::Update,
                                    target: detected.target,
                                    fingers: detected.fingers,
                                    time: *time,
                                    translation: (dx, dy),
                                    scale: 1.0,
                                    rotation: 0.0,
                                    cancelled: false,
                                });
                            }
                            GestureKind::Hold => {
                                let start = self.starts.get(id).copied().unwrap_or((*x, *y));
                                let dist = ((*x - start.0).powi(2) + (*y - start.1).powi(2)).sqrt();
                                if dist > self.config.hold_max_distance {
                                    let detected = self.detected.take().unwrap();
                                    out.push(DetectedGesture {
                                        kind: GestureKind::Hold,
                                        phase: GesturePhase::End,
                                        target: detected.target,
                                        fingers: detected.fingers,
                                        time: *time,
                                        translation: (0.0, 0.0),
                                        scale: 1.0,
                                        rotation: 0.0,
                                        cancelled: true,
                                    });
                                }
                            }
                        }
                    } else {
                        // Check pinch first if two or more fingers are down.
                        if self.current.len() >= 2 {
                            let initial = self.initial_pinch_distance().unwrap_or(0.0);
                            let current = self.pinch_distance().unwrap_or(initial);
                            if initial > 0.0 {
                                let scale = current / initial;
                                if (scale - 1.0).abs() >= self.config.pinch_min_scale_delta {
                                    let target = self.first_target().unwrap_or(FocusTarget::Surface(crate::state::SurfaceId(0)));
                                    let state = DetectedState {
                                        kind: GestureKind::Pinch,
                                        target,
                                        fingers: self.current.len() as u32,
                                        initial_distance: Some(initial),
                                        translation: (0.0, 0.0),
                                        scale,
                                    };
                                    self.detected = Some(state);
                                    out.push(DetectedGesture {
                                        kind: GestureKind::Pinch,
                                        phase: GesturePhase::Begin,
                                        target,
                                        fingers: self.current.len() as u32,
                                        time: *time,
                                        translation: (0.0, 0.0),
                                        scale,
                                        rotation: 0.0,
                                        cancelled: false,
                                    });
                                }
                            }
                        }
                        // Swipe detection from the first/primary touch.
                        let mut max_disp = 0.0;
                        let mut swipe_delta = (0.0, 0.0);
                        for (pid, pos) in &self.current {
                            if let Some(start) = self.starts.get(pid) {
                                let dx = pos.0 - start.0;
                                let dy = pos.1 - start.1;
                                let dist = (dx * dx + dy * dy).sqrt();
                                if dist > max_disp {
                                    max_disp = dist;
                                    swipe_delta = (dx, dy);
                                }
                            }
                        }
                        if max_disp >= self.config.swipe_min_distance {
                            let target = self.first_target().unwrap_or(FocusTarget::Surface(crate::state::SurfaceId(0)));
                            let state = DetectedState {
                                kind: GestureKind::Swipe,
                                target,
                                fingers: self.current.len() as u32,
                                initial_distance: None,
                                translation: swipe_delta,
                                scale: 1.0,
                            };
                            self.detected = Some(state);
                            out.push(DetectedGesture {
                                kind: GestureKind::Swipe,
                                phase: GesturePhase::Begin,
                                target,
                                fingers: self.current.len() as u32,
                                time: *time,
                                translation: swipe_delta,
                                scale: 1.0,
                                rotation: 0.0,
                                cancelled: false,
                            });
                        }
                    }
                }
                TouchEvent::Up { id, time, .. } => {
                    self.current.remove(id);
                    self.starts.remove(id);
                    self.targets.remove(id);
                    if self.current.is_empty() {
                        if let Some(detected) = self.detected.take() {
                            out.push(DetectedGesture {
                                kind: detected.kind,
                                phase: GesturePhase::End,
                                target: detected.target,
                                fingers: detected.fingers,
                                time: *time,
                                translation: detected.translation,
                                scale: detected.scale,
                                rotation: 0.0,
                                cancelled: false,
                            });
                        }
                        self.start_time = None;
                    }
                }
                TouchEvent::Cancel => {
                    if let Some(detected) = self.detected.take() {
                        out.push(DetectedGesture {
                            kind: detected.kind,
                            phase: GesturePhase::End,
                            target: detected.target,
                            fingers: detected.fingers,
                            time: frame.time,
                            translation: detected.translation,
                            scale: detected.scale,
                            rotation: 0.0,
                            cancelled: true,
                        });
                    }
                    self.current.clear();
                    self.starts.clear();
                    self.targets.clear();
                    self.start_time = None;
                }
                TouchEvent::Frame { .. } => {}
            }
        }
        // Hold detection requires time to pass without motion: check the frame
        // time while a single touch is stationary.
        if self.detected.is_none() && self.current.len() == 1 {
            if let (Some(start_time), Some((pid, pos))) = (self.start_time, self.current.iter().next()) {
                let start = self.starts.get(pid).copied().unwrap_or(*pos);
                let dist = ((pos.0 - start.0).powi(2) + (pos.1 - start.1).powi(2)).sqrt();
                if frame.time.saturating_sub(start_time) >= self.config.hold_delay_ms
                    && dist <= self.config.hold_max_distance
                {
                    if let Some(target) = self.first_target() {
                        let fingers = self.current.len() as u32;
                        let state = DetectedState {
                            kind: GestureKind::Hold,
                            target,
                            fingers,
                            initial_distance: None,
                            translation: (0.0, 0.0),
                            scale: 1.0,
                        };
                        self.detected = Some(state);
                        out.push(DetectedGesture {
                            kind: GestureKind::Hold,
                            phase: GesturePhase::Begin,
                            target,
                            fingers,
                            time: frame.time,
                            translation: (0.0, 0.0),
                            scale: 1.0,
                            rotation: 0.0,
                            cancelled: false,
                        });
                    }
                }
            }
        }
        out
    }
}

/// Input-region stack used to hit-test pointer/touch coordinates.
#[derive(Debug, Clone, Default)]
pub struct InputRouter {
    layers: Vec<(FocusTarget, InputRegion)>,
}

impl InputRouter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_region(&mut self, target: FocusTarget, region: InputRegion) {
        if let Some((_, existing)) = self.layers.iter_mut().find(|(t, _)| *t == target) {
            *existing = region;
        } else {
            self.layers.push((target, region));
        }
    }

    pub fn remove(&mut self, target: FocusTarget) -> Option<InputRegion> {
        let index = self.layers.iter().position(|(t, _)| *t == target)?;
        Some(self.layers.remove(index).1)
    }

    pub fn region(&self, target: FocusTarget) -> Option<&InputRegion> {
        self.layers
            .iter()
            .find(|(t, _)| *t == target)
            .map(|(_, r)| r)
    }

    pub fn contains(&self, target: FocusTarget, x: i32, y: i32) -> bool {
        self.region(target).is_some_and(|r| r.contains(x, y))
    }

    /// Topmost target whose input region contains the point.
    pub fn hit_test(&self, x: f64, y: f64) -> Option<FocusTarget> {
        let ix = x.floor() as i32;
        let iy = y.floor() as i32;
        self.layers
            .iter()
            .rev()
            .find(|(_, region)| region.contains(ix, iy))
            .map(|(target, _)| *target)
    }

    pub fn targets(&self) -> impl Iterator<Item = FocusTarget> + '_ {
        self.layers.iter().map(|(target, _)| *target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Rect;
    use crate::state::SurfaceId;

    fn surface(id: u64) -> FocusTarget {
        FocusTarget::Surface(SurfaceId(id))
    }

    #[test]
    fn pointer_frame_coalesces_motion_buttons_and_axes() {
        let mut pointer = PointerState::new();
        let target = surface(1);
        assert!(pointer
            .handle_event(PointerEvent::Enter {
                target,
                x: 10.0,
                y: 20.0
            })
            .is_none());
        assert_eq!(pointer.focus(), Some(target));
        assert!(pointer
            .handle_event(PointerEvent::Motion {
                time: 1,
                x: 15.0,
                y: 25.0
            })
            .is_none());
        pointer.handle_event(PointerEvent::Button {
            time: 2,
            button: BTN_LEFT,
            state: KeyState::Pressed,
            serial: 7,
        });
        assert!(pointer.is_button_down(BTN_LEFT));
        pointer.handle_event(PointerEvent::Axis {
            time: 3,
            axis: PointerAxis::VerticalScroll,
            value: 1.0,
            source: AxisSource::Wheel,
            discrete: Some(1),
        });
        pointer.handle_event(PointerEvent::Axis {
            time: 4,
            axis: PointerAxis::VerticalScroll,
            value: 1.0,
            source: AxisSource::Wheel,
            discrete: Some(1),
        });
        pointer.handle_event(PointerEvent::AxisStop {
            time: 5,
            axis: PointerAxis::VerticalScroll,
        });
        let frame = pointer.handle_event(PointerEvent::Frame).unwrap();
        assert_eq!(frame.sequence, 1);
        assert_eq!(frame.time, 5);
        assert_eq!(frame.focus, Some(target));
        assert_eq!(frame.position, (15.0, 25.0));
        assert_eq!(frame.buttons, vec![BTN_LEFT]);
        assert_eq!(frame.events.len(), 6);
        assert_eq!(frame.axes.len(), 1);
        assert_eq!(frame.axes[0].axis, PointerAxis::VerticalScroll);
        assert_eq!(frame.axes[0].value, 2.0);
        assert_eq!(frame.axes[0].discrete, Some(2));

        pointer.handle_event(PointerEvent::Button {
            time: 6,
            button: BTN_LEFT,
            state: KeyState::Released,
            serial: 8,
        });
        let frame = pointer.handle_event(PointerEvent::Frame).unwrap();
        assert_eq!(frame.sequence, 2);
        assert!(frame.buttons.is_empty());
        assert!(frame.axes.is_empty());

        pointer.handle_event(PointerEvent::Leave { target });
        pointer.handle_event(PointerEvent::Frame);
        assert_eq!(pointer.focus(), None);
    }

    #[test]
    fn pointer_cancel_clears_buttons() {
        let mut pointer = PointerState::new();
        pointer.handle_event(PointerEvent::Enter {
            target: surface(1),
            x: 0.0,
            y: 0.0,
        });
        pointer.handle_event(PointerEvent::Button {
            time: 1,
            button: BTN_RIGHT,
            state: KeyState::Pressed,
            serial: 1,
        });
        pointer.handle_event(PointerEvent::Cancel);
        assert!(pointer.pressed_buttons().is_empty());
        let frame = pointer.handle_event(PointerEvent::Frame).unwrap();
        assert!(frame.cancelled);
        assert!(frame.events.iter().any(|e| matches!(e, PointerEvent::Cancel)));
    }

    #[test]
    fn touch_tracks_multiple_points_and_cancel() {
        let mut touch = TouchState::new();
        let target = surface(3);
        touch.handle_event(TouchEvent::Down {
            id: 1,
            target,
            x: 10.0,
            y: 10.0,
            time: 100,
            serial: 1,
        });
        touch.handle_event(TouchEvent::Down {
            id: 2,
            target,
            x: 50.0,
            y: 10.0,
            time: 101,
            serial: 2,
        });
        touch.handle_event(TouchEvent::Motion {
            id: 1,
            x: 12.0,
            y: 14.0,
            time: 102,
        });
        let frame = touch.handle_event(TouchEvent::Frame { time: 103 }).unwrap();
        assert_eq!(frame.sequence, 1);
        assert_eq!(frame.events.len(), 3);
        assert_eq!(frame.active.len(), 2);
        assert_eq!(frame.active[0].id, 1);
        assert_eq!(frame.active[0].position, (12.0, 14.0));
        assert_eq!(frame.active[0].start_position, (10.0, 10.0));
        assert!(!frame.cancelled);
        assert_eq!(touch.point_count(), 2);

        touch.handle_event(TouchEvent::Up {
            id: 1,
            time: 104,
            serial: 3,
        });
        let frame = touch.handle_event(TouchEvent::Frame { time: 105 }).unwrap();
        assert_eq!(frame.active.len(), 1);
        assert!(touch.is_down(2));

        touch.handle_event(TouchEvent::Cancel);
        let frame = touch.handle_event(TouchEvent::Frame { time: 106 }).unwrap();
        assert!(frame.cancelled);
        assert!(frame.active.is_empty());
        assert!(frame.events.iter().any(|e| matches!(e, TouchEvent::Cancel)));
        assert_eq!(touch.point_count(), 0);
    }

    #[test]
    fn gesture_state_machine_pinch_swipe_hold() {
        let mut gestures = GestureState::new();
        let target = surface(1);
        assert!(!gestures.handle_event(GestureEvent::PinchUpdate {
            time: 1,
            delta: (1.0, 0.0),
            scale: 1.1,
            rotation: 0.0,
        }));
        assert!(gestures.handle_event(GestureEvent::PinchBegin {
            time: 10,
            fingers: 2,
            target,
        }));
        // Second begin is rejected while a gesture is active.
        assert!(!gestures.handle_event(GestureEvent::SwipeBegin {
            time: 11,
            fingers: 2,
            target,
        }));
        assert!(gestures.handle_event(GestureEvent::PinchUpdate {
            time: 12,
            delta: (3.0, -2.0),
            scale: 1.1,
            rotation: 5.0,
        }));
        // Wrong update kind is rejected.
        assert!(!gestures.handle_event(GestureEvent::SwipeUpdate {
            time: 13,
            delta: (1.0, 1.0),
        }));
        let active = gestures.active().unwrap();
        assert_eq!(active.kind, GestureKind::Pinch);
        assert_eq!(active.translation, (3.0, -2.0));
        assert!((active.scale - 1.1).abs() < 1e-9);
        assert_eq!(active.rotation, 5.0);
        assert!(gestures.handle_event(GestureEvent::PinchEnd {
            time: 20,
            cancelled: false,
        }));
        assert!(gestures.active().is_none());
        assert_eq!(gestures.history().len(), 1);
        assert_eq!(gestures.history()[0].ended_at, 20);
        assert_eq!(gestures.history()[0].target, target);

        assert!(gestures.begin(GestureKind::Swipe, 30, 3, target).is_ok());
        assert!(gestures.update_swipe(31, (4.0, 0.0)).is_ok());
        assert!(gestures.update_swipe(32, (6.0, 1.0)).is_ok());
        let summary = gestures.end(33, true).unwrap();
        assert_eq!(summary.kind, GestureKind::Swipe);
        assert_eq!(summary.translation, (10.0, 1.0));
        assert!(summary.cancelled);

        assert!(gestures.begin(GestureKind::Hold, 40, 1, target).is_ok());
        assert!(gestures.end(50, false).is_ok());
        assert_eq!(gestures.history().last().unwrap().kind, GestureKind::Hold);
        assert_eq!(gestures.end(51, false), Err(GestureError::NotActive));
        assert_eq!(
            gestures.begin(GestureKind::Hold, 52, 0, target),
            Err(GestureError::NoFingers)
        );
    }

    fn touch_frame_for(touch: &mut TouchState, events: Vec<TouchEvent>, time: u32) -> TouchFrame {
        for event in events {
            touch.handle_event(event);
        }
        touch.handle_event(TouchEvent::Frame { time }).unwrap()
    }

    #[test]
    fn touch_recognizer_detects_swipe_pinch_and_hold() {
        let mut touch = TouchState::new();
        let mut recognizer = TouchGestureRecognizer::default();
        let target = surface(5);

        // Swipe: move past threshold then lift.
        let frame = touch_frame_for(
            &mut touch,
            vec![TouchEvent::Down {
                id: 1,
                target,
                x: 100.0,
                y: 100.0,
                time: 0,
                serial: 1,
            }],
            0,
        );
        assert!(recognizer.process_frame(&frame).is_empty());
        let frame = touch_frame_for(
            &mut touch,
            vec![TouchEvent::Motion {
                id: 1,
                x: 150.0,
                y: 100.0,
                time: 10,
            }],
            10,
        );
        let detected = recognizer.process_frame(&frame);
        assert!(detected.iter().any(|g| g.kind == GestureKind::Swipe && g.phase == GesturePhase::Begin));
        assert_eq!(recognizer.active_kind(), Some(GestureKind::Swipe));
        let frame = touch_frame_for(
            &mut touch,
            vec![TouchEvent::Motion {
                id: 1,
                x: 170.0,
                y: 90.0,
                time: 20,
            }],
            20,
        );
        let detected = recognizer.process_frame(&frame);
        assert!(detected.iter().any(|g| g.kind == GestureKind::Swipe
            && g.phase == GesturePhase::Update
            && g.translation == (70.0, -10.0)));
        let frame = touch_frame_for(
            &mut touch,
            vec![TouchEvent::Up {
                id: 1,
                time: 30,
                serial: 2,
            }],
            30,
        );
        let detected = recognizer.process_frame(&frame);
        assert!(detected.iter().any(|g| g.kind == GestureKind::Swipe && g.phase == GesturePhase::End));
        assert_eq!(recognizer.active_kind(), None);

        // Pinch: two fingers moving apart.
        recognizer.reset();
        let frame = touch_frame_for(
            &mut touch,
            vec![
                TouchEvent::Down {
                    id: 10,
                    target,
                    x: 100.0,
                    y: 100.0,
                    time: 100,
                    serial: 3,
                },
                TouchEvent::Down {
                    id: 11,
                    target,
                    x: 150.0,
                    y: 100.0,
                    time: 100,
                    serial: 4,
                },
            ],
            100,
        );
        let detected = recognizer.process_frame(&frame);
        assert!(detected.iter().any(|g| g.kind == GestureKind::Pinch && g.phase == GesturePhase::Begin));
        let frame = touch_frame_for(
            &mut touch,
            vec![TouchEvent::Motion {
                id: 11,
                x: 200.0,
                y: 100.0,
                time: 110,
            }],
            110,
        );
        let detected = recognizer.process_frame(&frame);
        let update = detected
            .iter()
            .find(|g| g.kind == GestureKind::Pinch && g.phase == GesturePhase::Update)
            .expect("pinch update");
        assert!((update.scale - 2.0).abs() < 1e-9);
        let frame = touch_frame_for(
            &mut touch,
            vec![
                TouchEvent::Up {
                    id: 10,
                    time: 120,
                    serial: 5,
                },
                TouchEvent::Up {
                    id: 11,
                    time: 120,
                    serial: 6,
                },
            ],
            120,
        );
        let detected = recognizer.process_frame(&frame);
        assert!(detected.iter().any(|g| g.kind == GestureKind::Pinch && g.phase == GesturePhase::End));

        // Hold: stationary one finger past delay.
        recognizer.reset();
        let frame = touch_frame_for(
            &mut touch,
            vec![TouchEvent::Down {
                id: 20,
                target,
                x: 20.0,
                y: 20.0,
                time: 200,
                serial: 7,
            }],
            200,
        );
        assert!(recognizer.process_frame(&frame).is_empty());
        let frame = touch_frame_for(&mut touch, vec![], 750);
        let detected = recognizer.process_frame(&frame);
        assert!(detected.iter().any(|g| g.kind == GestureKind::Hold && g.phase == GesturePhase::Begin));
        let frame = touch_frame_for(
            &mut touch,
            vec![TouchEvent::Up {
                id: 20,
                time: 760,
                serial: 8,
            }],
            760,
        );
        let detected = recognizer.process_frame(&frame);
        assert!(detected.iter().any(|g| g.kind == GestureKind::Hold && g.phase == GesturePhase::End));
    }

    #[test]
    fn input_router_hit_tests_topmost_region() {
        let mut router = InputRouter::new();
        let wallpaper = surface(1);
        let panel = surface(2);
        router.set_region(wallpaper, InputRegion::Empty);
        router.set_region(panel, InputRegion::rounded_rect(100, 20, 8));
        assert_eq!(router.hit_test(50.0, 10.0), Some(panel));
        assert_eq!(router.hit_test(0.0, 0.0), None);
        assert!(!router.contains(wallpaper, 50, 10));

        let popup = surface(3);
        router.set_region(popup, InputRegion::from_rects([Rect::new(40, 5, 20, 10)]));
        assert_eq!(router.hit_test(50.0, 10.0), Some(popup));
        assert_eq!(router.hit_test(10.0, 10.0), Some(panel));
        assert_eq!(router.remove(popup).is_some(), true);
        assert_eq!(router.hit_test(50.0, 10.0), Some(panel));
    }
}
