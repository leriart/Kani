// SPDX-License-Identifier: AGPL-3.0-only
//! Transformed hit-testing, pointer/touch handlers, focus chain, key events
//! and shortcuts for the Quick core.
//!
//! Input is driven headlessly: the host feeds window-coordinate pointer events
//! into [`InputSystem`]; hit-testing maps points through each item's world
//! transform, honours `visible`, `enabled`, `clip`, `z` ordering and input
//! masks, and dispatches to handlers attached to the topmost hit item.

use crate::geometry::Point;
use crate::item::{Item, ItemArena, ItemId};
use std::collections::{BTreeMap, BTreeSet};

// ----------------------------------------------------------------------
// Buttons, modifiers and masks
// ----------------------------------------------------------------------

/// Bitmask of pointer buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PointerButtons(pub u8);

impl PointerButtons {
    pub const NONE: PointerButtons = PointerButtons(0);
    pub const LEFT: PointerButtons = PointerButtons(1 << 0);
    pub const RIGHT: PointerButtons = PointerButtons(1 << 1);
    pub const MIDDLE: PointerButtons = PointerButtons(1 << 2);
    pub const BACK: PointerButtons = PointerButtons(1 << 3);
    pub const FORWARD: PointerButtons = PointerButtons(1 << 4);
    pub const ALL: PointerButtons = PointerButtons(0x1f);

    pub const fn contains(self, other: PointerButtons) -> bool {
        (self.0 & other.0) == other.0 && other.0 != 0
    }

    pub const fn union(self, other: PointerButtons) -> PointerButtons {
        PointerButtons(self.0 | other.0)
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for PointerButtons {
    type Output = PointerButtons;
    fn bitor(self, rhs: PointerButtons) -> PointerButtons {
        PointerButtons(self.0 | rhs.0)
    }
}

/// A single pointer button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointerButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl PointerButton {
    pub const fn flag(self) -> PointerButtons {
        match self {
            PointerButton::Left => PointerButtons::LEFT,
            PointerButton::Right => PointerButtons::RIGHT,
            PointerButton::Middle => PointerButtons::MIDDLE,
            PointerButton::Back => PointerButtons::BACK,
            PointerButton::Forward => PointerButtons::FORWARD,
        }
    }
}

/// Keyboard modifier bitmask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers(pub u8);

impl Modifiers {
    pub const NONE: Modifiers = Modifiers(0);
    pub const SHIFT: Modifiers = Modifiers(1 << 0);
    pub const CTRL: Modifiers = Modifiers(1 << 1);
    pub const ALT: Modifiers = Modifiers(1 << 2);
    pub const META: Modifiers = Modifiers(1 << 3);

    pub const fn contains(self, other: Modifiers) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn union(self, other: Modifiers) -> Modifiers {
        Modifiers(self.0 | other.0)
    }
}

impl std::ops::BitOr for Modifiers {
    type Output = Modifiers;
    fn bitor(self, rhs: Modifiers) -> Modifiers {
        Modifiers(self.0 | rhs.0)
    }
}

/// Per-item input acceptance mask (`MouseArea.acceptedButtons`,
/// `hoverEnabled`, wheel acceptance and a global pointer switch).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputMask {
    pub accepts_pointer: bool,
    pub accepts_hover: bool,
    pub accepts_wheel: bool,
    pub accepted_buttons: PointerButtons,
}

impl Default for InputMask {
    fn default() -> Self {
        Self {
            accepts_pointer: true,
            accepts_hover: true,
            accepts_wheel: true,
            accepted_buttons: PointerButtons::ALL,
        }
    }
}

impl InputMask {
    pub fn none() -> Self {
        Self {
            accepts_pointer: false,
            accepts_hover: false,
            accepts_wheel: false,
            accepted_buttons: PointerButtons::NONE,
        }
    }

    pub fn pointer_only() -> Self {
        Self {
            accepts_pointer: true,
            accepts_hover: false,
            accepts_wheel: false,
            accepted_buttons: PointerButtons::ALL,
        }
    }

    pub const fn allows_pointer(self, button: PointerButton) -> bool {
        self.accepts_pointer && self.accepted_buttons.contains(button.flag())
    }
}

// ----------------------------------------------------------------------
// Keys and shortcuts
// ----------------------------------------------------------------------

/// Key identifier: printable characters use their Unicode scalar value;
/// special keys use values in the `0x0100_0000` range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(pub u32);

impl Key {
    pub const fn char(c: char) -> Key {
        Key(c as u32)
    }

    pub const RETURN: Key = Key(0x0100_0001);
    pub const ENTER: Key = Key(0x0100_0002);
    pub const ESCAPE: Key = Key(0x0100_0003);
    pub const TAB: Key = Key(0x0100_0004);
    pub const BACKTAB: Key = Key(0x0100_0005);
    pub const BACKSPACE: Key = Key(0x0100_0006);
    pub const DELETE: Key = Key(0x0100_0007);
    pub const LEFT: Key = Key(0x0100_0008);
    pub const RIGHT: Key = Key(0x0100_0009);
    pub const UP: Key = Key(0x0100_000a);
    pub const DOWN: Key = Key(0x0100_000b);
    pub const HOME: Key = Key(0x0100_000c);
    pub const END: Key = Key(0x0100_000d);
    pub const PAGE_UP: Key = Key(0x0100_000e);
    pub const PAGE_DOWN: Key = Key(0x0100_000f);
    pub const SPACE: Key = Key(' ' as u32);

    pub const F1: Key = Key(0x0100_0110);
    pub const F2: Key = Key(0x0100_0111);
    pub const F3: Key = Key(0x0100_0112);
    pub const F4: Key = Key(0x0100_0113);
    pub const F5: Key = Key(0x0100_0114);
    pub const F6: Key = Key(0x0100_0115);
    pub const F7: Key = Key(0x0100_0116);
    pub const F8: Key = Key(0x0100_0117);
    pub const F9: Key = Key(0x0100_0118);
    pub const F10: Key = Key(0x0100_0119);
    pub const F11: Key = Key(0x0100_011a);
    pub const F12: Key = Key(0x0100_011b);

    pub fn from_name(name: &str) -> Option<Key> {
        let lower = name.trim().to_ascii_lowercase();
        let key = match lower.as_str() {
            "return" => Key::RETURN,
            "enter" => Key::ENTER,
            "escape" | "esc" => Key::ESCAPE,
            "tab" => Key::TAB,
            "backtab" => Key::BACKTAB,
            "backspace" => Key::BACKSPACE,
            "delete" | "del" => Key::DELETE,
            "left" => Key::LEFT,
            "right" => Key::RIGHT,
            "up" => Key::UP,
            "down" => Key::DOWN,
            "home" => Key::HOME,
            "end" => Key::END,
            "pageup" | "page_up" => Key::PAGE_UP,
            "pagedown" | "page_down" => Key::PAGE_DOWN,
            "space" => Key::SPACE,
            "f1" => Key::F1,
            "f2" => Key::F2,
            "f3" => Key::F3,
            "f4" => Key::F4,
            "f5" => Key::F5,
            "f6" => Key::F6,
            "f7" => Key::F7,
            "f8" => Key::F8,
            "f9" => Key::F9,
            "f10" => Key::F10,
            "f11" => Key::F11,
            "f12" => Key::F12,
            s if s.chars().count() == 1 => {
                let c = s.chars().next().unwrap();
                Key::char(c.to_ascii_uppercase())
            }
            _ => return None,
        };
        Some(key)
    }

