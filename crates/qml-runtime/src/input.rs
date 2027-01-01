// SPDX-License-Identifier: AGPL-3.0-only
//! Interactive input routing for the headless QML runtime.
//!
//! The engine owns a live item tree (QML objects, anchors, transforms and
//! native control hooks).  This module hit-tests that tree in window logical
//! coordinates and drives MouseArea, pointer handler, control, Shortcut and
//! keyboard interactions through the same property/signal machinery used by
//! QML code.

use std::collections::{BTreeMap, BTreeSet};

use kani_quick::geometry::{Affine2D, Point};

use crate::engine::{Engine, KeyEvent};
use qml_syntax::PropertyKind;
use crate::object::ObjectId;
use crate::value::QmlValue;

/// Pointer button bit (Qt `Qt.LeftButton` etc).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointerButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl PointerButton {
    pub const fn mask(self) -> u32 {
        match self {
            PointerButton::Left => 1,
            PointerButton::Right => 2,
            PointerButton::Middle => 4,
            PointerButton::Back => 8,
            PointerButton::Forward => 16,
        }
    }

    pub const fn bit(self) -> u8 {
        self.mask() as u8
    }

    pub fn from_mask(mask: u32) -> Option<Self> {
        match mask {
            1 => Some(PointerButton::Left),
            2 => Some(PointerButton::Right),
            4 => Some(PointerButton::Middle),
            8 => Some(PointerButton::Back),
            16 => Some(PointerButton::Forward),
            _ => None,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "left" => Some(PointerButton::Left),
            "right" => Some(PointerButton::Right),
            "middle" => Some(PointerButton::Middle),
            "back" => Some(PointerButton::Back),
            "forward" => Some(PointerButton::Forward),
            _ => None,
        }
    }
}

/// Keyboard / pointer modifier bitmask using Qt's high modifier bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct InputModifiers(pub u32);

impl InputModifiers {
    pub const NONE: InputModifiers = InputModifiers(0);
    pub const SHIFT: InputModifiers = InputModifiers(0x0200_0000);
    pub const CTRL: InputModifiers = InputModifiers(0x0400_0000);
    pub const ALT: InputModifiers = InputModifiers(0x0800_0000);
    pub const META: InputModifiers = InputModifiers(0x1000_0000);
    pub const ALL: InputModifiers = InputModifiers(0x1e00_0000);

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn contains(self, other: InputModifiers) -> bool {
        (self.0 & other.0) == other.0 && other.0 != 0
    }

    pub const fn union(self, other: InputModifiers) -> InputModifiers {
        InputModifiers(self.0 | other.0)
    }

    pub fn canonical(self) -> InputModifiers {
        InputModifiers(normalize_modifiers(self.0) & Self::ALL.0)
    }
}

impl std::ops::BitOr for InputModifiers {
    type Output = InputModifiers;
    fn bitor(self, rhs: InputModifiers) -> InputModifiers {
        InputModifiers(self.0 | rhs.0)
    }
}

/// Normalize legacy low modifier bits (Shift=1, Ctrl=2, Alt=4, Meta=8) to
/// Qt's high-bit flags so host/test events and QML shortcut strings compare
/// consistently.
pub fn normalize_modifiers(raw: u32) -> u32 {
    if raw & 0x1e00_0000 != 0 {
        return raw & (0x1e00_0000 | 0x2000_0000);
    }
    let mut out = 0;
    if raw & 1 != 0 {
        out |= InputModifiers::SHIFT.0;
    }
    if raw & 2 != 0 {
        out |= InputModifiers::CTRL.0;
    }
    if raw & 4 != 0 {
        out |= InputModifiers::ALT.0;
    }
    if raw & 8 != 0 {
        out |= InputModifiers::META.0;
    }
    out
}

