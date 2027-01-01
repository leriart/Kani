// SPDX-License-Identifier: AGPL-3.0-only
//! Routing of Wayland compositor input into per-window QML scenes.
//!
//! `kani-wayland` queues logical, surface-local pointer/touch/key events on
//! `CompositorState`; this module maps the focused surface to its QML window
//! object and invokes the `qml-runtime` input dispatch API with logical
//! (surface-local) coordinates.  Fractional scale is already applied by the
//! Wayland protocol's surface-local coordinate space, so no scaling is
//! applied here.

use std::collections::BTreeMap;

use kani_runtime::{Engine, InputKeyEvent, InputModifiers, PointerButton};
use kani_wayland::{
    AxisSource, AxisValue, BTN_BACK, BTN_EXTRA, BTN_FORWARD, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT,
    BTN_SIDE, CompositorInputEvent, FocusTarget, KeyOutput, KeyState, Keysym, Modifiers as XkbModifiers,
    PointerAxis, PointerEvent, SurfaceId, TouchEvent,
};

/// Persistent routing state kept by the host across poll/event cycles.
#[derive(Clone, Debug, Default)]
pub struct HostInputState {
    active_pointer_surface: Option<SurfaceId>,
    buttons: u32,
    touch_surfaces: BTreeMap<i32, SurfaceId>,
}

impl HostInputState {
    pub fn active_pointer_surface(&self) -> Option<SurfaceId> {
        self.active_pointer_surface
    }

    pub fn pressed_buttons(&self) -> u32 {
        self.buttons
    }

    pub fn reset(&mut self) {
        self.active_pointer_surface = None;
        self.buttons = 0;
        self.touch_surfaces.clear();
    }
}

/// Map an evdev button code (`wl_pointer.button`) to a Qt pointer button.
pub fn pointer_button_from_evdev(button: u32) -> Option<PointerButton> {
    match button {
        BTN_LEFT => Some(PointerButton::Left),
        BTN_RIGHT => Some(PointerButton::Right),
        BTN_MIDDLE => Some(PointerButton::Middle),
        BTN_SIDE | BTN_BACK => Some(PointerButton::Back),
        BTN_EXTRA | BTN_FORWARD => Some(PointerButton::Forward),
        _ => None,
    }
}

/// Convert XKB modifier state into the QML/Qt modifier mask.
pub fn modifier_mask_from_xkb(modifiers: &XkbModifiers) -> InputModifiers {
    let mut mask = InputModifiers::NONE;
    if modifiers.shift {
        mask = mask | InputModifiers::SHIFT;
    }
    if modifiers.ctrl {
        mask = mask | InputModifiers::CTRL;
    }
    if modifiers.alt || modifiers.altgr {
        mask = mask | InputModifiers::ALT;
    }
    if modifiers.super_key {
        mask = mask | InputModifiers::META;
    }
    mask
}

/// Map an XKB keysym to a Qt key code (`Qt.Key_*`).
pub fn qt_key_from_keysym(keysym: Keysym) -> u32 {
    match keysym {
        Keysym::ESCAPE => 0x0100_0000,
        Keysym::TAB => 0x0100_0001,
        Keysym::BACKSPACE => 0x0100_0003,
        Keysym::RETURN | Keysym::KP_ENTER => 0x0100_0004,
        Keysym::DELETE | Keysym::KP_DELETE => 0x0100_0007,
        Keysym::INSERT => 0x0100_0006,
        Keysym::HOME => 0x0100_0010,
        Keysym::END => 0x0100_0011,
        Keysym::LEFT => 0x0100_0012,
        Keysym::UP => 0x0100_0013,
        Keysym::RIGHT => 0x0100_0014,
        Keysym::DOWN => 0x0100_0015,
        Keysym::PAGE_UP => 0x0100_0016,
        Keysym::PAGE_DOWN => 0x0100_0017,
        Keysym::F1 => 0x0100_0030,
        Keysym::F2 => 0x0100_0031,
        Keysym::F3 => 0x0100_0032,
        Keysym::F4 => 0x0100_0033,
        Keysym::F5 => 0x0100_0034,
        Keysym::F6 => 0x0100_0035,
        Keysym::F7 => 0x0100_0036,
        Keysym::F8 => 0x0100_0037,
        Keysym::F9 => 0x0100_0038,
        Keysym::F10 => 0x0100_0039,
        Keysym::F11 => 0x0100_003a,
        Keysym::F12 => 0x0100_003b,
        _ => {
            if let Some(ch) = keysym.to_char() {
                if ch.is_ascii_alphabetic() {
                    ch.to_ascii_uppercase() as u32
                } else if (ch as u32) < 128 {
                    ch as u32
                } else {
                    0x0100_0000 | (ch as u32)
                }
            } else {
                keysym.raw()
            }
        }
    }
}