    pub fn name(self) -> String {
        let special = match self {
            Key::RETURN => Some("Return"),
            Key::ENTER => Some("Enter"),
            Key::ESCAPE => Some("Escape"),
            Key::TAB => Some("Tab"),
            Key::BACKTAB => Some("Backtab"),
            Key::BACKSPACE => Some("Backspace"),
            Key::DELETE => Some("Delete"),
            Key::LEFT => Some("Left"),
            Key::RIGHT => Some("Right"),
            Key::UP => Some("Up"),
            Key::DOWN => Some("Down"),
            Key::HOME => Some("Home"),
            Key::END => Some("End"),
            Key::PAGE_UP => Some("PageUp"),
            Key::PAGE_DOWN => Some("PageDown"),
            Key::SPACE => Some("Space"),
            Key::F1 => Some("F1"),
            Key::F2 => Some("F2"),
            Key::F3 => Some("F3"),
            Key::F4 => Some("F4"),
            Key::F5 => Some("F5"),
            Key::F6 => Some("F6"),
            Key::F7 => Some("F7"),
            Key::F8 => Some("F8"),
            Key::F9 => Some("F9"),
            Key::F10 => Some("F10"),
            Key::F11 => Some("F11"),
            Key::F12 => Some("F12"),
            _ => None,
        };
        if let Some(s) = special {
            s.to_string()
        } else if let Some(c) = char::from_u32(self.0) {
            c.to_string()
        } else {
            format!("Key({:#x})", self.0)
        }
    }
}

/// A key plus required modifiers, e.g. `Ctrl+Shift+Q`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub key: Key,
    pub modifiers: Modifiers,
}

impl KeyChord {
    pub const fn new(key: Key, modifiers: Modifiers) -> Self {
        Self { key, modifiers }
    }

    /// Parse strings such as `Ctrl+Shift+Q`, `Alt+F4`, `Escape`, `Space`.
    pub fn parse(input: &str) -> Option<KeyChord> {
        let parts: Vec<&str> = input.split('+').map(|p| p.trim()).collect();
        if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
            return None;
        }
        let (key_part, mod_parts) = parts.split_last()?;
        let mut modifiers = Modifiers::NONE;
        for m in mod_parts {
            match m.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => modifiers = modifiers | Modifiers::CTRL,
                "shift" => modifiers = modifiers | Modifiers::SHIFT,
                "alt" => modifiers = modifiers | Modifiers::ALT,
                "meta" | "super" | "win" => modifiers = modifiers | Modifiers::META,
                _ => return None,
            }
        }
        let key = Key::from_name(key_part)?;
        Some(KeyChord { key, modifiers })
    }

    pub fn matches(&self, event: &KeyEvent) -> bool {
        event.key == self.key && event.modifiers == self.modifiers
    }
}

/// A keyboard event delivered to focus and shortcuts.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyEvent {
    pub key: Key,
    pub modifiers: Modifiers,
    pub text: Option<String>,
    pub repeat: bool,
}

impl KeyEvent {
    pub fn new(key: Key, modifiers: Modifiers) -> Self {
        Self {
            key,
            modifiers,
            text: None,
            repeat: false,
        }
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }
}

/// Stable shortcut identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ShortcutId(pub u32);

#[derive(Clone, Debug, PartialEq, Eq)]
struct ShortcutEntry {
    id: ShortcutId,
    chord: KeyChord,
    enabled: bool,
    auto_repeat: bool,
}

/// Registry of keyboard shortcuts matched against key presses.
#[derive(Clone, Debug, Default)]
pub struct ShortcutRegistry {
    entries: Vec<ShortcutEntry>,
    next_id: u32,
}

impl ShortcutRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, chord: KeyChord) -> ShortcutId {
        let id = ShortcutId(self.next_id);
        self.next_id += 1;
        self.entries.push(ShortcutEntry {
            id,
            chord,
            enabled: true,
            auto_repeat: false,
        });
        id
    }

    pub fn register_str(&mut self, sequence: &str) -> Option<ShortcutId> {
        KeyChord::parse(sequence).map(|chord| self.register(chord))
    }

    pub fn unregister(&mut self, id: ShortcutId) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() != before
    }

    pub fn set_enabled(&mut self, id: ShortcutId, enabled: bool) -> bool {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.enabled = enabled;
            true
        } else {
            false
        }
    }

    pub fn set_auto_repeat(&mut self, id: ShortcutId, auto_repeat: bool) -> bool {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.auto_repeat = auto_repeat;
            true
        } else {
            false
        }
    }

    pub fn is_enabled(&self, id: ShortcutId) -> Option<bool> {
        self.entries.iter().find(|e| e.id == id).map(|e| e.enabled)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Return matching enabled shortcuts for a key event.
    pub fn handle(&self, event: &KeyEvent) -> Vec<ShortcutId> {
        if event.repeat {
            return self
                .entries
                .iter()
                .filter(|e| e.enabled && e.auto_repeat && e.chord.matches(event))
                .map(|e| e.id)
                .collect();
        }
        self.entries
            .iter()
            .filter(|e| e.enabled && e.chord.matches(event))
            .map(|e| e.id)
            .collect()
    }
}

// ----------------------------------------------------------------------
// Handler configuration and state
// ----------------------------------------------------------------------

/// Stable identifier of a handler instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HandlerId(pub u64);

/// `MouseArea` configuration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MouseAreaConfig {
    pub hover_enabled: bool,
    pub accepted_buttons: PointerButtons,
    pub double_click_interval_ms: f64,
    pub double_click_distance: f32,
}

impl Default for MouseAreaConfig {
    fn default() -> Self {
        Self {
            hover_enabled: false,
            accepted_buttons: PointerButtons::LEFT,
            double_click_interval_ms: 400.0,
            double_click_distance: 8.0,
        }
    }
}

/// `TapHandler` configuration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TapConfig {
    pub accepted_buttons: PointerButtons,
    pub max_press_ms: f64,
    pub max_move: f32,
    pub double_click_interval_ms: f64,
    pub double_click_distance: f32,
}

impl Default for TapConfig {
    fn default() -> Self {
        Self {
            accepted_buttons: PointerButtons::LEFT,
            max_press_ms: 500.0,
            max_move: 8.0,
            double_click_interval_ms: 400.0,
            double_click_distance: 8.0,
        }
    }
}

/// Axis locking behavior for [`DragConfig`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DragAxisLock {
    /// Move freely on enabled axes.
    #[default]
    Free,
    /// When the threshold is crossed, lock to the dominant movement axis.
    Dominant,
    /// Only allow horizontal movement.
    Horizontal,
    /// Only allow vertical movement.
    Vertical,
}

/// `DragHandler` configuration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragConfig {
    /// Item moved by the handler; defaults to the handler's item.
    pub target: Option<ItemId>,
    pub accepted_buttons: PointerButtons,
    pub x_enabled: bool,
    pub y_enabled: bool,
    /// Distance in window pixels before dragging activates (default 10).
    pub threshold: f32,
    pub axis_lock: DragAxisLock,
}

impl Default for DragConfig {
    fn default() -> Self {
        Self {
            target: None,
            accepted_buttons: PointerButtons::LEFT,
            x_enabled: true,
            y_enabled: true,
            threshold: 10.0,
            axis_lock: DragAxisLock::Free,
        }
    }
}

/// `PointHandler` configuration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointConfig {
    pub accepted_buttons: PointerButtons,
}

impl Default for PointConfig {
    fn default() -> Self {
        Self {
            accepted_buttons: PointerButtons::LEFT,
        }
    }
}

/// Input handler kind attached to an item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HandlerKind {
    MouseArea(MouseAreaConfig),
    Hover,
    Tap(TapConfig),
    Drag(DragConfig),
    Point(PointConfig),
    Wheel,
}

impl HandlerKind {
    pub fn accepts_pointer_button(&self, button: PointerButton) -> bool {
        let flag = button.flag();
        match self {
            HandlerKind::MouseArea(c) => c.accepted_buttons.contains(flag),
            HandlerKind::Tap(c) => c.accepted_buttons.contains(flag),
            HandlerKind::Drag(c) => c.accepted_buttons.contains(flag),
            HandlerKind::Point(c) => c.accepted_buttons.contains(flag),
            HandlerKind::Hover | HandlerKind::Wheel => false,
        }
    }