// ---------------------------------------------------------------------------
// Persistent input state
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub(crate) struct MouseAreaRuntime {
    hovered: bool,
    contains_press: bool,
    pressed: bool,
    pressed_buttons: u8,
    press_world: (f64, f64),
    press_local: (f64, f64),
    press_ms: f64,
    last_mouse: Option<(f64, f64)>,
    drag_active: bool,
    drag_target: Option<ObjectId>,
    drag_start_target: (f64, f64),
    drag_allow_x: bool,
    drag_allow_y: bool,
    last_click_ms: Option<f64>,
    last_click_pos: (f64, f64),
    last_click_button: Option<PointerButton>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct HandlerRuntimeState {
    pressed: bool,
    active: bool,
    press_world: (f64, f64),
    press_local: (f64, f64),
    press_ms: f64,
    moved: bool,
    drag_active: bool,
    drag_target: Option<ObjectId>,
    drag_start_target: (f64, f64),
    last_tap_ms: Option<f64>,
    last_tap_pos: (f64, f64),
}

#[derive(Clone, Debug)]
pub(crate) struct ActivePointer {
    root: Option<ObjectId>,
    target: ObjectId,
    button: PointerButton,
    press_local: (f64, f64),
    handlers: Vec<ObjectId>,
}

#[derive(Clone, Debug)]
pub(crate) struct TouchTrack {
    root: Option<ObjectId>,
    x: f64,
    y: f64,
    modifiers: InputModifiers,
}

#[derive(Clone, Debug)]
struct FlickDrag {
    root: Option<ObjectId>,
    view: ObjectId,
    press_world: (f64, f64),
    start_content: (f64, f64),
    last_time: f64,
    velocity: (f64, f64),
}

#[derive(Clone, Debug)]
pub(crate) struct FlickInertia {
    root: Option<ObjectId>,
    view: ObjectId,
    velocity: (f64, f64),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct InputState {
    pointer: (f64, f64),
    buttons: u8,
    hovered_mouse_areas: BTreeSet<ObjectId>,
    hovered_hover_handlers: BTreeSet<ObjectId>,
    mouse_areas: BTreeMap<ObjectId, MouseAreaRuntime>,
    handlers: BTreeMap<ObjectId, HandlerRuntimeState>,
    active: Option<ActivePointer>,
    touches: BTreeMap<u64, TouchTrack>,
    last_clicks: BTreeMap<ObjectId, (f64, f64, PointerButton, f64)>,
    flick_drag: Option<FlickDrag>,
    pub(crate) flick_inertia: Option<FlickInertia>,
}

#[derive(Clone, Copy, Debug)]
struct HitItem {
    item: ObjectId,
    local_x: f64,
    local_y: f64,
}

fn is_handler_type(name: &str) -> bool {
    matches!(
        name,
        "HoverHandler" | "PointHandler" | "TapHandler" | "DragHandler" | "WheelHandler"
    )
}

fn is_button_control(name: &str) -> bool {
    matches!(
        name,
        "Button"
            | "ToolButton"
            | "CheckBox"
            | "RadioButton"
            | "Switch"
            | "ItemDelegate"
            | "TabButton"
            | "CheckDelegate"
            | "RadioDelegate"
            | "SwitchDelegate"
            | "SwipeDelegate"
            | "RoundButton"
            | "DelayButton"
            | "AbstractButton"
            | "DialogButton"
            | "MenuItem"
    )
}

fn is_slider_control(name: &str) -> bool {
    matches!(name, "Slider" | "RangeSlider")
}

fn is_text_input_control(name: &str) -> bool {
    matches!(name, "TextInput" | "TextField" | "TextArea")
}

fn is_control_type(name: &str) -> bool {
    is_button_control(name)
        || is_slider_control(name)
        || is_text_input_control(name)
        || matches!(name, "ComboBox" | "ScrollBar" | "SpinBox")
}

fn is_view_type(name: &str) -> bool {
    matches!(name, "Flickable" | "ListView" | "GridView")
}

fn is_hidden_child_type(name: &str) -> bool {
    matches!(
        name,
        "Shortcut"
            | "State"
            | "PropertyChanges"
            | "Transition"
            | "Timer"
            | "Connections"
            | "Binding"
            | "Keys"
            | "WheelEvent"
    ) || is_handler_type(name)
}

fn qt_key_from_name(name: &str) -> Option<u32> {
    let lower = name.trim().to_ascii_lowercase();
    let key = match lower.as_str() {
        "return" => 0x0100_0004,
        "enter" => 0x0100_0005,
        "escape" | "esc" => 0x0100_0000,
        "tab" => 0x0100_0001,
        "backtab" => 0x0100_0002,
        "backspace" => 0x0100_0003,
        "delete" | "del" => 0x0100_0007,
        "insert" | "ins" => 0x0100_0006,
        "home" => 0x0100_0010,
        "end" => 0x0100_0011,
        "left" => 0x0100_0012,
        "up" => 0x0100_0013,
        "right" => 0x0100_0014,
        "down" => 0x0100_0015,
        "pageup" | "page_up" => 0x0100_0016,
        "pagedown" | "page_down" => 0x0100_0017,
        "space" => 32,
        "plus" => '+' as u32,
        "minus" => '-' as u32,
        "f1" => 0x0100_0030,
        "f2" => 0x0100_0031,
        "f3" => 0x0100_0032,
        "f4" => 0x0100_0033,
        "f5" => 0x0100_0034,
        "f6" => 0x0100_0035,
        "f7" => 0x0100_0036,
        "f8" => 0x0100_0037,
        "f9" => 0x0100_0038,
        "f10" => 0x0100_0039,
        "f11" => 0x0100_003a,
        "f12" => 0x0100_003b,
        _ => {
            let mut chars = name.chars();
            let first = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            return Some(if first.is_ascii_lowercase() {
                first.to_ascii_uppercase() as u32
            } else {
                first as u32
            });
        }
    };
    Some(key)
}

/// Parse a Qt-style shortcut sequence into `(Qt key code, Qt modifiers)`.
pub fn parse_shortcut_sequence(sequence: &str) -> Option<(u32, u32)> {
    let trimmed = sequence.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (modifier_text, key_text) = if let Some(prefix) = trimmed.strip_suffix("++") {
        (prefix, "+")
    } else if let Some((prefix, key)) = trimmed.rsplit_once('+') {
        if key.is_empty() {
            return None;
        }
        (prefix, key)
    } else {
        ("", trimmed)
    };
    let mut modifiers = 0u32;
    if !modifier_text.trim().is_empty() {
        for token in modifier_text.split('+') {
            let token = token.trim().to_ascii_lowercase();
            match token.as_str() {
                "ctrl" | "control" => modifiers |= InputModifiers::CTRL.0,
                "shift" => modifiers |= InputModifiers::SHIFT.0,
                "alt" | "option" => modifiers |= InputModifiers::ALT.0,
                "meta" | "super" | "win" | "cmd" | "command" => {
                    modifiers |= InputModifiers::META.0
                }
                _ if token.is_empty() => {}
                _ => return None,
            }
        }
    }
    let key = qt_key_from_name(key_text)?;
    Some((key, modifiers))
}

// ---------------------------------------------------------------------------
// Engine input dispatch
// ---------------------------------------------------------------------------

impl Engine {
    fn input_value(&self, object: ObjectId, name: &str) -> Option<QmlValue> {
        self.get_property(object, name).ok()
    }

    fn input_number(&self, object: ObjectId, name: &str, fallback: f64) -> f64 {
        self.input_value(object, name)
            .and_then(|value| match value {
                QmlValue::Number(value) => Some(value),
                QmlValue::String(text) => text.trim().parse::<f64>().ok(),
                _ => None,
            })
            .filter(|value| value.is_finite())
            .unwrap_or(fallback)
    }

    fn input_bool(&self, object: ObjectId, name: &str, fallback: bool) -> bool {
        self.input_value(object, name)
            .map(|value| value.is_truthy())
            .unwrap_or(fallback)
    }

    fn input_string(&self, object: ObjectId, name: &str) -> String {
        self.input_value(object, name)
            .map(|value| value.to_js_string())
            .unwrap_or_default()
    }

    fn input_type(&self, object: ObjectId) -> &str {
        self.objects
            .get(&object)
            .map(|obj| obj.type_name.as_str())
            .unwrap_or("")
    }

    fn input_alive(&self, object: ObjectId) -> bool {
        self.objects
            .get(&object)
            .is_some_and(|obj| !obj.destroyed)
    }

    fn set_input_prop(&mut self, object: ObjectId, name: &str, value: QmlValue) {
        if !self.input_alive(object) {
            return;
        }
        if self.property_id(object, name).is_some() {
            let _ = self.set_property(object, name, value);
        } else if let Some(obj) = self.objects.get_mut(&object) {
            if obj.dynamic_properties.get(name) != Some(&value) {
                obj.dynamic_properties.insert(name.to_string(), value);
            }
        }
    }

    fn set_input_prop_f64(&mut self, object: ObjectId, name: &str, value: f64) {
        if value.is_finite() {
            self.set_input_prop(object, name, QmlValue::Number(value));
        }
    }

    fn set_input_prop_bool(&mut self, object: ObjectId, name: &str, value: bool) {
        self.set_input_prop(object, name, QmlValue::Bool(value));
    }

    fn emit_input_signal(&mut self, object: ObjectId, signal: &str, args: Vec<QmlValue>) {
        if self.input_alive(object) {
            let _ = self.emit_signal_now(object, signal, args);
        }
    }

    fn input_local_transform(&self, object: ObjectId) -> Affine2D {
        let Some(_) = self.objects.get(&object) else {
            return Affine2D::IDENTITY;
        };
        let x = self.input_number(object, "x", 0.0) as f32;
        let y = self.input_number(object, "y", 0.0) as f32;
        let mut width = self.input_number(object, "width", 0.0).max(0.0) as f32;
        if width <= 0.0 {
            width = self.input_number(object, "implicitWidth", 0.0).max(0.0) as f32;
        }
        let mut height = self.input_number(object, "height", 0.0).max(0.0) as f32;
        if height <= 0.0 {
            height = self.input_number(object, "implicitHeight", 0.0).max(0.0) as f32;
        }
        let scale = self.input_number(object, "scale", 1.0) as f32;
        let scale = if scale.is_finite() && scale != 0.0 {
            scale
        } else {
            1.0
        };
        let rotation = self.input_number(object, "rotation", 0.0) as f32;
        let origin = self.input_number(object, "transformOrigin", 0.0).round() as i64;
        let (ox, oy) = match origin {
            1 => (width * 0.5, 0.0),
            2 => (width, 0.0),
            3 => (0.0, height * 0.5),
            4 => (width * 0.5, height * 0.5),
            5 => (width, height * 0.5),
            6 => (0.0, height),
            7 => (width * 0.5, height),
            8 => (width, height),
            _ => (0.0, 0.0),
        };
        let mut m = Affine2D::rotate_deg(rotation)
            .mul(Affine2D::translate(ox, oy))
            .mul(Affine2D::scale(scale, scale))
            .mul(Affine2D::translate(-ox, -oy));
        if let Some(QmlValue::Array(entries)) = self.input_value(object, "transform") {
            for entry in entries {
                let Some(child) = entry.as_object() else {
                    continue;
                };
                match self.input_type(child) {
                    "Translate" => {
                        let tx = self.input_number(child, "x", 0.0) as f32;
                        let ty = self.input_number(child, "y", 0.0) as f32;
                        m = m.mul(Affine2D::translate(tx, ty));
                    }
                    "Scale" => {
                        let sx = self.input_number(child, "xScale", 1.0) as f32;
                        let sy = self.input_number(child, "yScale", 1.0) as f32;
                        m = m.mul(Affine2D::scale(sx, sy));
                    }
                    "Rotation" => {
                        let angle = self.input_number(child, "angle", 0.0) as f32;
                        m = m.mul(Affine2D::rotate_deg(angle));
                    }
                    _ => {}
                }
            }
        }
        Affine2D::translate(x, y).mul(m)
    }

    fn input_world_transform(&self, root: Option<ObjectId>, object: ObjectId) -> Affine2D {
        if root == Some(object) {
            return Affine2D::IDENTITY;
        }
        let mut chain = Vec::new();
        let mut cursor = Some(object);
        let mut guard = 0;
        while let Some(id) = cursor {
            guard += 1;
            if guard > 256 {
                break;
            }
            if root == Some(id) {
                break;
            }
            chain.push(id);
            cursor = self.objects.get(&id).and_then(|obj| obj.parent);
        }
        let mut transform = Affine2D::IDENTITY;
        for id in chain.into_iter().rev() {
            transform = transform.mul(self.input_local_transform(id));
        }
        transform
    }

    fn input_map_to_local(&self, root: Option<ObjectId>, object: ObjectId, x: f64, y: f64) -> Option<(f64, f64)> {
        let inv = self.input_world_transform(root, object).inverse()?;
        let point = inv.map_point(Point::new(x as f32, y as f32));
        Some((point.x as f64, point.y as f64))
    }

    fn input_item_size(&self, object: ObjectId) -> (f64, f64) {
        let mut width = self.input_number(object, "width", 0.0).max(0.0);
        if width <= 0.0 {
            width = self.input_number(object, "implicitWidth", 0.0).max(0.0);
        }
        let mut height = self.input_number(object, "height", 0.0).max(0.0);
        if height <= 0.0 {
            height = self.input_number(object, "implicitHeight", 0.0).max(0.0);
        }
        (width, height)
    }

    fn input_children_sorted(&self, object: ObjectId) -> Vec<ObjectId> {
        let Some(obj) = self.objects.get(&object) else {
            return Vec::new();
        };
        let mut kids: Vec<(f64, usize, ObjectId)> = obj
            .children
            .iter()
            .enumerate()
            .filter_map(|(index, child)| {
                let child_obj = self.objects.get(child)?;
                if child_obj.destroyed || is_hidden_child_type(&child_obj.type_name) {
                    return None;
                }
                let z = self.input_number(*child, "z", 0.0);
                Some((z, index, *child))
            })
            .collect();
        kids.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.1.cmp(&b.1))
        });
        kids.into_iter().map(|(_, _, id)| id).collect()
    }

    fn input_roots(&self, root: Option<ObjectId>) -> Vec<ObjectId> {
        if let Some(root) = root {
            if self.input_alive(root) {
                return vec![root];
            }
            return Vec::new();
        }
        if let Some(root) = self.root.filter(|id| self.input_alive(*id)) {
            return vec![root];
        }
        let mut roots: Vec<(f64, ObjectId)> = self
            .objects
            .values()
            .filter(|obj| !obj.destroyed && obj.parent.is_none())
            .filter(|obj| !is_hidden_child_type(&obj.type_name))
            .map(|obj| (self.input_number(obj.id, "z", 0.0), obj.id))
            .collect();
        roots.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.1.cmp(&b.1))
        });
        roots.into_iter().map(|(_, id)| id).collect()
    }

    fn input_hit_recurse(
        &self,
        root: Option<ObjectId>,
        object: ObjectId,
        world_x: f64,
        world_y: f64,
        out: &mut Vec<HitItem>,
        depth: usize,
    ) {
        if depth > 128 {
            return;
        }
        let Some(obj) = self.objects.get(&object) else {
            return;
        };
        if obj.destroyed {
            return;
        }
        if !self.input_bool(object, "visible", true) || !self.input_bool(object, "enabled", true) {
            return;
        }
        let world = self.input_world_transform(root, object);
        let Some(inv) = world.inverse() else {
            return;
        };
        let local = inv.map_point(Point::new(world_x as f32, world_y as f32));
        let (width, height) = self.input_item_size(object);
        let inside = local.x >= 0.0
            && local.y >= 0.0
            && (local.x as f64) < width
            && (local.y as f64) < height;
        if self.input_bool(object, "clip", false) && !inside {
            return;
        }
        let kids = self.input_children_sorted(object);
        let view_offset = if is_view_type(&obj.type_name) {
            (
                self.input_number(object, "contentX", 0.0),
                self.input_number(object, "contentY", 0.0),
            )
        } else {
            (0.0, 0.0)
        };
        for child in kids.into_iter().rev() {
            self.input_hit_recurse(
                root,
                child,
                world_x + view_offset.0,
                world_y + view_offset.1,
                out,
                depth + 1,
            );
        }
        if inside {
            out.push(HitItem {
                item: object,
                local_x: local.x as f64,
                local_y: local.y as f64,
            });
        }
    }

    fn input_hit_stack(&self, root: Option<ObjectId>, x: f64, y: f64) -> Vec<HitItem> {
        let mut out = Vec::new();
        let roots = self.input_roots(root);
        for root_id in roots.into_iter().rev() {
            self.input_hit_recurse(root, root_id, x, y, &mut out, 0);
        }
        out
    }

    /// Geometric hit test in window logical coordinates, returning the
    /// topmost visible/enabled item under `(x, y)`.
    pub fn hit_test(&self, x: f64, y: f64) -> Option<ObjectId> {
        self.hit_test_in(None, x, y)
    }

    pub fn hit_test_in(&self, root: Option<ObjectId>, x: f64, y: f64) -> Option<ObjectId> {
        self.input_hit_stack(root, x, y).first().map(|hit| hit.item)
    }

    fn attached_handlers(&self, item: ObjectId) -> Vec<ObjectId> {
        let Some(obj) = self.objects.get(&item) else {
            return Vec::new();
        };
        obj.children
            .iter()
            .copied()
            .filter(|child| {
                self.objects
                    .get(child)
                    .is_some_and(|c| !c.destroyed && is_handler_type(&c.type_name))
            })
            .collect()
    }

    fn handler_accepted_buttons(&self, handler: ObjectId, default: u32) -> u32 {
        self.input_number(handler, "acceptedButtons", default as f64).max(0.0) as u32
    }

    fn item_accepts_pointer(&self, item: ObjectId, button: PointerButton) -> bool {
        let type_name = self.input_type(item);
        if type_name == "MouseArea" {
            let accepted = self.input_number(item, "acceptedButtons", 1.0).max(0.0) as u32;
            return accepted & button.mask() != 0;
        }
        let handlers = self.attached_handlers(item);
        for handler in &handlers {
            let ht = self.input_type(*handler);
            let accepts = match ht {
                "TapHandler" | "PointHandler" | "DragHandler" => {
                    self.handler_accepted_buttons(*handler, 1) & button.mask() != 0
                }
                _ => false,
            };
            if accepts {
                return true;
            }
        }
        if (is_control_type(type_name) || is_view_type(type_name))
            && button == PointerButton::Left
        {
            return true;
        }
        false
    }

    fn pointer_target(&self, stack: &[HitItem], button: PointerButton) -> Option<HitItem> {
        for hit in stack {
            if self.item_accepts_pointer(hit.item, button) {
                return Some(*hit);
            }
        }
        None
    }

    fn wheel_target(&self, stack: &[HitItem]) -> Option<HitItem> {
        for hit in stack {
            let type_name = self.input_type(hit.item);
            if type_name == "MouseArea" {
                return Some(*hit);
            }
            if self
                .attached_handlers(hit.item)
                .iter()
                .any(|h| self.input_type(*h) == "WheelHandler")
            {
                return Some(*hit);
            }
            if is_control_type(type_name)
                && matches!(type_name, "Slider" | "ScrollBar" | "ComboBox" | "SpinBox")
            {
                return Some(*hit);
            }
            if is_view_type(type_name) {
                return Some(*hit);
            }
        }
        None
    }

    fn make_event_object(&mut self, type_name: &str, props: Vec<(String, QmlValue)>) -> ObjectId {
        let id = self.create_object(type_name, None);
        if let Some(obj) = self.objects.get_mut(&id) {
            for (name, value) in props {
                obj.add_property(name, PropertyKind::Var, value, false, false, None);
            }
        }
        id
    }

    fn mouse_signal_is_immediate(&self) -> bool {
        !self.geometry_active
            && self.signal_depth < 64
            && (self.js.is_some() || self.js_reentry.is_some())
    }

    fn emit_mouse_signal_event(
        &mut self,
        target: ObjectId,
        signal: &str,
        local_x: f64,
        local_y: f64,
        scene_x: f64,
        scene_y: f64,
        button: PointerButton,
        buttons: u8,
        modifiers: InputModifiers,
    ) -> bool {
        let props = vec![
            ("x".to_string(), QmlValue::Number(local_x)),
            ("y".to_string(), QmlValue::Number(local_y)),
            ("sceneX".to_string(), QmlValue::Number(scene_x)),
            ("sceneY".to_string(), QmlValue::Number(scene_y)),
            ("button".to_string(), QmlValue::Number(button.mask() as f64)),
            ("buttons".to_string(), QmlValue::Number(buttons as f64)),
            ("modifiers".to_string(), QmlValue::Number(modifiers.bits() as f64)),
            ("accepted".to_string(), QmlValue::Bool(true)),
        ];
        let event = self.make_event_object("MouseEvent", props);
        let immediate = self.mouse_signal_is_immediate();
        self.emit_input_signal(target, signal, vec![QmlValue::Object(event)]);
        let accepted = self.input_bool(event, "accepted", true);
        if immediate {
            self.destroy_object(event);
        }
        accepted
    }

    fn mouse_event_map(
        &self,
        local_x: f64,
        local_y: f64,
        scene_x: f64,
        scene_y: f64,
        button: PointerButton,
        buttons: u8,
        modifiers: InputModifiers,
    ) -> QmlValue {
        let mut map = BTreeMap::new();
        map.insert("x".into(), QmlValue::Number(local_x));
        map.insert("y".into(), QmlValue::Number(local_y));
        map.insert("sceneX".into(), QmlValue::Number(scene_x));
        map.insert("sceneY".into(), QmlValue::Number(scene_y));
        map.insert("button".into(), QmlValue::Number(button.mask() as f64));
        map.insert("buttons".into(), QmlValue::Number(buttons as f64));
        map.insert("modifiers".into(), QmlValue::Number(modifiers.bits() as f64));
        map.insert("accepted".into(), QmlValue::Bool(true));
        QmlValue::Map(map)
    }

    fn pointer_event_map(
        &self,
        local_x: f64,
        local_y: f64,
        scene_x: f64,
        scene_y: f64,
        buttons: u32,
        modifiers: InputModifiers,
    ) -> QmlValue {
        let mut map = BTreeMap::new();
        map.insert("x".into(), QmlValue::Number(local_x));
        map.insert("y".into(), QmlValue::Number(local_y));
        map.insert("sceneX".into(), QmlValue::Number(scene_x));
        map.insert("sceneY".into(), QmlValue::Number(scene_y));
        map.insert("buttons".into(), QmlValue::Number(buttons as f64));
        map.insert("modifiers".into(), QmlValue::Number(modifiers.bits() as f64));
        map.insert("accepted".into(), QmlValue::Bool(true));
        QmlValue::Map(map)
    }

    fn update_hover_state(&mut self, root: Option<ObjectId>, x: f64, y: f64) {
        let stack = self.input_hit_stack(root, x, y);
        let mut new_ma: Vec<(ObjectId, f64, f64)> = Vec::new();
        let mut new_hover_handlers: Vec<(ObjectId, ObjectId, f64, f64)> = Vec::new();
        let mut seen_ma = BTreeSet::new();
        for hit in &stack {
            let type_name = self.input_type(hit.item);
            if type_name == "MouseArea" && seen_ma.insert(hit.item) {
                new_ma.push((hit.item, hit.local_x, hit.local_y));
            }
            for handler in self.attached_handlers(hit.item) {
                if self.input_type(handler) == "HoverHandler" {
                    new_hover_handlers.push((handler, hit.item, hit.local_x, hit.local_y));
                }
            }
        }
        let new_ma_ids: BTreeSet<ObjectId> = new_ma.iter().map(|(id, _, _)| *id).collect();
        let new_hover_ids: BTreeSet<ObjectId> =
            new_hover_handlers.iter().map(|(id, _, _, _)| *id).collect();
        let old_ma = self.input_state.hovered_mouse_areas.clone();
        let old_hover = self.input_state.hovered_hover_handlers.clone();

        for (obj, lx, ly) in &new_ma {
            let was = old_ma.contains(obj);
            let mut rt = self
                .input_state
                .mouse_areas
                .get(obj)
                .cloned()
                .unwrap_or_default();
            let hover_enabled = self.input_bool(*obj, "hoverEnabled", false);
            let moved = rt.last_mouse != Some((*lx, *ly));
            rt.hovered = true;
            rt.last_mouse = Some((*lx, *ly));
            self.input_state.mouse_areas.insert(*obj, rt);
            self.set_input_prop_bool(*obj, "containsMouse", true);
            self.set_input_prop_f64(*obj, "mouseX", *lx);
            self.set_input_prop_f64(*obj, "mouseY", *ly);
            if !was {
                if hover_enabled {
                    let map = self.pointer_event_map(
                        *lx,
                        *ly,
                        x,
                        y,
                        self.input_state.buttons as u32,
                        InputModifiers::NONE,
                    );
                    self.emit_input_signal(*obj, "entered", vec![map]);
                }
            } else if moved && hover_enabled {
                let map = self.pointer_event_map(
                    *lx,
                    *ly,
                    x,
                    y,
                    self.input_state.buttons as u32,
                    InputModifiers::NONE,
                );
                self.emit_input_signal(*obj, "positionChanged", vec![map]);
            }
        }
        let mut exited: Vec<ObjectId> = old_ma.difference(&new_ma_ids).copied().collect();
        exited.sort();
        for obj in exited {
            let mut rt = self
                .input_state
                .mouse_areas
                .get(&obj)
                .cloned()
                .unwrap_or_default();
            let hover_enabled = self.input_bool(obj, "hoverEnabled", false);
            rt.hovered = false;
            self.input_state.mouse_areas.insert(obj, rt);
            self.set_input_prop_bool(obj, "containsMouse", false);
            if hover_enabled {
                let map = self.pointer_event_map(0.0, 0.0, x, y, 0, InputModifiers::NONE);
                self.emit_input_signal(obj, "exited", vec![map]);
            }
        }
        for (handler, parent, lx, ly) in &new_hover_handlers {
            let was = old_hover.contains(handler);
            self.set_input_prop_bool(*handler, "active", true);
            self.set_input_prop_bool(*handler, "hovered", true);
            let mut map = BTreeMap::new();
            map.insert("x".into(), QmlValue::Number(*lx));
            map.insert("y".into(), QmlValue::Number(*ly));
            map.insert("sceneX".into(), QmlValue::Number(x));
            map.insert("sceneY".into(), QmlValue::Number(y));
            self.set_input_prop(*handler, "point", QmlValue::Map(map));
            if !was {
                let _ = parent;
                self.emit_input_signal(*handler, "pointChanged", vec![]);
            }
        }
        let mut hover_exited: Vec<ObjectId> =
            old_hover.difference(&new_hover_ids).copied().collect();
        hover_exited.sort();
        for handler in hover_exited {
            self.set_input_prop_bool(handler, "hovered", false);
            self.set_input_prop_bool(handler, "active", false);
            self.emit_input_signal(handler, "pointChanged", Vec::new());
        }
        self.input_state.hovered_mouse_areas = new_ma_ids;
        self.input_state.hovered_hover_handlers = new_hover_ids;
    }

    fn clear_hover_state(&mut self) {
        let old_ma: Vec<ObjectId> = self
            .input_state
            .hovered_mouse_areas
            .iter()
            .copied()
            .collect();
        let old_hover: Vec<ObjectId> = self
            .input_state
            .hovered_hover_handlers
            .iter()
            .copied()
            .collect();
        for obj in old_ma {
            let mut rt = self
                .input_state
                .mouse_areas
                .get(&obj)
                .cloned()
                .unwrap_or_default();
            let hover_enabled = self.input_bool(obj, "hoverEnabled", false);
            rt.hovered = false;
            self.input_state.mouse_areas.insert(obj, rt);
            self.set_input_prop_bool(obj, "containsMouse", false);
            if hover_enabled {
                let map = self.pointer_event_map(0.0, 0.0, 0.0, 0.0, 0, InputModifiers::NONE);
                self.emit_input_signal(obj, "exited", vec![map]);
            }
        }
        for handler in old_hover {
            self.set_input_prop_bool(handler, "hovered", false);
            self.set_input_prop_bool(handler, "active", false);
        }
        self.input_state.hovered_mouse_areas.clear();
        self.input_state.hovered_hover_handlers.clear();
    }

    // ------------------------------------------------------------------
    // Pointer API
    // ------------------------------------------------------------------

    pub fn pointer_position(&self) -> (f64, f64) {
        self.input_state.pointer
    }

    pub fn pointer_leave(&mut self) {
        self.pointer_leave_in(None);
    }

    pub fn pointer_leave_in(&mut self, root: Option<ObjectId>) {
        self.flush();
        let _ = root;
        self.clear_hover_state();
        self.flush();
    }

    pub fn mouse_press(&mut self, x: f64, y: f64, button: PointerButton, modifiers: InputModifiers) -> bool {
        self.mouse_press_in(None, x, y, button, modifiers)
    }

    pub fn mouse_press_in(
        &mut self,
        root: Option<ObjectId>,
        x: f64,
        y: f64,
        button: PointerButton,
        modifiers: InputModifiers,
    ) -> bool {
        self.flush();
        self.input_state.pointer = (x, y);
        self.update_hover_state(root, x, y);
        let stack = self.input_hit_stack(root, x, y);
        let Some(target) = self.pointer_target(&stack, button) else {
            self.input_state.pointer = (x, y);
            self.flush();
            return false;
        };
        let type_name = self.input_type(target.item).to_string();
        let mut handlers = Vec::new();
        if type_name != "MouseArea" {
            for handler in self.attached_handlers(target.item) {
                let ht = self.input_type(handler);
                let accepts = match ht {
                    "TapHandler" | "PointHandler" | "DragHandler" => {
                        self.handler_accepted_buttons(handler, 1) & button.mask() != 0
                    }
                    _ => false,
                };
                if accepts {
                    handlers.push(handler);
                }
            }
        }
        self.input_state.active = Some(ActivePointer {
            root,
            target: target.item,
            button,
            press_local: (target.local_x, target.local_y),
            handlers: handlers.clone(),
        });
        self.input_state.buttons |= button.bit();

        if type_name == "MouseArea" {
            let accepted = self.input_number(target.item, "acceptedButtons", 1.0).max(0.0) as u32;
            if accepted & button.mask() != 0 {
                self.mouse_area_press(
                    target.item,
                    root,
                    x,
                    y,
                    target.local_x,
                    target.local_y,
                    button,
                    modifiers,
                );
            }
        } else if !handlers.is_empty() {
            for handler in handlers {
                self.pointer_handler_press(
                    handler,
                    target.item,
                    root,
                    x,
                    y,
                    target.local_x,
                    target.local_y,
                    button,
                    modifiers,
                );
            }
        } else if is_view_type(&type_name) {
            self.begin_flick_drag(root, target.item, x, y);
        } else if is_control_type(&type_name) {
            self.control_press(target.item, &type_name, target.local_x, target.local_y);
        }

        self.flush();
        true
    }

    fn mouse_area_press(
        &mut self,
        object: ObjectId,
        root: Option<ObjectId>,
        x: f64,
        y: f64,
        lx: f64,
        ly: f64,
        button: PointerButton,
        modifiers: InputModifiers,
    ) {
        let mut rt = self
            .input_state
            .mouse_areas
            .get(&object)
            .cloned()
            .unwrap_or_default();
        rt.pressed = true;
        rt.contains_press = true;
        rt.pressed_buttons |= button.bit();
        rt.press_world = (x, y);
        rt.press_local = (lx, ly);
        rt.press_ms = self.clock_ms;
        rt.drag_active = false;
        rt.drag_target = None;
        if let Some(group) = self.group_object(object, "drag") {
            if let Ok(QmlValue::Object(target)) = self.get_property(group, "target") {
                if self.input_alive(target) {
                    let tx = self.input_number(target, "x", 0.0);
                    let ty = self.input_number(target, "y", 0.0);
                    rt.drag_target = Some(target);
                    rt.drag_start_target = (tx, ty);
                }
            }
        }
        self.input_state.mouse_areas.insert(object, rt);
        let _ = root;
        self.set_input_prop_bool(object, "pressed", true);
        self.set_input_prop_bool(object, "containsPress", true);
        let pressed_buttons = self
            .input_state
            .mouse_areas
            .get(&object)
            .map(|rt| rt.pressed_buttons)
            .unwrap_or(button.bit());
        self.set_input_prop_f64(object, "pressedButtons", pressed_buttons as f64);
        self.set_input_prop_f64(object, "mouseX", lx);
        self.set_input_prop_f64(object, "mouseY", ly);
        let _ = self.emit_mouse_signal_event(
            object,
            "pressed",
            lx,
            ly,
            x,
            y,
            button,
            pressed_buttons,
            modifiers,
        );
    }

    fn mouse_area_move(
        &mut self,
        object: ObjectId,
        root: Option<ObjectId>,
        x: f64,
        y: f64,
        modifiers: InputModifiers,
    ) {
        let Some(mut rt) = self.input_state.mouse_areas.get(&object).cloned() else {
            return;
        };
        if !rt.pressed && !rt.hovered {
            return;
        }
        let Some((lx, ly)) = self.input_map_to_local(root, object, x, y) else {
            return;
        };
        let hover_enabled = self.input_bool(object, "hoverEnabled", false);
        let moved = rt.last_mouse != Some((lx, ly));
        if moved && (hover_enabled || rt.pressed) {
            rt.last_mouse = Some((lx, ly));
            self.input_state.mouse_areas.insert(object, rt.clone());
            self.set_input_prop_f64(object, "mouseX", lx);
            self.set_input_prop_f64(object, "mouseY", ly);
            let map = self.mouse_event_map(
                lx,
                ly,
                x,
                y,
                PointerButton::Left,
                rt.pressed_buttons,
                modifiers,
            );
            self.emit_input_signal(object, "positionChanged", vec![map]);
        }
        if !rt.pressed {
            return;
        }
        let threshold = self
            .group_object(object, "drag")
            .map(|g| self.input_number(g, "threshold", 10.0))
            .unwrap_or(10.0)
            .max(0.0);
        let dx_world = x - rt.press_world.0;
        let dy_world = y - rt.press_world.1;
        let dist = (dx_world * dx_world + dy_world * dy_world).sqrt();
        if !rt.drag_active {
            if dist >= threshold && !rt.drag_target.is_none() {
                let axis = self
                    .group_object(object, "drag")
                    .map(|g| self.input_number(g, "axis", 3.0).round() as i64)
                    .unwrap_or(3);
                rt.drag_allow_x = axis == 0 || axis == 1 || axis == 3;
                rt.drag_allow_y = axis == 0 || axis == 2 || axis == 3;
                if !rt.drag_allow_x && !rt.drag_allow_y {
                    rt.drag_allow_x = true;
                    rt.drag_allow_y = true;
                }
                rt.drag_active = true;
                if let Some(group) = self.group_object(object, "drag") {
                    self.set_input_prop_bool(group, "active", true);
                }
                let map = self.mouse_event_map(
                    lx,
                    ly,
                    x,
                    y,
                    PointerButton::Left,
                    rt.pressed_buttons,
                    modifiers,
                );
                self.emit_input_signal(object, "dragStarted", vec![map]);
                self.input_state.mouse_areas.insert(object, rt.clone());
            } else {
                self.input_state.mouse_areas.insert(object, rt);
                return;
            }
        }
        if !rt.drag_active {
            return;
        }
        let Some(target) = rt.drag_target.filter(|id| self.input_alive(*id)) else {
            self.input_state.mouse_areas.insert(object, rt);
            return;
        };
        let parent = self.parent(target);
        let parent_world = parent
            .map(|p| self.input_world_transform(root, p))
            .unwrap_or(Affine2D::IDENTITY);
        let p0 = parent_world
            .map_point_inverse(Point::new(rt.press_world.0 as f32, rt.press_world.1 as f32))
            .map(|p| (p.x as f64, p.y as f64))
            .unwrap_or(rt.press_world);
        let p1 = parent_world
            .map_point_inverse(Point::new(x as f32, y as f32))
            .map(|p| (p.x as f64, p.y as f64))
            .unwrap_or((x, y));
        let mut dx = if rt.drag_allow_x { p1.0 - p0.0 } else { 0.0 };
        let mut dy = if rt.drag_allow_y { p1.1 - p0.1 } else { 0.0 };
        let mut new_x = rt.drag_start_target.0 + dx;
        let mut new_y = rt.drag_start_target.1 + dy;
        if let Some(group) = self.group_object(object, "drag") {
            if let Some(min_x) = self.input_value(group, "minimumX").and_then(|v| v.as_f64()) {
                if new_x < min_x {
                    dx += min_x - new_x;
                    new_x = min_x;
                }
            }
            if let Some(max_x) = self.input_value(group, "maximumX").and_then(|v| v.as_f64()) {
                if new_x > max_x {
                    dx += max_x - new_x;
                    new_x = max_x;
                }
            }
            if let Some(min_y) = self.input_value(group, "minimumY").and_then(|v| v.as_f64()) {
                if new_y < min_y {
                    dy += min_y - new_y;
                    new_y = min_y;
                }
            }
            if let Some(max_y) = self.input_value(group, "maximumY").and_then(|v| v.as_f64()) {
                if new_y > max_y {
                    dy += max_y - new_y;
                    new_y = max_y;
                }
            }
        }
        self.set_input_prop_f64(target, "x", new_x);
        self.set_input_prop_f64(target, "y", new_y);
        let mut map = BTreeMap::new();
        map.insert("x".into(), QmlValue::Number(lx));
        map.insert("y".into(), QmlValue::Number(ly));
        map.insert("dx".into(), QmlValue::Number(dx));
        map.insert("dy".into(), QmlValue::Number(dy));
        self.emit_input_signal(object, "dragUpdated", vec![QmlValue::Map(map)]);
        self.input_state.mouse_areas.insert(object, rt);
    }

    fn mouse_area_release(
        &mut self,
        object: ObjectId,
        root: Option<ObjectId>,
        x: f64,
        y: f64,
        button: PointerButton,
        modifiers: InputModifiers,
    ) {
        let Some(mut rt) = self.input_state.mouse_areas.get(&object).cloned() else {
            return;
        };
        if !rt.pressed {
            return;
        }
        rt.pressed = false;
        rt.contains_press = false;
        rt.pressed_buttons &= !button.bit();
        let was_drag = rt.drag_active;
        if was_drag {
            rt.drag_active = false;
            if let Some(group) = self.group_object(object, "drag") {
                self.set_input_prop_bool(group, "active", false);
            }
        }
        let (lx, ly) = self
            .input_map_to_local(root, object, x, y)
            .unwrap_or((rt.press_local.0, rt.press_local.1));
        let (width, height) = self.input_item_size(object);
        let inside = lx >= 0.0 && ly >= 0.0 && lx < width && ly < height;
        self.set_input_prop_bool(object, "pressed", false);
        self.set_input_prop_bool(object, "containsPress", false);
        self.set_input_prop_f64(object, "pressedButtons", rt.pressed_buttons as f64);
        self.set_input_prop_f64(object, "mouseX", lx);
        self.set_input_prop_f64(object, "mouseY", ly);
        if was_drag {
            let _ = self.emit_mouse_signal_event(
                object,
                "dragFinished",
                lx,
                ly,
                x,
                y,
                button,
                rt.pressed_buttons,
                modifiers,
            );
        }
        let _ = self.emit_mouse_signal_event(
            object,
            "released",
            lx,
            ly,
            x,
            y,
            button,
            rt.pressed_buttons,
            modifiers,
        );
        if inside {
            let is_double = rt.last_click_button == Some(button)
                && rt
                    .last_click_ms
                    .is_some_and(|t| self.clock_ms - t <= 400.0)
                && {
                    let dx = rt.last_click_pos.0 - x;
                    let dy = rt.last_click_pos.1 - y;
                    (dx * dx + dy * dy).sqrt() <= 8.0
                };
            let clicked_accepted = self.emit_mouse_signal_event(
                object,
                "clicked",
                lx,
                ly,
                x,
                y,
                button,
                rt.pressed_buttons,
                modifiers,
            );
            if is_double {
                let _ = self.emit_mouse_signal_event(
                    object,
                    "doubleClicked",
                    lx,
                    ly,
                    x,
                    y,
                    button,
                    rt.pressed_buttons,
                    modifiers,
                );
                rt.last_click_ms = None;
            } else {
                rt.last_click_ms = Some(self.clock_ms);
                rt.last_click_pos = (x, y);
                rt.last_click_button = Some(button);
            }
            let propagate = self.input_bool(object, "propagateComposedEvents", false)
                && !self.input_bool(object, "preventStealing", false)
                && !clicked_accepted;
            if propagate {
                let stack = self.input_hit_stack(root, x, y);
                let mut passed = false;
                for hit in stack {
                    if hit.item == object {
                        passed = true;
                        continue;
                    }
                    if !passed {
                        continue;
                    }
                    if self.input_type(hit.item) == "MouseArea" {
                        let (w, h) = self.input_item_size(hit.item);
                        if hit.local_x >= 0.0
                            && hit.local_y >= 0.0
                            && hit.local_x < w
                            && hit.local_y < h
                        {
                            let _ = self.emit_mouse_signal_event(
                                hit.item,
                                "clicked",
                                hit.local_x,
                                hit.local_y,
                                x,
                                y,
                                button,
                                0,
                                modifiers,
                            );
                        }
                    }
                }
            }
        }
        self.input_state.mouse_areas.insert(object, rt);
    }

    fn mouse_area_cancel(&mut self, object: ObjectId, modifiers: InputModifiers) {
        let Some(mut rt) = self.input_state.mouse_areas.get(&object).cloned() else {
            return;
        };
        if !rt.pressed {
            return;
        }
        let was_drag = rt.drag_active;
        rt.pressed = false;
        rt.contains_press = false;
        rt.pressed_buttons = 0;
        rt.drag_active = false;
        if was_drag {
            if let Some(group) = self.group_object(object, "drag") {
                self.set_input_prop_bool(group, "active", false);
            }
        }
        self.set_input_prop_bool(object, "pressed", false);
        self.set_input_prop_bool(object, "containsPress", false);
        self.set_input_prop_f64(object, "pressedButtons", 0.0);
        let map = self.mouse_event_map(
            rt.press_local.0,
            rt.press_local.1,
            rt.press_world.0,
            rt.press_world.1,
            PointerButton::Left,
            0,
            modifiers,
        );
        self.emit_input_signal(object, "canceled", vec![map.clone()]);
        if was_drag {
            self.emit_input_signal(object, "dragFinished", vec![map]);
        }
        self.input_state.mouse_areas.insert(object, rt);
    }

    pub fn mouse_move(&mut self, x: f64, y: f64, buttons: u32, modifiers: InputModifiers) -> bool {
        self.mouse_move_in(None, x, y, buttons, modifiers)
    }

    pub fn mouse_move_in(
        &mut self,
        root: Option<ObjectId>,
        x: f64,
        y: f64,
        buttons: u32,
        modifiers: InputModifiers,
    ) -> bool {
        self.flush();
        self.input_state.pointer = (x, y);
        self.input_state.buttons = buttons as u8;
        self.update_hover_state(root, x, y);
        let active = self.input_state.active.clone();
        let mut handled = false;
        if let Some(active) = active {
            let active_root = active.root.or(root);
            let type_name = self.input_type(active.target).to_string();
            if is_view_type(&type_name) {
                self.flick_drag_move(active.target, x, y);
                handled = true;
            } else if type_name == "MouseArea" {
                self.mouse_area_move(active.target, active_root, x, y, modifiers);
                handled = true;
            } else {
                for handler in &active.handlers {
                    self.pointer_handler_move(
                        *handler,
                        active.target,
                        active_root,
                        x,
                        y,
                        modifiers,
                    );
                    handled = true;
                }
                if active.handlers.is_empty() && is_control_type(&type_name) {
                    let (lx, ly) = self
                        .input_map_to_local(active_root, active.target, x, y)
                        .unwrap_or((x, y));
                    if is_slider_control(&type_name) {
                        self.update_slider_from_pointer(active.target, lx, ly);
                        handled = true;
                    } else if is_button_control(&type_name) {
                        let (w, h) = self.input_item_size(active.target);
                        let inside = lx >= 0.0 && ly >= 0.0 && lx < w && ly < h;
                        self.set_input_prop_bool(active.target, "pressed", inside);
                        self.set_input_prop_bool(active.target, "down", inside);
                        handled = true;
                    }
                }
            }
        }
        if handled || !self.input_state.hovered_mouse_areas.is_empty() {
            handled = true;
        }
        self.flush();
        handled
    }

    pub fn hover(&mut self, x: f64, y: f64) -> bool {
        self.hover_in(None, x, y)
    }

    pub fn hover_in(&mut self, root: Option<ObjectId>, x: f64, y: f64) -> bool {
        self.flush();
        self.input_state.pointer = (x, y);
        self.update_hover_state(root, x, y);
        let handled = !self.input_state.hovered_mouse_areas.is_empty()
            || !self.input_state.hovered_hover_handlers.is_empty();
        self.flush();
        handled
    }

    pub fn mouse_release(
        &mut self,
        x: f64,
        y: f64,
        button: PointerButton,
        modifiers: InputModifiers,
    ) -> bool {
        self.mouse_release_in(None, x, y, button, modifiers)
    }

    pub fn mouse_release_in(
        &mut self,
        root: Option<ObjectId>,
        x: f64,
        y: f64,
        button: PointerButton,
        modifiers: InputModifiers,
    ) -> bool {
        self.flush();
        self.input_state.pointer = (x, y);
        self.update_hover_state(root, x, y);
        let Some(active) = self.input_state.active.clone() else {
            self.flush();
            return false;
        };
        if active.button != button {
            self.flush();
            return false;
        }
        self.input_state.active = None;
        self.input_state.buttons &= !button.bit();
        let active_root = active.root.or(root);
        let type_name = self.input_type(active.target).to_string();
        let (lx, ly) = self
            .input_map_to_local(active_root, active.target, x, y)
            .unwrap_or((active.press_local.0, active.press_local.1));
        let (width, height) = self.input_item_size(active.target);
        let inside = lx >= 0.0 && ly >= 0.0 && lx < width && ly < height;
        if is_view_type(&type_name) {
            self.flick_release(active.target);
        } else if type_name == "MouseArea" {
            self.mouse_area_release(active.target, active_root, x, y, button, modifiers);
        } else if !active.handlers.is_empty() {
            for handler in &active.handlers {
                self.pointer_handler_release(
                    *handler,
                    active.target,
                    active_root,
                    x,
                    y,
                    lx,
                    ly,
                    button,
                    inside,
                    modifiers,
                );
            }
        } else if is_control_type(&type_name) {
            self.control_release(active.target, &type_name, lx, ly, inside, x, y, button);
        }
        self.flush();
        true
    }

    pub fn tap(&mut self, x: f64, y: f64, button: PointerButton, modifiers: InputModifiers) -> bool {
        self.tap_in(None, x, y, button, modifiers)
    }

    pub fn tap_in(
        &mut self,
        root: Option<ObjectId>,
        x: f64,
        y: f64,
        button: PointerButton,
        modifiers: InputModifiers,
    ) -> bool {
        let pressed = self.mouse_press_in(root, x, y, button, modifiers);
        let released = self.mouse_release_in(root, x, y, button, modifiers);
        pressed || released
    }

    pub fn wheel(
        &mut self,
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
        modifiers: InputModifiers,
    ) -> bool {
        self.wheel_in(None, x, y, delta_x, delta_y, modifiers)
    }

    pub fn wheel_in(
        &mut self,
        root: Option<ObjectId>,
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
        modifiers: InputModifiers,
    ) -> bool {
        self.flush();
        self.input_state.pointer = (x, y);
        let stack = self.input_hit_stack(root, x, y);
        let Some(target) = self.wheel_target(&stack) else {
            self.flush();
            return false;
        };
        let mut angle = BTreeMap::new();
        angle.insert("x".into(), QmlValue::Number(delta_x));
        angle.insert("y".into(), QmlValue::Number(delta_y));
        let mut wheel_map = BTreeMap::new();
        wheel_map.insert("x".into(), QmlValue::Number(target.local_x));
        wheel_map.insert("y".into(), QmlValue::Number(target.local_y));
        wheel_map.insert("sceneX".into(), QmlValue::Number(x));
        wheel_map.insert("sceneY".into(), QmlValue::Number(y));
        wheel_map.insert("angleDelta".into(), QmlValue::Map(angle.clone()));
        wheel_map.insert("pixelDelta".into(), QmlValue::Map(angle));
        wheel_map.insert("modifiers".into(), QmlValue::Number(modifiers.bits() as f64));
        wheel_map.insert("accepted".into(), QmlValue::Bool(true));
        let wheel_value = QmlValue::Map(wheel_map);
        let type_name = self.input_type(target.item).to_string();
        if type_name == "MouseArea" {
            self.emit_input_signal(target.item, "wheel", vec![wheel_value]);
        } else if type_name == "Slider" {
            if delta_y != 0.0 {
                let _ = self.invoke(target.item, "increase", vec![]);
            }
        } else if type_name == "ComboBox" {
            if delta_y < 0.0 {
                let _ = self.invoke(target.item, "incrementCurrentIndex", vec![]);
            } else if delta_y > 0.0 {
                let _ = self.invoke(target.item, "decrementCurrentIndex", vec![]);
            }
        } else if is_view_type(&type_name) {
            self.flick_wheel(target.item, delta_x, delta_y);
        } else {
            for handler in self.attached_handlers(target.item) {
                if self.input_type(handler) == "WheelHandler" {
                    let mut point = BTreeMap::new();
                    point.insert("x".into(), QmlValue::Number(target.local_x));
                    point.insert("y".into(), QmlValue::Number(target.local_y));
                    self.set_input_prop(handler, "point", QmlValue::Map(point));
                    self.set_input_prop_bool(handler, "active", true);
                    self.emit_input_signal(handler, "wheel", vec![wheel_value.clone()]);
                }
            }
        }
        self.flush();
        true
    }

    // ------------------------------------------------------------------
    // Touch API
    // ------------------------------------------------------------------

    pub fn touch_begin(
        &mut self,
        id: u64,
        x: f64,
        y: f64,
        modifiers: InputModifiers,
    ) -> bool {
        self.touch_begin_in(None, id, x, y, modifiers)
    }

    pub fn touch_begin_in(
        &mut self,
        root: Option<ObjectId>,
        id: u64,
        x: f64,
        y: f64,
        modifiers: InputModifiers,
    ) -> bool {
        self.input_state.touches.insert(
            id,
            TouchTrack {
                root,
                x,
                y,
                modifiers,
            },
        );
        if self.input_state.touches.len() > 1 && self.input_state.active.is_some() {
            return true;
        }
        self.mouse_press_in(root, x, y, PointerButton::Left, modifiers)
    }

    pub fn touch_update(
        &mut self,
        id: u64,
        x: f64,
        y: f64,
        modifiers: InputModifiers,
    ) -> bool {
        let root = if let Some(track) = self.input_state.touches.get_mut(&id) {
            track.x = x;
            track.y = y;
            track.modifiers = modifiers;
            track.root
        } else {
            None
        };
        self.mouse_move_in(root, x, y, PointerButton::Left.mask(), modifiers)
    }

    pub fn touch_end(&mut self, id: u64) -> bool {
        let Some(track) = self.input_state.touches.remove(&id) else {
            return false;
        };
        if self.input_state.touches.is_empty() {
            self.mouse_release_in(
                track.root,
                track.x,
                track.y,
                PointerButton::Left,
                track.modifiers,
            )
        } else {
            false
        }
    }

    pub fn touch_cancel(&mut self) -> bool {
        let had_touches = !self.input_state.touches.is_empty();
        self.input_state.touches.clear();
        let active = self.input_state.active.take();
        self.input_state.buttons = 0;
        let Some(active) = active else {
            return had_touches;
        };
        let type_name = self.input_type(active.target).to_string();
        if type_name == "MouseArea" {
            self.mouse_area_cancel(active.target, InputModifiers::NONE);
        } else {
            for handler in &active.handlers {
                self.set_input_prop_bool(*handler, "pressed", false);
                self.set_input_prop_bool(*handler, "active", false);
                self.emit_input_signal(*handler, "canceled", Vec::new());
            }
            if is_control_type(&type_name) {
                if let Some(rt) = self.input_state.mouse_areas.get_mut(&active.target) {
                    rt.pressed = false;
                }
                self.set_input_prop_bool(active.target, "pressed", false);
                self.set_input_prop_bool(active.target, "down", false);
            }
        }
        self.flush();
        true
    }

    // ------------------------------------------------------------------
    // Pointer handlers
    // ------------------------------------------------------------------

    fn pointer_handler_press(
        &mut self,
        handler: ObjectId,
        parent: ObjectId,
        root: Option<ObjectId>,
        x: f64,
        y: f64,
        lx: f64,
        ly: f64,
        button: PointerButton,
        modifiers: InputModifiers,
    ) {
        let ht = self.input_type(handler).to_string();
        let mut rt = self
            .input_state
            .handlers
            .get(&handler)
            .cloned()
            .unwrap_or_default();
        rt.pressed = true;
        rt.press_world = (x, y);
        rt.press_local = (lx, ly);
        rt.press_ms = self.clock_ms;
        rt.moved = false;
        rt.drag_active = false;
        if ht == "DragHandler" {
            let target = self
                .input_value(handler, "target")
                .and_then(|v| v.as_object())
                .filter(|id| self.input_alive(*id))
                .unwrap_or(parent);
            let tx = self.input_number(target, "x", 0.0);
            let ty = self.input_number(target, "y", 0.0);
            rt.drag_target = Some(target);
            rt.drag_start_target = (tx, ty);
        }
        self.input_state.handlers.insert(handler, rt);
        let _ = root;
        match ht.as_str() {
            "TapHandler" => {
                self.set_input_prop_bool(handler, "pressed", true);
                self.set_input_prop_bool(handler, "active", true);
                self.set_handler_point(handler, lx, ly, x, y);
                self.emit_input_signal(
                    handler,
                    "pressed",
                    vec![self.pointer_event_map(
                        lx,
                        ly,
                        x,
                        y,
                        button.mask(),
                        modifiers,
                    )],
                );
            }
            "PointHandler" => {
                self.set_input_prop_bool(handler, "pressed", true);
                self.set_input_prop_bool(handler, "active", true);
                self.set_handler_point(handler, lx, ly, x, y);
                self.emit_input_signal(
                    handler,
                    "pressed",
                    vec![self.pointer_event_map(
                        lx,
                        ly,
                        x,
                        y,
                        button.mask(),
                        modifiers,
                    )],
                );
            }
            "DragHandler" => {
                self.set_input_prop_bool(handler, "pressed", true);
                self.set_input_prop_bool(handler, "active", false);
                let mut translation = BTreeMap::new();
                translation.insert("x".into(), QmlValue::Number(0.0));
                translation.insert("y".into(), QmlValue::Number(0.0));
                self.set_input_prop(handler, "translation", QmlValue::Map(translation));
                self.set_handler_point(handler, lx, ly, x, y);
            }
            _ => {}
        }
    }

    fn set_handler_point(&mut self, handler: ObjectId, lx: f64, ly: f64, sx: f64, sy: f64) {
        let mut point = BTreeMap::new();
        point.insert("x".into(), QmlValue::Number(lx));
        point.insert("y".into(), QmlValue::Number(ly));
        self.set_input_prop(handler, "point", QmlValue::Map(point));
        let mut pos = BTreeMap::new();
        pos.insert("x".into(), QmlValue::Number(sx));
        pos.insert("y".into(), QmlValue::Number(sy));
        self.set_input_prop(handler, "position", QmlValue::Map(pos));
    }

    fn pointer_handler_move(
        &mut self,
        handler: ObjectId,
        parent: ObjectId,
        root: Option<ObjectId>,
        x: f64,
        y: f64,
        modifiers: InputModifiers,
    ) {
        let ht = self.input_type(handler).to_string();
        let Some(mut rt) = self.input_state.handlers.get(&handler).cloned() else {
            return;
        };
        if !rt.pressed && !rt.active {
            return;
        }
        let Some((lx, ly)) = self.input_map_to_local(root, parent, x, y) else {
            return;
        };
        let dx_world = x - rt.press_world.0;
        let dy_world = y - rt.press_world.1;
        let dist = (dx_world * dx_world + dy_world * dy_world).sqrt();
        match ht.as_str() {
            "TapHandler" => {
                if dist > 8.0 {
                    rt.moved = true;
                }
                self.set_handler_point(handler, lx, ly, x, y);
                self.input_state.handlers.insert(handler, rt);
            }
            "PointHandler" => {
                self.set_handler_point(handler, lx, ly, x, y);
                self.input_state.handlers.insert(handler, rt);
            }
            "DragHandler" => {
                let threshold = self.input_number(handler, "dragThreshold", 10.0).max(0.0);
                if !rt.active && dist >= threshold {
                    rt.active = true;
                    rt.drag_active = true;
                    self.set_input_prop_bool(handler, "active", true);
                    let map = self.pointer_event_map(
                        lx,
                        ly,
                        x,
                        y,
                        self.input_state.buttons as u32,
                        modifiers,
                    );
                    self.emit_input_signal(handler, "dragStarted", vec![map]);
                }
                if rt.active {
                    let target = rt
                        .drag_target
                        .filter(|id| self.input_alive(*id))
                        .unwrap_or(parent);
                    let parent_obj = self.parent(target);
                    let parent_world = parent_obj
                        .map(|p| self.input_world_transform(root, p))
                        .unwrap_or(Affine2D::IDENTITY);
                    let p0 = parent_world
                        .map_point_inverse(Point::new(
                            rt.press_world.0 as f32,
                            rt.press_world.1 as f32,
                        ))
                        .map(|p| (p.x as f64, p.y as f64))
                        .unwrap_or(rt.press_world);
                    let p1 = parent_world
                        .map_point_inverse(Point::new(x as f32, y as f32))
                        .map(|p| (p.x as f64, p.y as f64))
                        .unwrap_or((x, y));
                    let dx = p1.0 - p0.0;
                    let dy = p1.1 - p0.1;
                    self.set_input_prop_f64(target, "x", rt.drag_start_target.0 + dx);
                    self.set_input_prop_f64(target, "y", rt.drag_start_target.1 + dy);
                    let mut translation = BTreeMap::new();
                    translation.insert("x".into(), QmlValue::Number(dx));
                    translation.insert("y".into(), QmlValue::Number(dy));
                    self.set_input_prop(handler, "translation", QmlValue::Map(translation.clone()));
                    self.set_handler_point(handler, lx, ly, x, y);
                    let mut map = translation;
                    map.insert("x".into(), QmlValue::Number(lx));
                    map.insert("y".into(), QmlValue::Number(ly));
                    map.insert("dx".into(), QmlValue::Number(dx));
                    map.insert("dy".into(), QmlValue::Number(dy));
                    self.emit_input_signal(handler, "dragUpdated", vec![QmlValue::Map(map)]);
                }
                self.input_state.handlers.insert(handler, rt);
            }
            _ => {}
        }
    }

    fn pointer_handler_release(
        &mut self,
        handler: ObjectId,
        parent: ObjectId,
        root: Option<ObjectId>,
        x: f64,
        y: f64,
        lx: f64,
        ly: f64,
        button: PointerButton,
        inside: bool,
        modifiers: InputModifiers,
    ) {
        let ht = self.input_type(handler).to_string();
        let Some(mut rt) = self.input_state.handlers.get(&handler).cloned() else {
            return;
        };
        let elapsed = self.clock_ms - rt.press_ms;
        match ht.as_str() {
            "TapHandler" => {
                let moved = rt.moved;
                rt.pressed = false;
                rt.active = false;
                self.set_input_prop_bool(handler, "pressed", false);
                self.set_input_prop_bool(handler, "active", false);
                self.set_handler_point(handler, lx, ly, x, y);
                if inside && !moved && elapsed >= 0.0 {
                    let threshold = self.input_number(handler, "longPressThreshold", 0.5);
                    let threshold_ms = if threshold > 20.0 { threshold } else { threshold * 1000.0 };
                    if elapsed >= threshold_ms {
                        self.emit_input_signal(handler, "longPressed", Vec::new());
                    } else {
                        let is_double = self.input_bool(handler, "doubleTap", false)
                            && rt.last_tap_ms.is_some_and(|t| self.clock_ms - t <= 400.0)
                            && {
                                let dx = rt.last_tap_pos.0 - x;
                                let dy = rt.last_tap_pos.1 - y;
                                (dx * dx + dy * dy).sqrt() <= 8.0
                            };
                        self.emit_input_signal(
                            handler,
                            "tapped",
                            vec![self.pointer_event_map(
                                lx,
                                ly,
                                x,
                                y,
                                button.mask(),
                                modifiers,
                            )],
                        );
                        if is_double {
                            self.emit_input_signal(handler, "doubleTapped", Vec::new());
                            rt.last_tap_ms = None;
                        } else {
                            rt.last_tap_ms = Some(self.clock_ms);
                            rt.last_tap_pos = (x, y);
                        }
                    }
                } else {
                    self.emit_input_signal(handler, "canceled", Vec::new());
                }
                self.input_state.handlers.insert(handler, rt);
            }
            "PointHandler" => {
                rt.pressed = false;
                rt.active = false;
                self.set_input_prop_bool(handler, "pressed", false);
                self.set_input_prop_bool(handler, "active", false);
                self.set_handler_point(handler, lx, ly, x, y);
                self.emit_input_signal(
                    handler,
                    "released",
                    vec![self.pointer_event_map(
                        lx,
                        ly,
                        x,
                        y,
                        button.mask(),
                        modifiers,
                    )],
                );
                self.input_state.handlers.insert(handler, rt);
            }
            "DragHandler" => {
                let was_active = rt.active;
                rt.pressed = false;
                rt.active = false;
                self.set_input_prop_bool(handler, "pressed", false);
                self.set_input_prop_bool(handler, "active", false);
                if was_active {
                    let map = self.pointer_event_map(
                        lx,
                        ly,
                        x,
                        y,
                        button.mask(),
                        modifiers,
                    );
                    self.emit_input_signal(handler, "dragFinished", vec![map]);
                }
                self.input_state.handlers.insert(handler, rt);
            }
            _ => {
                let _ = (parent, root);
            }
        }
    }

    // ------------------------------------------------------------------
    // Flickable / ListView / GridView dragging, wheel and inertia
    // ------------------------------------------------------------------

    fn view_content_metrics(&self, view: ObjectId) -> (f64, f64, f64, f64) {
        let (vw, vh) = self.input_item_size(view);
        let mut cw = self.input_number(view, "contentWidth", 0.0).max(0.0);
        let mut ch = self.input_number(view, "contentHeight", 0.0).max(0.0);
        if cw <= 0.0 || ch <= 0.0 {
            let mut max_x = 0.0f64;
            let mut max_y = 0.0f64;
            for child in self.children(view).iter().copied() {
                let x = self.input_number(child, "x", 0.0);
                let y = self.input_number(child, "y", 0.0);
                let (w, h) = self.input_item_size(child);
                max_x = max_x.max(x + w);
                max_y = max_y.max(y + h);
            }
            if cw <= 0.0 {
                cw = max_x.max(vw);
            }
            if ch <= 0.0 {
                ch = max_y.max(vh);
            }
        }
        (cw, ch, vw, vh)
    }

    fn set_flick_content(&mut self, view: ObjectId, x: f64, y: f64) -> (f64, f64) {
        let (cw, ch, vw, vh) = self.view_content_metrics(view);
        let max_x = (cw - vw).max(0.0);
        let max_y = (ch - vh).max(0.0);
        let x = if x.is_finite() { x.clamp(0.0, max_x) } else { 0.0 };
        let y = if y.is_finite() { y.clamp(0.0, max_y) } else { 0.0 };
        self.set_input_prop_f64(view, "contentX", x);
        self.set_input_prop_f64(view, "contentY", y);
        (x, y)
    }

    fn begin_flick_drag(&mut self, root: Option<ObjectId>, view: ObjectId, x: f64, y: f64) {
        if !self.input_bool(view, "interactive", true) {
            return;
        }
        let cx = self.input_number(view, "contentX", 0.0);
        let cy = self.input_number(view, "contentY", 0.0);
        self.input_state.flick_inertia = None;
        self.input_state.flick_drag = Some(FlickDrag {
            root,
            view,
            press_world: (x, y),
            start_content: (cx, cy),
            last_time: self.clock_ms,
            velocity: (0.0, 0.0),
        });
    }

    fn flick_drag_move(&mut self, view: ObjectId, x: f64, y: f64) {
        let Some(mut drag) = self.input_state.flick_drag.take() else {
            return;
        };
        if drag.view != view {
            self.input_state.flick_drag = Some(drag);
            return;
        }
        let dx = x - drag.press_world.0;
        let dy = y - drag.press_world.1;
        let target_x = drag.start_content.0 - dx;
        let target_y = drag.start_content.1 - dy;
        let (old_x, old_y) = (
            self.input_number(view, "contentX", 0.0),
            self.input_number(view, "contentY", 0.0),
        );
        let (new_x, new_y) = self.set_flick_content(view, target_x, target_y);
        let dt = (self.clock_ms - drag.last_time).max(1.0);
        let instant_vx = (new_x - old_x) / dt;
        let instant_vy = (new_y - old_y) / dt;
        drag.velocity = (
            drag.velocity.0 * 0.5 + instant_vx * 0.5,
            drag.velocity.1 * 0.5 + instant_vy * 0.5,
        );
        drag.last_time = self.clock_ms;
        self.set_input_prop_bool(view, "moving", true);
        self.set_input_prop_bool(view, "flicking", false);
        self.input_state.flick_drag = Some(drag);
    }

    fn flick_release(&mut self, view: ObjectId) {
        self.set_input_prop_bool(view, "moving", false);
        let Some(drag) = self.input_state.flick_drag.take() else {
            self.set_input_prop_bool(view, "flicking", false);
            return;
        };
        let speed = (drag.velocity.0 * drag.velocity.0
            + drag.velocity.1 * drag.velocity.1)
            .sqrt();
        if speed > 0.05 {
            self.input_state.flick_inertia = Some(FlickInertia {
                root: drag.root,
                view,
                velocity: drag.velocity,
            });
            self.set_input_prop_bool(view, "flicking", true);
        } else {
            self.input_state.flick_inertia = None;
            self.set_input_prop_bool(view, "flicking", false);
        }
    }

    fn flick_wheel(&mut self, view: ObjectId, delta_x: f64, delta_y: f64) {
        let cx = self.input_number(view, "contentX", 0.0);
        let cy = self.input_number(view, "contentY", 0.0);
        self.set_flick_content(view, cx - delta_x, cy - delta_y);
    }

    pub(crate) fn tick_flick(&mut self, dt_ms: f64) {
        let Some(inertia) = self.input_state.flick_inertia.clone() else {
            return;
        };
        if dt_ms <= 0.0 || !self.input_alive(inertia.view) {
            self.input_state.flick_inertia = None;
            return;
        }
        let cx = self.input_number(inertia.view, "contentX", 0.0);
        let cy = self.input_number(inertia.view, "contentY", 0.0);
        let (cw, ch, vw, vh) = self.view_content_metrics(inertia.view);
        let max_x = (cw - vw).max(0.0);
        let max_y = (ch - vh).max(0.0);
        let mut nx = cx + inertia.velocity.0 * dt_ms;
        let mut ny = cy + inertia.velocity.1 * dt_ms;
        let mut vx = inertia.velocity.0;
        let mut vy = inertia.velocity.1;
        if nx <= 0.0 || nx >= max_x {
            nx = nx.clamp(0.0, max_x);
            vx = 0.0;
        }
        if ny <= 0.0 || ny >= max_y {
            ny = ny.clamp(0.0, max_y);
            vy = 0.0;
        }
        let decay = 0.92f64.powf(dt_ms / 16.0);
        vx *= decay;
        vy *= decay;
        self.set_input_prop_f64(inertia.view, "contentX", nx);
        self.set_input_prop_f64(inertia.view, "contentY", ny);
        if (vx * vx + vy * vy).sqrt() < 0.02 || (vx == 0.0 && vy == 0.0) {
            self.input_state.flick_inertia = None;
            self.set_input_prop_bool(inertia.view, "flicking", false);
        } else {
            self.input_state.flick_inertia = Some(FlickInertia {
                root: inertia.root,
                view: inertia.view,
                velocity: (vx, vy),
            });
        }
    }

    // ------------------------------------------------------------------
    // QtQuick Controls interaction
    // ------------------------------------------------------------------

    fn control_press(&mut self, object: ObjectId, type_name: &str, lx: f64, ly: f64) {
        if is_text_input_control(type_name) {
            self.request_active_focus(object);
            let width = self.input_number(object, "width", 0.0).max(1.0);
            let text = self.input_string(object, "text");
            let len = text.chars().count() as f64;
            let frac = (lx / width).clamp(0.0, 1.0);
            let pos = (frac * len).round();
            if self.objects.get(&object).is_some_and(|o| o.property_index("cursorPosition").is_some()) {
                self.set_input_prop_f64(object, "cursorPosition", pos);
                self.set_input_prop_f64(object, "selectionStart", pos);
                self.set_input_prop_f64(object, "selectionEnd", pos);
            }
            return;
        }
        if is_slider_control(type_name) {
            self.request_active_focus(object);
            self.set_input_prop_bool(object, "pressed", true);
            self.update_slider_from_pointer(object, lx, ly);
            return;
        }
        if type_name == "ComboBox" || type_name == "ScrollBar" || type_name == "SpinBox" {
            self.request_active_focus(object);
            if self.objects.get(&object).is_some_and(|o| o.property_index("pressed").is_some()) {
                self.set_input_prop_bool(object, "pressed", true);
            }
            return;
        }
        if is_button_control(type_name) {
            self.request_active_focus(object);
            let invoked = matches!(self.invoke(object, "press", Vec::new()), Ok(_));
            if !invoked {
                self.set_input_prop_bool(object, "pressed", true);
                self.set_input_prop_bool(object, "down", true);
                self.emit_input_signal(object, "pressed", Vec::new());
            }
        }
    }

    fn update_slider_from_pointer(&mut self, object: ObjectId, lx: f64, ly: f64) {
        let from = self.input_number(object, "from", 0.0);
        let to = self.input_number(object, "to", 1.0);
        let orientation = self.input_number(object, "orientation", 1.0).round() as i64;
        let width = self.input_number(object, "width", 1.0).max(1.0);
        let height = self.input_number(object, "height", 1.0).max(1.0);
        let mut frac = if orientation == 2 {
            1.0 - (ly / height).clamp(0.0, 1.0)
        } else {
            (lx / width).clamp(0.0, 1.0)
        };
        if self.input_bool(object, "invertable", false) {
            frac = 1.0 - frac;
        }
        let lo = from.min(to);
        let hi = from.max(to);
        let value = (lo + frac * (hi - lo)).clamp(lo, hi);
        self.set_input_prop_f64(object, "value", value);
    }

    fn activate_button_click(&mut self, object: ObjectId, type_name: &str, x: f64, y: f64) {
        let released_ok = matches!(self.invoke(object, "release", Vec::new()), Ok(_));
        if !released_ok {
            self.set_input_prop_bool(object, "pressed", false);
            self.set_input_prop_bool(object, "down", false);
            self.emit_input_signal(object, "released", Vec::new());
        }
        if type_name == "TabButton" {
            if let Some(parent) = self.parent(object) {
                if self.input_type(parent) == "TabBar" {
                    let siblings: Vec<ObjectId> = self
                        .children(parent)
                        .iter()
                        .copied()
                        .filter(|id| self.input_type(*id) == "TabButton")
                        .collect();
                    if let Some(index) = siblings.iter().position(|id| *id == object) {
                        self.set_input_prop_f64(parent, "currentIndex", index as f64);
                    }
                }
            }
        } else if self.input_bool(object, "checkable", false) {
            let next = !self.input_bool(object, "checked", false);
            self.set_input_prop_bool(object, "checked", next);
        }
        self.emit_input_signal(object, "clicked", Vec::new());
        let is_double = self
            .input_state
            .last_clicks
            .get(&object)
            .is_some_and(|(lx, ly, btn, t)| {
                *btn == PointerButton::Left
                    && self.clock_ms - *t <= 400.0
                    && {
                        let dx = *lx - x;
                        let dy = *ly - y;
                        (dx * dx + dy * dy).sqrt() <= 8.0
                    }
            });
        if is_double {
            self.emit_input_signal(object, "doubleClicked", Vec::new());
            self.input_state.last_clicks.remove(&object);
        } else {
            self.input_state.last_clicks.insert(
                object,
                (x, y, PointerButton::Left, self.clock_ms),
            );
        }
    }

    fn control_release(
        &mut self,
        object: ObjectId,
        type_name: &str,
        _lx: f64,
        _ly: f64,
        inside: bool,
        x: f64,
        y: f64,
        _button: PointerButton,
    ) {
        if is_text_input_control(type_name) {
            return;
        }
        if is_slider_control(type_name) {
            self.set_input_prop_bool(object, "pressed", false);
            return;
        }
        if type_name == "ComboBox" {
            if inside {
                let count = self.input_number(object, "count", 0.0).round() as i64;
                if count > 0 {
                    let current = self.input_number(object, "currentIndex", 0.0).round() as i64;
                    let next = (current + 1) % count;
                    let ok = matches!(
                        self.invoke(object, "select", vec![QmlValue::Number(next as f64)]),
                        Ok(_)
                    );
                    if !ok {
                        self.set_input_prop_f64(object, "currentIndex", next as f64);
                        self.emit_input_signal(
                            object,
                            "activated",
                            vec![QmlValue::Number(next as f64)],
                        );
                    }
                }
                self.emit_input_signal(object, "clicked", Vec::new());
            }
            return;
        }
        if type_name == "ScrollBar" || type_name == "SpinBox" {
            if self.objects.get(&object).is_some_and(|o| o.property_index("pressed").is_some()) {
                self.set_input_prop_bool(object, "pressed", false);
            }
            return;
        }
        if is_button_control(type_name) {
            if inside {
                self.activate_button_click(object, type_name, x, y);
            } else {
                let canceled_ok = matches!(self.invoke(object, "cancel", Vec::new()), Ok(_));
                if !canceled_ok {
                    self.set_input_prop_bool(object, "pressed", false);
                    self.set_input_prop_bool(object, "down", false);
                    self.emit_input_signal(object, "released", Vec::new());
                    self.emit_input_signal(object, "canceled", Vec::new());
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Shortcuts and control keyboard handling
    // ------------------------------------------------------------------

    pub(crate) fn dispatch_shortcut_key(&mut self, event: &KeyEvent) -> bool {
        if event.key == 0 {
            return false;
        }
        let event_mods = normalize_modifiers(event.modifiers) & InputModifiers::ALL.0;
        let ids = self.object_ids();
        let mut triggered = Vec::new();
        for id in ids {
            if self.input_type(id) != "Shortcut" || !self.input_alive(id) {
                continue;
            }
            if !self.input_bool(id, "enabled", true) {
                continue;
            }
            let sequence = self.input_string(id, "sequence");
            let Some((key, mods)) = parse_shortcut_sequence(&sequence) else {
                continue;
            };
            if event.key == key && event_mods == mods {
                triggered.push(id);
            }
        }
        for id in &triggered {
            self.emit_input_signal(*id, "activated", Vec::new());
        }
        !triggered.is_empty()
    }

    pub(crate) fn handle_control_key_event(&mut self, object: ObjectId, event: &KeyEvent) -> bool {
        let type_name = self.input_type(object).to_string();
        if !is_control_type(&type_name) {
            return false;
        }
        let key = event.key;
        if is_button_control(&type_name) {
            if matches!(key, 32 | 0x0100_0004 | 0x0100_0005) {
                let invoked = matches!(self.invoke(object, "click", Vec::new()), Ok(_));
                if !invoked {
                    self.set_input_prop_bool(object, "pressed", true);
                    self.emit_input_signal(object, "pressed", Vec::new());
                    self.set_input_prop_bool(object, "pressed", false);
                    self.emit_input_signal(object, "released", Vec::new());
                    if type_name != "TabButton" && self.input_bool(object, "checkable", false) {
                        let next = !self.input_bool(object, "checked", false);
                        self.set_input_prop_bool(object, "checked", next);
                    }
                    self.emit_input_signal(object, "clicked", Vec::new());
                }
                return true;
            }
            return false;
        }
        if is_slider_control(&type_name) || type_name == "ScrollBar" || type_name == "SpinBox" {
            match key {
                0x0100_0012 | 0x0100_0015 => {
                    let _ = self.invoke(object, "decrease", Vec::new());
                    return true;
                }
                0x0100_0014 | 0x0100_0013 => {
                    let _ = self.invoke(object, "increase", Vec::new());
                    return true;
                }
                0x0100_0010 => {
                    if type_name == "ScrollBar" {
                        if self.objects.get(&object).is_some_and(|o| o.property_index("position").is_some()) {
                            self.set_input_prop_f64(object, "position", 0.0);
                        }
                    } else {
                        let from = self.input_number(object, "from", 0.0);
                        self.set_input_prop_f64(object, "value", from);
                    }
                    return true;
                }
                0x0100_0011 => {
                    if type_name == "ScrollBar" {
                        if self.objects.get(&object).is_some_and(|o| o.property_index("position").is_some()) {
                            let size = self.input_number(object, "size", 0.0);
                            self.set_input_prop_f64(object, "position", (1.0 - size).max(0.0));
                        }
                    } else {
                        let to = self.input_number(object, "to", 1.0);
                        self.set_input_prop_f64(object, "value", to);
                    }
                    return true;
                }
                _ => return false,
            }
        }
        if type_name == "ComboBox" {
            let count = self.input_number(object, "count", 0.0).round() as i64;
            if count <= 0 {
                return false;
            }
            let current = self.input_number(object, "currentIndex", 0.0).round() as i64;
            match key {
                0x0100_0015 | 0x0100_0014 => {
                    let next = (current + 1).min(count - 1);
                    self.set_input_prop_f64(object, "currentIndex", next as f64);
                    self.emit_input_signal(
                        object,
                        "activated",
                        vec![QmlValue::Number(next as f64)],
                    );
                    return true;
                }
                0x0100_0013 | 0x0100_0012 => {
                    let next = (current - 1).max(0);
                    self.set_input_prop_f64(object, "currentIndex", next as f64);
                    self.emit_input_signal(
                        object,
                        "activated",
                        vec![QmlValue::Number(next as f64)],
                    );
                    return true;
                }
                0x0100_0004 | 0x0100_0005 | 32 => {
                    self.emit_input_signal(
                        object,
                        "activated",
                        vec![QmlValue::Number(current as f64)],
                    );
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    // ------------------------------------------------------------------
    // Keyboard convenience wrappers
    // ------------------------------------------------------------------

    pub fn key_press_with_modifiers(
        &mut self,
        key: u32,
        text: &str,
        modifiers: InputModifiers,
    ) -> bool {
        self.dispatch_key(key, text, modifiers.bits())
    }

    pub fn key_release_with_modifiers(
        &mut self,
        key: u32,
        text: &str,
        modifiers: InputModifiers,
    ) -> bool {
        self.dispatch_key_release(key, text, modifiers.bits())
    }

    pub fn key_press_event_with_modifiers(&mut self, event: &KeyEvent) -> bool {
        let mut event = event.clone();
        event.modifiers = normalize_modifiers(event.modifiers);
        self.dispatch_key_event(event)
    }
}