/// Translate a Wayland/XKB key output into `(Qt key code, text)`.
pub fn key_output_to_qt(output: &KeyOutput) -> (u32, String) {
    let key = qt_key_from_keysym(output.keysym);
    let text = output.text.clone().unwrap_or_default();
    (key, text)
}

fn wheel_deltas(axes: &[AxisValue]) -> (f64, f64) {
    let mut dx = 0.0;
    let mut dy = 0.0;
    for axis in axes {
        let steps = axis
            .discrete
            .map(|d| d as f64)
            .filter(|d| *d != 0.0)
            .unwrap_or(axis.value);
        let amount = steps * 120.0;
        let _ = axis.source == AxisSource::Wheel;
        match axis.axis {
            // Wayland positive vertical scroll moves content down/up; Qt's
            // angleDelta.y is positive for wheel-up.
            PointerAxis::VerticalScroll => dy -= amount,
            PointerAxis::HorizontalScroll => dx += amount,
        }
    }
    (dx, dy)
}

fn focus_surface(target: Option<FocusTarget>) -> Option<SurfaceId> {
    match target {
        Some(FocusTarget::Surface(surface)) => Some(surface),
        _ => None,
    }
}

/// Route drained compositor input events to the QML engine for the windows
/// mapped by `surface_objects`.  Returns the number of QML dispatch calls that
/// reached a window object.
pub fn route_input_events(
    state: &mut HostInputState,
    engine: &mut Engine,
    surface_objects: &BTreeMap<SurfaceId, kani_runtime::ObjectId>,
    events: &[CompositorInputEvent],
) -> usize {
    let mut handled = 0usize;
    for event in events {
        match event {
            CompositorInputEvent::PointerFrame { frame, modifiers } => {
                let mods = modifier_mask_from_xkb(modifiers);
                let surface = focus_surface(frame.focus);
                let mut px = frame.position.0;
                let mut py = frame.position.1;
                for pointer_event in &frame.events {
                    match pointer_event {
                        PointerEvent::Enter { target, x, y } => {
                            if let FocusTarget::Surface(id) = target {
                                state.active_pointer_surface = Some(*id);
                                state.buttons = 0;
                                px = *x;
                                py = *y;
                                if let Some(object) = surface_objects.get(id).copied() {
                                    engine.hover_in(Some(object), *x, *y);
                                    handled += 1;
                                }
                            }
                        }
                        PointerEvent::Leave { target } => {
                            if let FocusTarget::Surface(id) = target {
                                if let Some(object) = surface_objects.get(id).copied() {
                                    engine.pointer_leave_in(Some(object));
                                    handled += 1;
                                }
                                if state.active_pointer_surface == Some(*id) {
                                    state.active_pointer_surface = None;
                                }
                                state.buttons = 0;
                            }
                        }
                        PointerEvent::Motion { x, y, .. } => {
                            px = *x;
                            py = *y;
                            let target = surface.or(state.active_pointer_surface);
                            if let Some(id) = target {
                                if let Some(object) = surface_objects.get(&id).copied() {
                                    if state.buttons == 0 {
                                        engine.hover_in(Some(object), *x, *y);
                                    } else {
                                        engine.mouse_move_in(
                                            Some(object),
                                            *x,
                                            *y,
                                            state.buttons,
                                            mods,
                                        );
                                    }
                                    handled += 1;
                                }
                            }
                        }
                        PointerEvent::Button {
                            button, state: key_state, ..
                        } => {
                            let Some(pointer_button) = pointer_button_from_evdev(*button) else {
                                continue;
                            };
                            let target = surface.or(state.active_pointer_surface);
                            let Some(id) = target else {
                                continue;
                            };
                            let Some(object) = surface_objects.get(&id).copied() else {
                                continue;
                            };
                            match key_state {
                                KeyState::Pressed => {
                                    state.buttons |= pointer_button.mask();
                                    engine.mouse_press_in(
                                        Some(object),
                                        px,
                                        py,
                                        pointer_button,
                                        mods,
                                    );
                                    handled += 1;
                                }
                                KeyState::Released => {
                                    engine.mouse_release_in(
                                        Some(object),
                                        px,
                                        py,
                                        pointer_button,
                                        mods,
                                    );
                                    state.buttons &= !pointer_button.mask();
                                    handled += 1;
                                }
                            }
                        }
                        PointerEvent::Axis { .. } | PointerEvent::AxisStop { .. } => {}
                        PointerEvent::Frame | PointerEvent::Cancel => {}
                    }
                }
                if !frame.axes.is_empty() {
                    let target = surface.or(state.active_pointer_surface);
                    if let Some(id) = target {
                        if let Some(object) = surface_objects.get(&id).copied() {
                            let (dx, dy) = wheel_deltas(&frame.axes);
                            if dx != 0.0 || dy != 0.0 {
                                engine.wheel_in(Some(object), px, py, dx, dy, mods);
                                handled += 1;
                            }
                        }
                    }
                }
            }
            CompositorInputEvent::TouchFrame(frame) => {
                for touch_event in &frame.events {
                    match touch_event {
                        TouchEvent::Down {
                            id,
                            target,
                            x,
                            y,
                            ..
                        } => {
                            if let FocusTarget::Surface(surface) = target {
                                state.touch_surfaces.insert(*id, *surface);
                                if let Some(object) = surface_objects.get(surface).copied() {
                                    engine.touch_begin_in(
                                        Some(object),
                                        *id as u64,
                                        *x,
                                        *y,
                                        InputModifiers::NONE,
                                    );
                                    handled += 1;
                                }
                            }
                        }
                        TouchEvent::Motion { id, x, y, .. } => {
                            if let Some(surface) = state.touch_surfaces.get(id).copied() {
                                if surface_objects.contains_key(&surface) {
                                    engine.touch_update(
                                        *id as u64,
                                        *x,
                                        *y,
                                        InputModifiers::NONE,
                                    );
                                    handled += 1;
                                }
                            }
                        }
                        TouchEvent::Up { id, .. } => {
                            state.touch_surfaces.remove(id);
                            engine.touch_end(*id as u64);
                            handled += 1;
                        }
                        TouchEvent::Cancel => {
                            state.touch_surfaces.clear();
                            engine.touch_cancel();
                            handled += 1;
                        }
                        TouchEvent::Frame { .. } => {}
                    }
                }
            }
            CompositorInputEvent::Key {
                target,
                keycode: _,
                state: key_state,
                output,
                modifiers,
            } => {
                let Some(FocusTarget::Surface(surface)) = target else {
                    continue;
                };
                let Some(object) = surface_objects.get(surface).copied() else {
                    continue;
                };
                let _ = object;
                let Some(output) = output else {
                    continue;
                };
                if output.modifier {
                    continue;
                }
                let (key, text) = key_output_to_qt(output);
                let mods = modifier_mask_from_xkb(modifiers);
                match key_state {
                    KeyState::Pressed => {
                        let mut key_event = InputKeyEvent::new(key, mods.bits());
                        key_event.text = text;
                        engine.dispatch_key_event(key_event);
                        handled += 1;
                    }
                    KeyState::Released => {
                        engine.dispatch_key_release(key, &text, mods.bits());
                        handled += 1;
                    }
                }
            }
            CompositorInputEvent::PointerCancel => {
                if let Some(surface) = state.active_pointer_surface.take() {
                    if let Some(object) = surface_objects.get(&surface).copied() {
                        engine.touch_cancel();
                        engine.pointer_leave_in(Some(object));
                        handled += 1;
                    }
                }
                state.buttons = 0;
            }
        }
    }
    engine.flush();
    handled
}