    fn is_hover_capable(&self) -> bool {
        match self {
            HandlerKind::Hover => true,
            HandlerKind::MouseArea(c) => c.hover_enabled,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct HandlerRuntime {
    hovered: bool,
    pressed: bool,
    press_ms: f64,
    press_world: Point,
    press_local: Point,
    press_target_x: f32,
    press_target_y: f32,
    moved_beyond_tap: bool,
    drag_active: bool,
    drag_allow_x: bool,
    drag_allow_y: bool,
    point_active: bool,
    last_click_ms: Option<f64>,
    last_click_pos: Point,
    last_click_button: Option<PointerButton>,
}

#[derive(Clone, Debug)]
struct HandlerEntry {
    id: HandlerId,
    item: ItemId,
    kind: HandlerKind,
    enabled: bool,
    runtime: HandlerRuntime,
}

/// Kind of input being hit-tested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKind {
    Pointer(PointerButton),
    Hover,
    Wheel,
}

/// Events emitted by [`InputSystem`].
#[derive(Clone, Debug, PartialEq)]
pub enum InputEvent {
    PointerMove {
        position: Point,
        buttons: PointerButtons,
        modifiers: Modifiers,
        target: Option<ItemId>,
    },
    PointerPress {
        position: Point,
        button: PointerButton,
        modifiers: Modifiers,
        target: Option<ItemId>,
    },
    PointerRelease {
        position: Point,
        button: PointerButton,
        modifiers: Modifiers,
        target: Option<ItemId>,
    },
    PointerWheel {
        position: Point,
        delta: Point,
        modifiers: Modifiers,
        target: Option<ItemId>,
    },
    MousePressed {
        item: ItemId,
        handler: HandlerId,
        position: Point,
        button: PointerButton,
        modifiers: Modifiers,
    },
    MouseReleased {
        item: ItemId,
        handler: HandlerId,
        position: Point,
        button: PointerButton,
        modifiers: Modifiers,
        inside: bool,
    },
    MouseClicked {
        item: ItemId,
        handler: HandlerId,
        position: Point,
        button: PointerButton,
        modifiers: Modifiers,
    },
    MouseDoubleClicked {
        item: ItemId,
        handler: HandlerId,
        position: Point,
        button: PointerButton,
        modifiers: Modifiers,
    },
    HoverEnter {
        item: ItemId,
        handler: HandlerId,
    },
    HoverLeave {
        item: ItemId,
        handler: HandlerId,
    },
    Tap {
        item: ItemId,
        handler: HandlerId,
        position: Point,
        button: PointerButton,
    },
    DoubleTap {
        item: ItemId,
        handler: HandlerId,
        position: Point,
        button: PointerButton,
    },
    DragStarted {
        item: ItemId,
        handler: HandlerId,
        target: ItemId,
        position: Point,
    },
    DragUpdated {
        item: ItemId,
        handler: HandlerId,
        target: ItemId,
        position: Point,
        delta: Point,
    },
    DragFinished {
        item: ItemId,
        handler: HandlerId,
        target: ItemId,
        position: Point,
    },
    PointPressed {
        item: ItemId,
        handler: HandlerId,
        position: Point,
        local: Point,
    },
    PointMoved {
        item: ItemId,
        handler: HandlerId,
        position: Point,
        local: Point,
    },
    PointReleased {
        item: ItemId,
        handler: HandlerId,
        position: Point,
        local: Point,
    },
    Wheel {
        item: ItemId,
        handler: HandlerId,
        delta: Point,
        position: Point,
        modifiers: Modifiers,
    },
    FocusChanged {
        from: Option<ItemId>,
        to: Option<ItemId>,
    },
    KeyPressed {
        target: Option<ItemId>,
        key: Key,
        text: Option<String>,
        modifiers: Modifiers,
        repeat: bool,
    },
    KeyReleased {
        target: Option<ItemId>,
        key: Key,
        modifiers: Modifiers,
    },
    ShortcutActivated {
        shortcut: ShortcutId,
    },
}

#[derive(Clone, Debug)]
struct FocusEntry {
    item: ItemId,
    tab_index: i32,
    seq: u64,
}

#[derive(Clone, Debug)]
struct ActivePointer {
    target: ItemId,
    button: PointerButton,
    handlers: Vec<HandlerId>,
}

/// Headless input router.
#[derive(Clone, Debug)]
pub struct InputSystem {
    handlers: BTreeMap<HandlerId, HandlerEntry>,
    next_handler_id: u64,
    hovered: BTreeSet<HandlerId>,
    pointer_pos: Point,
    active: Option<ActivePointer>,
    clock_ms: f64,
    focus_chain: Vec<FocusEntry>,
    focus_seq: u64,
    focused: Option<ItemId>,
    shortcuts: ShortcutRegistry,
}

impl Default for InputSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl InputSystem {
    pub fn new() -> Self {
        Self {
            handlers: BTreeMap::new(),
            next_handler_id: 1,
            hovered: BTreeSet::new(),
            pointer_pos: Point::ZERO,
            active: None,
            clock_ms: 0.0,
            focus_chain: Vec::new(),
            focus_seq: 0,
            focused: None,
            shortcuts: ShortcutRegistry::new(),
        }
    }

    /// Virtual clock used for double-click/tap timing; events do not advance
    /// it implicitly.
    pub fn clock_ms(&self) -> f64 {
        self.clock_ms
    }

    pub fn advance_time(&mut self, dt_ms: f64) {
        if dt_ms > 0.0 && dt_ms.is_finite() {
            self.clock_ms += dt_ms;
        }
    }

    pub fn set_time(&mut self, time_ms: f64) {
        if time_ms.is_finite() {
            self.clock_ms = time_ms.max(0.0);
        }
    }

    pub fn pointer_position(&self) -> Point {
        self.pointer_pos
    }

    // ------------------------------------------------------------------
    // Handler registration
    // ------------------------------------------------------------------

    pub fn add_handler(&mut self, item: ItemId, kind: HandlerKind) -> HandlerId {
        let id = HandlerId(self.next_handler_id);
        self.next_handler_id += 1;
        self.handlers.insert(
            id,
            HandlerEntry {
                id,
                item,
                kind,
                enabled: true,
                runtime: HandlerRuntime::default(),
            },
        );
        id
    }

    pub fn add_mouse_area(&mut self, item: ItemId, config: MouseAreaConfig) -> HandlerId {
        self.add_handler(item, HandlerKind::MouseArea(config))
    }

    pub fn add_hover_handler(&mut self, item: ItemId) -> HandlerId {
        self.add_handler(item, HandlerKind::Hover)
    }

    pub fn add_tap_handler(&mut self, item: ItemId, config: TapConfig) -> HandlerId {
        self.add_handler(item, HandlerKind::Tap(config))
    }

    pub fn add_drag_handler(&mut self, item: ItemId, config: DragConfig) -> HandlerId {
        self.add_handler(item, HandlerKind::Drag(config))
    }

    pub fn add_point_handler(&mut self, item: ItemId, config: PointConfig) -> HandlerId {
        self.add_handler(item, HandlerKind::Point(config))
    }

    pub fn add_wheel_handler(&mut self, item: ItemId) -> HandlerId {
        self.add_handler(item, HandlerKind::Wheel)
    }

    pub fn remove_handler(&mut self, id: HandlerId) -> bool {
        self.hovered.remove(&id);
        self.handlers.remove(&id).is_some()
    }

    pub fn remove_handlers_for_item(&mut self, item: ItemId) -> usize {
        let ids: Vec<HandlerId> = self
            .handlers
            .iter()
            .filter(|(_, e)| e.item == item)
            .map(|(id, _)| *id)
            .collect();
        for id in &ids {
            self.hovered.remove(id);
        }
        for id in &ids {
            self.handlers.remove(id);
        }
        ids.len()
    }

    pub fn set_handler_enabled(&mut self, id: HandlerId, enabled: bool) -> bool {
        if let Some(entry) = self.handlers.get_mut(&id) {
            entry.enabled = enabled;
            if !enabled {
                self.hovered.remove(&id);
            }
            true
        } else {
            false
        }
    }

    pub fn handler_item(&self, id: HandlerId) -> Option<ItemId> {
        self.handlers.get(&id).map(|e| e.item)
    }

    pub fn handler_kind(&self, id: HandlerId) -> Option<HandlerKind> {
        self.handlers.get(&id).map(|e| e.kind)
    }

    pub fn is_pressed(&self, id: HandlerId) -> bool {
        self.handlers.get(&id).is_some_and(|e| e.runtime.pressed)
    }

    pub fn is_hovered(&self, id: HandlerId) -> bool {
        self.handlers.get(&id).is_some_and(|e| e.runtime.hovered)
    }

    pub fn is_drag_active(&self, id: HandlerId) -> bool {
        self.handlers
            .get(&id)
            .is_some_and(|e| e.runtime.drag_active)
    }

    pub fn is_point_active(&self, id: HandlerId) -> bool {
        self.handlers
            .get(&id)
            .is_some_and(|e| e.runtime.point_active)
    }

    pub fn shortcuts(&self) -> &ShortcutRegistry {
        &self.shortcuts
    }

    pub fn shortcuts_mut(&mut self) -> &mut ShortcutRegistry {
        &mut self.shortcuts
    }

    pub fn register_shortcut(&mut self, chord: KeyChord) -> ShortcutId {
        self.shortcuts.register(chord)
    }

    pub fn register_shortcut_str(&mut self, sequence: &str) -> Option<ShortcutId> {
        self.shortcuts.register_str(sequence)
    }

    // ------------------------------------------------------------------
    // Hit testing
    // ------------------------------------------------------------------

    fn handler_matches(&self, entry: &HandlerEntry, kind: InputKind, mask: InputMask) -> bool {
        if !entry.enabled {
            return false;
        }
        match kind {
            InputKind::Pointer(button) => {
                if !mask.allows_pointer(button) {
                    return false;
                }
                entry.kind.accepts_pointer_button(button)
            }
            InputKind::Hover => mask.accepts_hover && entry.kind.is_hover_capable(),
            InputKind::Wheel => mask.accepts_wheel && matches!(entry.kind, HandlerKind::Wheel),
        }
    }

    fn item_accepts_kind(&self, item: &Item, kind: InputKind) -> bool {
        let mask = item.input_mask;
        self.handlers.values().any(|entry| {
            entry.item == item.id() && self.handler_matches(entry, kind, mask)
        })
    }

    fn hit_test_with_filter<F>(
        &self,
        arena: &ItemArena,
        id: ItemId,
        world: Point,
        filter: &F,
    ) -> Option<ItemId>
    where
        F: Fn(&Item) -> bool,
    {
        let item = arena.get(id)?;
        let active = item.visible && item.enabled;
        if !active {
            return None;
        }
        let inv = arena.world_transform(id).inverse()?;
        let local = inv.map_point(world);
        let rect = item.local_rect();
        if item.clip && !rect.contains(local) {
            return None;
        }
        let mut kids: Vec<ItemId> = item.children().to_vec();
        kids.sort_by(|&a, &b| {
            let za = arena.get(a).map(|i| i.z).unwrap_or(0.0);
            let zb = arena.get(b).map(|i| i.z).unwrap_or(0.0);
            za.partial_cmp(&zb).unwrap_or(std::cmp::Ordering::Equal)
        });
        for child in kids.into_iter().rev() {
            if let Some(hit) = self.hit_test_with_filter(arena, child, world, filter) {
                return Some(hit);
            }
        }
        if rect.contains(local) && filter(item) {
            return Some(id);
        }
        None
    }

    fn root_ids(&self, arena: &ItemArena) -> Vec<ItemId> {
        let mut roots: Vec<ItemId> = arena
            .iter()
            .filter(|(_, item)| item.parent().is_none())
            .map(|(id, _)| id)
            .collect();
        roots.sort_by(|&a, &b| {
            let za = arena.get(a).map(|i| i.z).unwrap_or(0.0);
            let zb = arena.get(b).map(|i| i.z).unwrap_or(0.0);
            za.partial_cmp(&zb).unwrap_or(std::cmp::Ordering::Equal)
        });
        roots
    }

    /// Geometric hit-test: topmost visible, enabled item under `world` in
    /// paint/z order, respecting transforms and ancestor clips.
    pub fn hit_test(&self, arena: &ItemArena, world: Point) -> Option<ItemId> {
        let roots = self.root_ids(arena);
        let filter = |_item: &Item| true;
        for root in roots.into_iter().rev() {
            if let Some(hit) = self.hit_test_with_filter(arena, root, world, &filter) {
                return Some(hit);
            }
        }
        None
    }

    /// Input-aware hit-test: topmost item that has an enabled handler matching
    /// `kind`, accepting the item's input mask.
    pub fn hit_test_input(
        &self,
        arena: &ItemArena,
        world: Point,
        kind: InputKind,
    ) -> Option<ItemId> {
        let roots = self.root_ids(arena);
        let filter = |item: &Item| self.item_accepts_kind(item, kind);
        for root in roots.into_iter().rev() {
            if let Some(hit) = self.hit_test_with_filter(arena, root, world, &filter) {
                return Some(hit);
            }
        }
        None
    }

    fn matching_handlers(&self, item: ItemId, kind: InputKind, mask: InputMask) -> Vec<HandlerId> {
        self.handlers
            .values()
            .filter(|entry| entry.item == item && self.handler_matches(entry, kind, mask))
            .map(|entry| entry.id)
            .collect()
    }

    fn collect_hover_node(
        &self,
        arena: &ItemArena,
        id: ItemId,
        world: Point,
        out: &mut Vec<HandlerId>,
    ) {
        let Some(item) = arena.get(id) else {
            return;
        };
        if !item.visible || !item.enabled {
            return;
        }
        let Some(local) = arena.map_from_world(id, world) else {
            return;
        };
        let rect = item.local_rect();
        if item.clip && !rect.contains(local) {
            return;
        }
        let mut kids: Vec<ItemId> = item.children().to_vec();
        kids.sort_by(|&a, &b| {
            let za = arena.get(a).map(|i| i.z).unwrap_or(0.0);
            let zb = arena.get(b).map(|i| i.z).unwrap_or(0.0);
            za.partial_cmp(&zb).unwrap_or(std::cmp::Ordering::Equal)
        });
        for child in kids.into_iter().rev() {
            self.collect_hover_node(arena, child, world, out);
        }
        if rect.contains(local) && item.input_mask.accepts_hover {
            let mask = item.input_mask;
            for entry in self.handlers.values() {
                if entry.item == id && self.handler_matches(entry, InputKind::Hover, mask) {
                    out.push(entry.id);
                }
            }
        }
    }

    fn hover_candidates(&self, arena: &ItemArena, world: Point) -> Vec<HandlerId> {
        let mut out = Vec::new();
        for root in self.root_ids(arena).into_iter().rev() {
            self.collect_hover_node(arena, root, world, &mut out);
        }
        out
    }

    fn update_hover(&mut self, arena: &ItemArena, world: Point) -> Vec<InputEvent> {
        let candidates = self.hover_candidates(arena, world);
        let new_set: BTreeSet<HandlerId> = candidates.iter().copied().collect();
        let mut events = Vec::new();
        for &id in &candidates {
            if !self.hovered.contains(&id) {
                if let Some(entry) = self.handlers.get_mut(&id) {
                    entry.runtime.hovered = true;
                    events.push(InputEvent::HoverEnter {
                        item: entry.item,
                        handler: id,
                    });
                }
            }
        }
        let old: Vec<HandlerId> = self.hovered.iter().copied().collect();
        for id in old {
            if !new_set.contains(&id) {
                if let Some(entry) = self.handlers.get_mut(&id) {
                    entry.runtime.hovered = false;
                    events.push(InputEvent::HoverLeave {
                        item: entry.item,
                        handler: id,
                    });
                }
            }
        }
        self.hovered = new_set;
        events
    }

    /// Clear hover state (pointer left the window).
    pub fn pointer_leave(&mut self) -> Vec<InputEvent> {
        let old: Vec<HandlerId> = self.hovered.iter().copied().collect();
        self.hovered.clear();
        let mut events = Vec::new();
        for id in old {
            if let Some(entry) = self.handlers.get_mut(&id) {
                entry.runtime.hovered = false;
                events.push(InputEvent::HoverLeave {
                    item: entry.item,
                    handler: id,
                });
            }
        }
        events
    }

    // ------------------------------------------------------------------
    // Pointer events
    // ------------------------------------------------------------------

    /// Move the pointer (hover when no button is pressed; dispatches to
    /// captured handlers while a press is active).
    pub fn pointer_move(
        &mut self,
        arena: &mut ItemArena,
        position: Point,
        buttons: PointerButtons,
        modifiers: Modifiers,
    ) -> Vec<InputEvent> {
        self.pointer_pos = position;
        let mut events = Vec::new();
        let active = self.active.clone();
        let target = active
            .as_ref()
            .map(|a| a.target)
            .or_else(|| self.hit_test(arena, position));
        events.push(InputEvent::PointerMove {
            position,
            buttons,
            modifiers,
            target,
        });
        events.extend(self.update_hover(arena, position));

        if let Some(active) = active {
            for handler_id in active.handlers.clone() {
                let Some(entry) = self.handlers.get(&handler_id) else {
                    continue;
                };
                let kind = entry.kind;
                let item = entry.item;
                match kind {
                    HandlerKind::MouseArea(_) => {
                        // MouseArea uses hover/click signals; no per-move
                        // signal is emitted beyond the generic PointerMove.
                    }
                    HandlerKind::Tap(cfg) => {
                        let dist = position.distance(entry.runtime.press_world);
                        if dist > cfg.max_move {
                            if let Some(entry) = self.handlers.get_mut(&handler_id) {
                                entry.runtime.moved_beyond_tap = true;
                            }
                        }
                    }
                    HandlerKind::Drag(cfg) => {
                        let runtime = entry.runtime;
                        let press_world = runtime.press_world;
                        let dx_world = position.x - press_world.x;
                        let dy_world = position.y - press_world.y;
                        let dist = (dx_world * dx_world + dy_world * dy_world).sqrt();
                        let target_item = cfg.target.unwrap_or(item);
                        let started_now;
                        let (allow_x, allow_y, start_x, start_y);
                        if !runtime.drag_active {
                            if dist < cfg.threshold {
                                continue;
                            }
                            if !cfg.x_enabled && !cfg.y_enabled {
                                continue;
                            }
                            let mut ax = cfg.x_enabled;
                            let mut ay = cfg.y_enabled;
                            match cfg.axis_lock {
                                DragAxisLock::Free => {}
                                DragAxisLock::Horizontal => {
                                    ay = false;
                                    ax = cfg.x_enabled;
                                }
                                DragAxisLock::Vertical => {
                                    ax = false;
                                    ay = cfg.y_enabled;
                                }
                                DragAxisLock::Dominant => {
                                    if ax && ay {
                                        if dx_world.abs() >= dy_world.abs() {
                                            ay = false;
                                        } else {
                                            ax = false;
                                        }
                                    }
                                }
                            }
                            if !ax && !ay {
                                continue;
                            }
                            if let Some(entry) = self.handlers.get_mut(&handler_id) {
                                entry.runtime.drag_active = true;
                                entry.runtime.drag_allow_x = ax;
                                entry.runtime.drag_allow_y = ay;
                            }
                            allow_x = ax;
                            allow_y = ay;
                            start_x = runtime.press_target_x;
                            start_y = runtime.press_target_y;
                            started_now = true;
                        } else {
                            allow_x = runtime.drag_allow_x;
                            allow_y = runtime.drag_allow_y;
                            start_x = runtime.press_target_x;
                            start_y = runtime.press_target_y;
                            started_now = false;
                        }
                        if started_now {
                            events.push(InputEvent::DragStarted {
                                item,
                                handler: handler_id,
                                target: target_item,
                                position,
                            });
                        }
                        if !arena.contains(target_item) {
                            continue;
                        }
                        let parent_world = arena.parent_world_transform(target_item);
                        let p0 = parent_world
                            .map_point_inverse(press_world)
                            .unwrap_or(press_world);
                        let p1 = parent_world
                            .map_point_inverse(position)
                            .unwrap_or(position);
                        let dx = if allow_x { p1.x - p0.x } else { 0.0 };
                        let dy = if allow_y { p1.y - p0.y } else { 0.0 };
                        arena.update_geometry(
                            target_item,
                            Some(start_x + dx),
                            Some(start_y + dy),
                            None,
                            None,
                        );
                        events.push(InputEvent::DragUpdated {
                            item,
                            handler: handler_id,
                            target: target_item,
                            position,
                            delta: Point::new(dx, dy),
                        });
                    }
                    HandlerKind::Point(_) => {
                        let active_point = entry.runtime.point_active;
                        if active_point {
                            let local = arena.map_from_world(item, position).unwrap_or(position);
                            if let Some(entry) = self.handlers.get_mut(&handler_id) {
                                entry.runtime.press_local = local;
                            }
                            events.push(InputEvent::PointMoved {
                                item,
                                handler: handler_id,
                                position,
                                local,
                            });
                        }
                    }
                    HandlerKind::Hover | HandlerKind::Wheel => {}
                }
            }
        }
        events
    }

    /// Press a pointer button.
    pub fn pointer_press(
        &mut self,
        arena: &mut ItemArena,
        position: Point,
        button: PointerButton,
        modifiers: Modifiers,
    ) -> Vec<InputEvent> {
        self.pointer_pos = position;
        let mut events = self.update_hover(arena, position);
        let kind = InputKind::Pointer(button);
        let target = self.hit_test_input(arena, position, kind);
        events.push(InputEvent::PointerPress {
            position,
            button,
            modifiers,
            target,
        });
        let Some(target_item) = target else {
            return events;
        };
        let Some(item_ref) = arena.get(target_item) else {
            return events;
        };
        let mask = item_ref.input_mask;
        let matching = self.matching_handlers(target_item, kind, mask);
        if matching.is_empty() {
            return events;
        }
        let local = arena
            .map_from_world(target_item, position)
            .unwrap_or(position);
        for &handler_id in &matching {
            let Some(entry) = self.handlers.get(&handler_id) else {
                continue;
            };
            let handler_kind = entry.kind;
            let item = entry.item;
            match handler_kind {
                HandlerKind::MouseArea(_) => {
                    if let Some(entry) = self.handlers.get_mut(&handler_id) {
                        entry.runtime.pressed = true;
                        entry.runtime.press_world = position;
                        entry.runtime.press_local = arena
                            .map_from_world(item, position)
                            .unwrap_or(local);
                        entry.runtime.press_ms = self.clock_ms;
                    }
                    events.push(InputEvent::MousePressed {
                        item,
                        handler: handler_id,
                        position,
                        button,
                        modifiers,
                    });
                }
                HandlerKind::Tap(_) => {
                    if let Some(entry) = self.handlers.get_mut(&handler_id) {
                        entry.runtime.pressed = true;
                        entry.runtime.press_world = position;
                        entry.runtime.press_local = arena
                            .map_from_world(item, position)
                            .unwrap_or(local);
                        entry.runtime.press_ms = self.clock_ms;
                        entry.runtime.moved_beyond_tap = false;
                    }
                }
                HandlerKind::Drag(cfg) => {
                    let target_item = cfg.target.unwrap_or(item);
                    let (tx, ty) = arena
                        .get(target_item)
                        .map(|t| (t.x(), t.y()))
                        .unwrap_or((0.0, 0.0));
                    if let Some(entry) = self.handlers.get_mut(&handler_id) {
                        entry.runtime.pressed = true;
                        entry.runtime.press_world = position;
                        entry.runtime.press_local = arena
                            .map_from_world(item, position)
                            .unwrap_or(local);
                        entry.runtime.press_ms = self.clock_ms;
                        entry.runtime.press_target_x = tx;
                        entry.runtime.press_target_y = ty;
                        entry.runtime.drag_active = false;
                    }
                }
                HandlerKind::Point(_) => {
                    let local_point = arena.map_from_world(item, position).unwrap_or(local);
                    if let Some(entry) = self.handlers.get_mut(&handler_id) {
                        entry.runtime.pressed = true;
                        entry.runtime.point_active = true;
                        entry.runtime.press_world = position;
                        entry.runtime.press_local = local_point;
                        entry.runtime.press_ms = self.clock_ms;
                    }
                    events.push(InputEvent::PointPressed {
                        item,
                        handler: handler_id,
                        position,
                        local: local_point,
                    });
                }
                HandlerKind::Hover | HandlerKind::Wheel => {}
            }
        }
        self.active = Some(ActivePointer {
            target: target_item,
            button,
            handlers: matching,
        });
        events
    }

    /// Release a pointer button.
    pub fn pointer_release(
        &mut self,
        arena: &mut ItemArena,
        position: Point,
        button: PointerButton,
        modifiers: Modifiers,
    ) -> Vec<InputEvent> {
        self.pointer_pos = position;
        let mut events = self.update_hover(arena, position);
        let active = self.active.clone();
        let target = active.as_ref().map(|a| a.target);
        events.push(InputEvent::PointerRelease {
            position,
            button,
            modifiers,
            target,
        });
        let Some(active) = active else {
            return events;
        };
        if active.button != button {
            return events;
        }
        self.active = None;

        for handler_id in active.handlers.clone() {
            let Some(entry) = self.handlers.get(&handler_id) else {
                continue;
            };
            let kind = entry.kind;
            let item = entry.item;
            let inside = arena
                .map_from_world(item, position)
                .zip(arena.get(item).map(|i| i.local_rect()))
                .map(|(local, rect)| rect.contains(local))
                .unwrap_or(false);
            match kind {
                HandlerKind::MouseArea(cfg) => {
                    let runtime = entry.runtime;
                    if let Some(entry) = self.handlers.get_mut(&handler_id) {
                        entry.runtime.pressed = false;
                    }
                    events.push(InputEvent::MouseReleased {
                        item,
                        handler: handler_id,
                        position,
                        button,
                        modifiers,
                        inside,
                    });
                    if inside {
                        events.push(InputEvent::MouseClicked {
                            item,
                            handler: handler_id,
                            position,
                            button,
                            modifiers,
                        });
                        let is_double = runtime.last_click_button == Some(button)
                            && runtime
                                .last_click_ms
                                .is_some_and(|t| self.clock_ms - t <= cfg.double_click_interval_ms)
                            && runtime.last_click_pos.distance(position)
                                <= cfg.double_click_distance;
                        if is_double {
                            events.push(InputEvent::MouseDoubleClicked {
                                item,
                                handler: handler_id,
                                position,
                                button,
                                modifiers,
                            });
                        }
                        if let Some(entry) = self.handlers.get_mut(&handler_id) {
                            entry.runtime.last_click_ms = Some(self.clock_ms);
                            entry.runtime.last_click_pos = position;
                            entry.runtime.last_click_button = Some(button);
                            if is_double {
                                // A triple click starts a fresh sequence.
                                entry.runtime.last_click_ms = None;
                            }
                        }
                    }
                }
                HandlerKind::Tap(cfg) => {
                    let runtime = entry.runtime;
                    let elapsed = self.clock_ms - runtime.press_ms;
                    if let Some(entry) = self.handlers.get_mut(&handler_id) {
                        entry.runtime.pressed = false;
                    }
                    let moved = runtime.moved_beyond_tap
                        || runtime.press_world.distance(position) > cfg.max_move;
                    if !inside || moved || elapsed > cfg.max_press_ms || elapsed < 0.0 {
                        continue;
                    }
                    events.push(InputEvent::Tap {
                        item,
                        handler: handler_id,
                        position,
                        button,
                    });
                    let is_double = runtime.last_click_button == Some(button)
                        && runtime
                            .last_click_ms
                            .is_some_and(|t| self.clock_ms - t <= cfg.double_click_interval_ms)
                        && runtime.last_click_pos.distance(position)
                            <= cfg.double_click_distance;
                    if is_double {
                        events.push(InputEvent::DoubleTap {
                            item,
                            handler: handler_id,
                            position,
                            button,
                        });
                    }
                    if let Some(entry) = self.handlers.get_mut(&handler_id) {
                        if is_double {
                            entry.runtime.last_click_ms = None;
                        } else {
                            entry.runtime.last_click_ms = Some(self.clock_ms);
                            entry.runtime.last_click_pos = position;
                            entry.runtime.last_click_button = Some(button);
                        }
                    }
                }
                HandlerKind::Drag(cfg) => {
                    let runtime = entry.runtime;
                    let target_item = cfg.target.unwrap_or(item);
                    if let Some(entry) = self.handlers.get_mut(&handler_id) {
                        entry.runtime.pressed = false;
                        entry.runtime.drag_active = false;
                        entry.runtime.drag_allow_x = false;
                        entry.runtime.drag_allow_y = false;
                    }
                    if runtime.drag_active {
                        events.push(InputEvent::DragFinished {
                            item,
                            handler: handler_id,
                            target: target_item,
                            position,
                        });
                    }
                }
                HandlerKind::Point(_) => {
                    let runtime = entry.runtime;
                    if let Some(entry) = self.handlers.get_mut(&handler_id) {
                        entry.runtime.pressed = false;
                        entry.runtime.point_active = false;
                    }
                    if runtime.point_active {
                        let local = arena.map_from_world(item, position).unwrap_or(position);
                        events.push(InputEvent::PointReleased {
                            item,
                            handler: handler_id,
                            position,
                            local,
                        });
                    }
                }
                HandlerKind::Hover | HandlerKind::Wheel => {}
            }
        }
        events
    }

    /// Wheel event at a window position.
    pub fn pointer_wheel(
        &mut self,
        arena: &ItemArena,
        position: Point,
        delta: Point,
        modifiers: Modifiers,
    ) -> Vec<InputEvent> {
        self.pointer_pos = position;
        let target = self.hit_test_input(arena, position, InputKind::Wheel);
        let mut events = vec![InputEvent::PointerWheel {
            position,
            delta,
            modifiers,
            target,
        }];
        if let Some(item) = target {
            let Some(item_ref) = arena.get(item) else {
                return events;
            };
            let mask = item_ref.input_mask;
            let matching = self.matching_handlers(item, InputKind::Wheel, mask);
            for handler in matching {
                events.push(InputEvent::Wheel {
                    item,
                    handler,
                    delta,
                    position,
                    modifiers,
                });
            }
        }
        events
    }

    // ------------------------------------------------------------------
    // Focus and keyboard
    // ------------------------------------------------------------------

    /// Add/reorder an item in the tab focus chain.
    pub fn add_focusable(&mut self, item: ItemId, tab_index: i32) {
        if let Some(existing) = self.focus_chain.iter_mut().find(|f| f.item == item) {
            existing.tab_index = tab_index;
        } else {
            let seq = self.focus_seq;
            self.focus_seq += 1;
            self.focus_chain.push(FocusEntry {
                item,
                tab_index,
                seq,
            });
        }
        self.focus_chain
            .sort_by_key(|f| (f.tab_index, f.seq));
    }

    pub fn remove_focusable(&mut self, item: ItemId) {
        self.focus_chain.retain(|f| f.item != item);
        if self.focused == Some(item) {
            self.focused = None;
        }
    }

    pub fn focus_chain(&self) -> Vec<ItemId> {
        self.focus_chain.iter().map(|f| f.item).collect()
    }

    pub fn focused(&self) -> Option<ItemId> {
        self.focused
    }

    pub fn set_focus(&mut self, item: Option<ItemId>) -> Vec<InputEvent> {
        if self.focused == item {
            return Vec::new();
        }
        let from = self.focused;
        self.focused = item;
        vec![InputEvent::FocusChanged { from, to: item }]
    }

    pub fn focus_next(&mut self) -> Vec<InputEvent> {
        if self.focus_chain.is_empty() {
            return self.set_focus(None);
        }
        let len = self.focus_chain.len();
        let next = match self
            .focused
            .and_then(|f| self.focus_chain.iter().position(|e| e.item == f))
        {
            Some(idx) => self.focus_chain[(idx + 1) % len].item,
            None => self.focus_chain[0].item,
        };
        self.set_focus(Some(next))
    }

    pub fn focus_previous(&mut self) -> Vec<InputEvent> {
        if self.focus_chain.is_empty() {
            return self.set_focus(None);
        }
        let len = self.focus_chain.len();
        let prev = match self
            .focused
            .and_then(|f| self.focus_chain.iter().position(|e| e.item == f))
        {
            Some(idx) => self.focus_chain[(idx + len - 1) % len].item,
            None => self.focus_chain[len - 1].item,
        };
        self.set_focus(Some(prev))
    }

    /// Deliver a key press to the focused item, handle Tab focus traversal and
    /// trigger matching shortcuts.
    pub fn key_press_event(&mut self, event: KeyEvent) -> Vec<InputEvent> {
        let mut events = Vec::new();
        let target = self.focused;
        events.push(InputEvent::KeyPressed {
            target,
            key: event.key,
            text: event.text.clone(),
            modifiers: event.modifiers,
            repeat: event.repeat,
        });
        if event.key == Key::TAB {
            let focus_events = if event.modifiers.contains(Modifiers::SHIFT) {
                self.focus_previous()
            } else {
                self.focus_next()
            };
            events.extend(focus_events);
        }
        for id in self.shortcuts.handle(&event) {
            events.push(InputEvent::ShortcutActivated { shortcut: id });
        }
        events
    }

    pub fn key_press(
        &mut self,
        key: Key,
        modifiers: Modifiers,
        text: Option<&str>,
    ) -> Vec<InputEvent> {
        let mut event = KeyEvent::new(key, modifiers);
        event.text = text.map(|s| s.to_string());
        self.key_press_event(event)
    }

    pub fn key_release(
        &mut self,
        key: Key,
        modifiers: Modifiers,
    ) -> Vec<InputEvent> {
        let target = self.focused;
        vec![InputEvent::KeyReleased {
            target,
            key,
            modifiers,
        }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup_rect(arena: &mut ItemArena, parent: Option<ItemId>, x: f32, y: f32, w: f32, h: f32) -> ItemId {
        let id = arena.create(parent, "Rectangle");
        arena.update_geometry(id, Some(x), Some(y), Some(w), Some(h));
        id
    }

    #[test]
    fn hit_test_respects_z_order_transforms_and_clip() {
        let mut arena = ItemArena::new();
        let root = arena.create(None, "Item");
        arena.update_geometry(root, Some(0.0), Some(0.0), Some(400.0), Some(400.0));
        let under = setup_rect(&mut arena, Some(root), 10.0, 10.0, 100.0, 100.0);
        let over = setup_rect(&mut arena, Some(root), 20.0, 20.0, 100.0, 100.0);
        arena.set_z(over, 5.0);
        let input = InputSystem::new();
        assert_eq!(input.hit_test(&arena, Point::new(50.0, 50.0)), Some(over));
        // Outside the over item but inside the under item.
        assert_eq!(input.hit_test(&arena, Point::new(15.0, 15.0)), Some(under));

        // Rotated item: 100x100 rotated 90deg around center at (50,50) ->
        // covers (0,0)-(100,100) still; use non-square item at offset.
        let rot = setup_rect(&mut arena, Some(root), 200.0, 0.0, 100.0, 20.0);
        arena.set_rotation(rot, 90.0);
        // Center of rot is (250,10), rotated vertical spans x 240..260, y -40..60.
        assert_eq!(
            input.hit_test(&arena, Point::new(250.0, 40.0)),
            Some(rot)
        );
        assert_eq!(input.hit_test(&arena, Point::new(500.0, 10.0)), None);

        // Clipping parent hides a child outside its bounds.
        let clipper = setup_rect(&mut arena, Some(root), 0.0, 200.0, 50.0, 50.0);
        arena.set_clip(clipper, true);
        let child = setup_rect(&mut arena, Some(clipper), 80.0, 0.0, 50.0, 50.0);
        assert_eq!(input.hit_test(&arena, Point::new(100.0, 220.0)), Some(root));
        assert_eq!(input.hit_test(&arena, Point::new(25.0, 220.0)), Some(clipper));
        // Without clip the child is hit outside the parent bounds.
        arena.set_clip(clipper, false);
        assert_eq!(input.hit_test(&arena, Point::new(100.0, 220.0)), Some(child));
    }

    #[test]
    fn hit_test_skips_invisible_and_disabled_subtrees() {
        let mut arena = ItemArena::new();
        let root = setup_rect(&mut arena, None, 0.0, 0.0, 200.0, 200.0);
        let child = setup_rect(&mut arena, Some(root), 10.0, 10.0, 50.0, 50.0);
        let input = InputSystem::new();
        assert_eq!(input.hit_test(&arena, Point::new(20.0, 20.0)), Some(child));
        arena.set_visible(child, false);
        assert_eq!(input.hit_test(&arena, Point::new(20.0, 20.0)), Some(root));
        arena.set_visible(child, true);
        arena.set_enabled(root, false);
        assert_eq!(input.hit_test(&arena, Point::new(20.0, 20.0)), None);
    }

    #[test]
    fn mouse_area_click_double_click_and_hover() {
        let mut arena = ItemArena::new();
        let root = setup_rect(&mut arena, None, 0.0, 0.0, 200.0, 200.0);
        let button = setup_rect(&mut arena, Some(root), 20.0, 20.0, 80.0, 40.0);
        let mut input = InputSystem::new();
        let ma = input.add_mouse_area(
            button,
            MouseAreaConfig {
                hover_enabled: true,
                ..MouseAreaConfig::default()
            },
        );
        let ev = input.pointer_move(&mut arena, Point::new(30.0, 30.0), PointerButtons::NONE, Modifiers::NONE);
        assert!(ev.iter().any(|e| matches!(e, InputEvent::HoverEnter { handler, .. } if *handler == ma)));
        assert!(input.is_hovered(ma));
        let ev = input.pointer_press(&mut arena, Point::new(30.0, 30.0), PointerButton::Left, Modifiers::NONE);
        assert!(ev.iter().any(|e| matches!(e, InputEvent::MousePressed { handler, .. } if *handler == ma)));
        assert!(input.is_pressed(ma));
        let ev = input.pointer_release(&mut arena, Point::new(30.0, 30.0), PointerButton::Left, Modifiers::NONE);
        assert!(ev.iter().any(|e| matches!(e, InputEvent::MouseClicked { handler, .. } if *handler == ma)));
        assert!(!ev.iter().any(|e| matches!(e, InputEvent::MouseDoubleClicked { handler, .. } if *handler == ma)));
        input.advance_time(100.0);
        let _ = input.pointer_press(&mut arena, Point::new(31.0, 30.0), PointerButton::Left, Modifiers::NONE);
        let ev = input.pointer_release(&mut arena, Point::new(31.0, 30.0), PointerButton::Left, Modifiers::NONE);
        assert!(ev.iter().any(|e| matches!(e, InputEvent::MouseDoubleClicked { handler, .. } if *handler == ma)));
        let ev = input.pointer_move(&mut arena, Point::new(150.0, 150.0), PointerButtons::NONE, Modifiers::NONE);
        assert!(ev.iter().any(|e| matches!(e, InputEvent::HoverLeave { handler, .. } if *handler == ma)));
        assert!(!input.is_hovered(ma));
        // Right button ignored by default config.
        let ev = input.pointer_press(&mut arena, Point::new(30.0, 30.0), PointerButton::Right, Modifiers::NONE);
        assert!(!ev.iter().any(|e| matches!(e, InputEvent::MousePressed { .. })));
    }

    #[test]
    fn tap_and_point_handlers() {
        let mut arena = ItemArena::new();
        let item = setup_rect(&mut arena, None, 10.0, 10.0, 100.0, 100.0);
        let mut input = InputSystem::new();
        let tap = input.add_tap_handler(item, TapConfig::default());
        let point = input.add_point_handler(item, PointConfig::default());
        let press_ev = input.pointer_press(&mut arena, Point::new(40.0, 50.0), PointerButton::Left, Modifiers::NONE);
        assert!(press_ev.iter().any(|e| matches!(e, InputEvent::PointPressed { handler, local, .. } if *handler == point && (local.x - 30.0).abs() < 1e-3 && (local.y - 40.0).abs() < 1e-3)));
        assert!(input.is_point_active(point));
        let ev = input.pointer_release(&mut arena, Point::new(40.0, 50.0), PointerButton::Left, Modifiers::NONE);
        assert!(ev.iter().any(|e| matches!(e, InputEvent::Tap { handler, .. } if *handler == tap)));
        assert!(ev.iter().any(|e| matches!(e, InputEvent::PointReleased { handler, local, .. } if *handler == point && (local.x - 30.0).abs() < 1e-3 && (local.y - 40.0).abs() < 1e-3)));
        assert!(!input.is_point_active(point));
        // Press too long does not tap.
        let _ = input.pointer_press(&mut arena, Point::new(40.0, 50.0), PointerButton::Left, Modifiers::NONE);
        input.advance_time(1000.0);
        let ev = input.pointer_release(&mut arena, Point::new(40.0, 50.0), PointerButton::Left, Modifiers::NONE);
        assert!(!ev.iter().any(|e| matches!(e, InputEvent::Tap { .. })));
    }

    #[test]
    fn drag_handler_threshold_axis_lock_and_transform() {
        let mut arena = ItemArena::new();
        let root = setup_rect(&mut arena, None, 0.0, 0.0, 400.0, 400.0);
        let card = setup_rect(&mut arena, Some(root), 100.0, 100.0, 100.0, 60.0);
        let mut input = InputSystem::new();
        let drag = input.add_drag_handler(
            card,
            DragConfig {
                threshold: 10.0,
                axis_lock: DragAxisLock::Dominant,
                ..DragConfig::default()
            },
        );
        let _ = input.pointer_press(&mut arena, Point::new(120.0, 120.0), PointerButton::Left, Modifiers::NONE);
        // Below threshold: no movement.
        let ev = input.pointer_move(&mut arena, Point::new(125.0, 123.0), PointerButtons::LEFT, Modifiers::NONE);
        assert!(!ev.iter().any(|e| matches!(e, InputEvent::DragStarted { .. })));
        assert_eq!(arena.get(card).unwrap().x(), 100.0);
        // Cross threshold horizontally dominant.
        let ev = input.pointer_move(&mut arena, Point::new(145.0, 125.0), PointerButtons::LEFT, Modifiers::NONE);
        assert!(ev.iter().any(|e| matches!(e, InputEvent::DragStarted { handler, .. } if *handler == drag)));
        assert!(input.is_drag_active(drag));
        assert!((arena.get(card).unwrap().x() - 125.0).abs() < 1e-3);
        assert_eq!(arena.get(card).unwrap().y(), 100.0);
        // Further vertical movement is locked out.
        let _ = input.pointer_move(&mut arena, Point::new(155.0, 180.0), PointerButtons::LEFT, Modifiers::NONE);
        assert!((arena.get(card).unwrap().x() - 135.0).abs() < 1e-3);
        assert_eq!(arena.get(card).unwrap().y(), 100.0);
        let ev = input.pointer_release(&mut arena, Point::new(155.0, 180.0), PointerButton::Left, Modifiers::NONE);
        assert!(ev.iter().any(|e| matches!(e, InputEvent::DragFinished { handler, .. } if *handler == drag)));
        assert!(!input.is_drag_active(drag));

        // Rotated/translated parent transform is taken into account.
        let holder = setup_rect(&mut arena, Some(root), 50.0, 50.0, 100.0, 100.0);
        arena.set_transform_origin(holder, crate::item::TransformOrigin::TopLeft);
        let inner = setup_rect(&mut arena, Some(holder), 10.0, 10.0, 30.0, 30.0);
        let _drag2 = input.add_drag_handler(inner, DragConfig { threshold: 0.0, ..DragConfig::default() });
        // Press at world (80,80) = inner local (20,20).
        let _ = input.pointer_press(&mut arena, Point::new(80.0, 80.0), PointerButton::Left, Modifiers::NONE);
        let _ = input.pointer_move(&mut arena, Point::new(90.0, 80.0), PointerButtons::LEFT, Modifiers::NONE);
        assert!((arena.get(inner).unwrap().x() - 20.0).abs() < 1e-3);
        assert!((arena.get(inner).unwrap().y() - 10.0).abs() < 1e-3);
    }

    #[test]
    fn wheel_and_input_mask() {
        let mut arena = ItemArena::new();
        let item = setup_rect(&mut arena, None, 0.0, 0.0, 100.0, 100.0);
        let mut input = InputSystem::new();
        let wheel = input.add_wheel_handler(item);
        let ev = input.pointer_wheel(&mut arena, Point::new(10.0, 10.0), Point::new(0.0, 120.0), Modifiers::NONE);
        assert!(ev.iter().any(|e| matches!(e, InputEvent::Wheel { handler, .. } if *handler == wheel)));
        arena.set_input_mask(item, InputMask::pointer_only());
        let ev = input.pointer_wheel(&mut arena, Point::new(10.0, 10.0), Point::new(0.0, 120.0), Modifiers::NONE);
        assert!(!ev.iter().any(|e| matches!(e, InputEvent::Wheel { .. })));
        // Disabled pointer mask blocks MouseArea.
        let ma = input.add_mouse_area(item, MouseAreaConfig::default());
        let mut disabled = InputMask::default();
        disabled.accepts_pointer = false;
        arena.set_input_mask(item, disabled);
        let ev = input.pointer_press(&mut arena, Point::new(10.0, 10.0), PointerButton::Left, Modifiers::NONE);
        assert!(!ev.iter().any(|e| matches!(e, InputEvent::MousePressed { handler, .. } if *handler == ma)));
    }

    #[test]
    fn focus_chain_keys_and_shortcuts() {
        let mut arena = ItemArena::new();
        let a = setup_rect(&mut arena, None, 0.0, 0.0, 50.0, 50.0);
        let b = setup_rect(&mut arena, None, 60.0, 0.0, 50.0, 50.0);
        let c = setup_rect(&mut arena, None, 120.0, 0.0, 50.0, 50.0);
        let mut input = InputSystem::new();
        input.add_focusable(c, 0);
        input.add_focusable(a, 0);
        input.add_focusable(b, 10);
        assert_eq!(input.focus_chain(), vec![c, a, b]);
        let ev = input.focus_next();
        assert_eq!(input.focused(), Some(c));
        assert!(ev.iter().any(|e| matches!(e, InputEvent::FocusChanged { to: Some(t), .. } if *t == c)));
        let _ = input.focus_next();
        assert_eq!(input.focused(), Some(a));
        let _ = input.focus_next();
        assert_eq!(input.focused(), Some(b));
        let _ = input.focus_next();
        assert_eq!(input.focused(), Some(c));
        let _ = input.focus_previous();
        assert_eq!(input.focused(), Some(b));

        let shortcut = input.register_shortcut_str("Ctrl+Shift+Q").unwrap();
        let ev = input.key_press(
            Key::char('Q'),
            Modifiers::CTRL | Modifiers::SHIFT,
            Some("Q"),
        );
        assert!(ev.iter().any(|e| matches!(e, InputEvent::ShortcutActivated { shortcut: s } if *s == shortcut)));
        assert!(ev.iter().any(|e| matches!(e, InputEvent::KeyPressed { target: Some(t), .. } if *t == b)));
        // Wrong modifiers do not trigger.
        let ev = input.key_press(Key::char('Q'), Modifiers::CTRL, None);
        assert!(!ev.iter().any(|e| matches!(e, InputEvent::ShortcutActivated { .. })));
        // Tab moves focus.
        let _ = input.key_press(Key::TAB, Modifiers::NONE, None);
        assert_eq!(input.focused(), Some(c));
        let _ = input.key_press(Key::TAB, Modifiers::SHIFT, None);
        assert_eq!(input.focused(), Some(b));
        let ev = input.key_release(Key::char('Q'), Modifiers::NONE);
        assert!(ev.iter().any(|e| matches!(e, InputEvent::KeyReleased { key, .. } if *key == Key::char('Q'))));
    }

    #[test]
    fn key_chord_parser_handles_names_and_modifiers() {
        let chord = KeyChord::parse("Ctrl+Alt+Delete").unwrap();
        assert_eq!(chord.key, Key::DELETE);
        assert_eq!(chord.modifiers, Modifiers::CTRL | Modifiers::ALT);
        let chord = KeyChord::parse("F5").unwrap();
        assert_eq!(chord.key, Key::F5);
        assert_eq!(chord.modifiers, Modifiers::NONE);
        assert_eq!(KeyChord::parse("Bogus+Q"), None);
        assert_eq!(Key::from_name("escape"), Some(Key::ESCAPE));
    }
}
