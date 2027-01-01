//! Pure-Rust XKB keymap parser and keyboard translation state.
//!
//! Wayland seats expose an XKB keymap as text through `wl_keyboard.keymap`
//! (format `xkb_keymap_v1`).  This module parses the common sections of that
//! format (`xkb_keycodes`, `xkb_types`, `xkb_symbols`), translates evdev
//! keycodes to keysyms/Unicode with modifier state (Shift, Ctrl, Alt, Super,
//! CapsLock, NumLock, AltGr/Level3), handles basic compose/dead-key
//! sequences and matches keyboard shortcuts.  A built-in US layout is used
//! until a keymap is supplied or if parsing fails.
//!
//! No xkbcommon dependency is required or used.

use std::collections::{BTreeMap, BTreeSet};

use crate::state::KeyState;

// XKB modifier masks as used in xkb_keymap text (`modifiers = Shift+Lock`).
pub const XKB_SHIFT: u32 = 0x01;
pub const XKB_LOCK: u32 = 0x02;
pub const XKB_CONTROL: u32 = 0x04;
pub const XKB_MOD1: u32 = 0x08;
pub const XKB_MOD2: u32 = 0x10;
pub const XKB_MOD3: u32 = 0x20;
pub const XKB_MOD4: u32 = 0x40;
pub const XKB_MOD5: u32 = 0x80;

/// XKB keysym (new-style values, including Unicode `0x01000000 | cp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Keysym(pub u32);

impl Keysym {
    pub const NO_SYMBOL: Self = Self(0);
    pub const SPACE: Self = Self(0x0020);
    pub const APOSTROPHE: Self = Self(0x0027);
    pub const QUOTEDBL: Self = Self(0x0022);
    pub const GRAVE: Self = Self(0x0060);
    pub const COMMA: Self = Self(0x002c);
    pub const PERIOD: Self = Self(0x002e);
    pub const SLASH: Self = Self(0x002f);
    pub const BACKSPACE: Self = Self(0xff08);
    pub const TAB: Self = Self(0xff09);
    pub const RETURN: Self = Self(0xff0d);
    pub const ESCAPE: Self = Self(0xff1b);
    pub const DELETE: Self = Self(0xffff);
    pub const HOME: Self = Self(0xff50);
    pub const LEFT: Self = Self(0xff51);
    pub const UP: Self = Self(0xff52);
    pub const RIGHT: Self = Self(0xff53);
    pub const DOWN: Self = Self(0xff54);
    pub const PAGE_UP: Self = Self(0xff55);
    pub const PAGE_DOWN: Self = Self(0xff56);
    pub const END: Self = Self(0xff57);
    pub const INSERT: Self = Self(0xff63);
    pub const PAUSE: Self = Self(0xff13);
    pub const SCROLL_LOCK: Self = Self(0xff14);
    pub const PRINT: Self = Self(0xff61);
    pub const MENU: Self = Self(0xff67);
    pub const NUM_LOCK: Self = Self(0xff7f);
    pub const KP_ENTER: Self = Self(0xff8d);
    pub const KP_MULTIPLY: Self = Self(0xffaa);
    pub const KP_ADD: Self = Self(0xffab);
    pub const KP_SUBTRACT: Self = Self(0xffad);
    pub const KP_DECIMAL: Self = Self(0xffae);
    pub const KP_DIVIDE: Self = Self(0xffaf);
    pub const KP_0: Self = Self(0xffb0);
    pub const KP_1: Self = Self(0xffb1);
    pub const KP_2: Self = Self(0xffb2);
    pub const KP_3: Self = Self(0xffb3);
    pub const KP_4: Self = Self(0xffb4);
    pub const KP_5: Self = Self(0xffb5);
    pub const KP_6: Self = Self(0xffb6);
    pub const KP_7: Self = Self(0xffb7);
    pub const KP_8: Self = Self(0xffb8);
    pub const KP_9: Self = Self(0xffb9);
    pub const KP_DELETE: Self = Self(0xff9f);
    pub const F1: Self = Self(0xffbe);
    pub const F2: Self = Self(0xffbf);
    pub const F3: Self = Self(0xffc0);
    pub const F4: Self = Self(0xffc1);
    pub const F5: Self = Self(0xffc2);
    pub const F6: Self = Self(0xffc3);
    pub const F7: Self = Self(0xffc4);
    pub const F8: Self = Self(0xffc5);
    pub const F9: Self = Self(0xffc6);
    pub const F10: Self = Self(0xffc7);
    pub const F11: Self = Self(0xffc8);
    pub const F12: Self = Self(0xffc9);
    pub const SHIFT_L: Self = Self(0xffe1);
    pub const SHIFT_R: Self = Self(0xffe2);
    pub const CONTROL_L: Self = Self(0xffe3);
    pub const CONTROL_R: Self = Self(0xffe4);
    pub const CAPS_LOCK: Self = Self(0xffe5);
    pub const META_L: Self = Self(0xffe7);
    pub const META_R: Self = Self(0xffe8);
    pub const ALT_L: Self = Self(0xffe9);
    pub const ALT_R: Self = Self(0xffea);
    pub const SUPER_L: Self = Self(0xffeb);
    pub const SUPER_R: Self = Self(0xffec);
    pub const ISO_LEVEL3_SHIFT: Self = Self(0xfe03);
    pub const MULTI_KEY: Self = Self(0xff20);
    pub const DEAD_GRAVE: Self = Self(0xfe50);
    pub const DEAD_ACUTE: Self = Self(0xfe51);
    pub const DEAD_CIRCUMFLEX: Self = Self(0xfe52);
    pub const DEAD_TILDE: Self = Self(0xfe53);
    pub const DEAD_MACRON: Self = Self(0xfe54);
    pub const DEAD_BREVE: Self = Self(0xfe55);
    pub const DEAD_ABOVEDOT: Self = Self(0xfe56);
    pub const DEAD_DIAERESIS: Self = Self(0xfe57);
    pub const DEAD_ABOVERING: Self = Self(0xfe58);
    pub const DEAD_DOUBLEACUTE: Self = Self(0xfe59);
    pub const DEAD_CARON: Self = Self(0xfe5a);
    pub const DEAD_CEDILLA: Self = Self(0xfe5b);
    pub const DEAD_OGONEK: Self = Self(0xfe5c);
    pub const DEAD_BELOWDOT: Self = Self(0xfe60);
    pub const DEAD_HOOK: Self = Self(0xfe61);
    pub const DEAD_HORN: Self = Self(0xfe62);

    pub const fn raw(self) -> u32 {
        self.0
    }

    /// Convert a keysym to a Unicode scalar when one exists.
    pub fn to_char(self) -> Option<char> {
        let value = self.0;
        if value == 0 {
            return None;
        }
        // Direct Latin-1 range (with XKB's mapping for control keys left out).
        if (0x20..=0x7e).contains(&value) || (0xa0..=0xff).contains(&value) {
            return char::from_u32(value);
        }
        // Unicode keysyms.
        if (0x0100_0000..=0x0110_ffff).contains(&value) {
            return char::from_u32(value & 0x00ff_ffff);
        }
        // Keypad keysyms carry useful digit/operator meaning when NumLock is on.
        match Keysym(value) {
            Keysym::KP_0 => Some('0'),
            Keysym::KP_1 => Some('1'),
            Keysym::KP_2 => Some('2'),
            Keysym::KP_3 => Some('3'),
            Keysym::KP_4 => Some('4'),
            Keysym::KP_5 => Some('5'),
            Keysym::KP_6 => Some('6'),
            Keysym::KP_7 => Some('7'),
            Keysym::KP_8 => Some('8'),
            Keysym::KP_9 => Some('9'),
            Keysym::KP_DECIMAL => Some('.'),
            Keysym::KP_ADD => Some('+'),
            Keysym::KP_SUBTRACT => Some('-'),
            Keysym::KP_MULTIPLY => Some('*'),
            Keysym::KP_DIVIDE => Some('/'),
            _ => None,
        }
    }

    /// Whether this keysym is a dead key (starts a compose sequence).
    pub fn is_dead(self) -> bool {
        (0xfe50..=0xfe93).contains(&self.0)
    }

    pub fn is_modifier(self) -> bool {
        matches!(
            self,
            Keysym::SHIFT_L
                | Keysym::SHIFT_R
                | Keysym::CONTROL_L
                | Keysym::CONTROL_R
                | Keysym::CAPS_LOCK
                | Keysym::META_L
                | Keysym::META_R
                | Keysym::ALT_L
                | Keysym::ALT_R
                | Keysym::SUPER_L
                | Keysym::SUPER_R
                | Keysym::ISO_LEVEL3_SHIFT
                | Keysym::NUM_LOCK
        )
    }
}

/// Public modifier state derived from the XKB modifier masks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub super_key: bool,
    pub caps_lock: bool,
    pub num_lock: bool,
    pub altgr: bool,
}

impl Modifiers {
    pub const NONE: Self = Self {
        shift: false,
        ctrl: false,
        alt: false,
        super_key: false,
        caps_lock: false,
        num_lock: false,
        altgr: false,
    };

    pub fn from_mask(mask: u32) -> Self {
        Self {
            shift: mask & XKB_SHIFT != 0,
            ctrl: mask & XKB_CONTROL != 0,
            alt: mask & XKB_MOD1 != 0,
            super_key: mask & XKB_MOD4 != 0,
            caps_lock: mask & XKB_LOCK != 0,
            num_lock: mask & XKB_MOD2 != 0,
            altgr: mask & XKB_MOD5 != 0,
        }
    }

    pub fn to_mask(self) -> u32 {
        let mut mask = 0;
        if self.shift {
            mask |= XKB_SHIFT;
        }
        if self.ctrl {
            mask |= XKB_CONTROL;
        }
        if self.alt {
            mask |= XKB_MOD1;
        }
        if self.super_key {
            mask |= XKB_MOD4;
        }
        if self.caps_lock {
            mask |= XKB_LOCK;
        }
        if self.num_lock {
            mask |= XKB_MOD2;
        }
        if self.altgr {
            mask |= XKB_MOD5;
        }
        mask
    }

    /// Modifiers relevant for shortcuts (locks excluded).
    pub fn shortcut_bits(self) -> Self {
        Self {
            caps_lock: false,
            num_lock: false,
            ..self
        }
    }

    pub fn has_shortcut_modifier(self) -> bool {
        self.ctrl || self.alt || self.super_key || self.altgr
    }

    /// Whether `self` contains all modifiers in `required` (locks ignored).
    pub fn contains(self, required: Self) -> bool {
        let a = self.shortcut_bits();
        let b = required.shortcut_bits();
        (!b.shift || a.shift)
            && (!b.ctrl || a.ctrl)
            && (!b.alt || a.alt)
            && (!b.super_key || a.super_key)
            && (!b.altgr || a.altgr)
    }
}

/// Shortcut definition matching a key output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyChord {
    /// Raw evdev keycode, if constrained.
    pub keycode: Option<u32>,
    /// Keysym (usually base or shifted symbol), if constrained.
    pub keysym: Option<Keysym>,
    pub modifiers: Modifiers,
    /// Require exact shortcut modifiers when true, subset match otherwise.
    pub exact: bool,
}

impl KeyChord {
    pub fn keycode(keycode: u32, modifiers: Modifiers) -> Self {
        Self {
            keycode: Some(keycode),
            keysym: None,
            modifiers,
            exact: true,
        }
    }

    pub fn keysym(keysym: Keysym, modifiers: Modifiers) -> Self {
        Self {
            keycode: None,
            keysym: Some(keysym),
            modifiers,
            exact: true,
        }
    }

    pub fn with_exact(mut self, exact: bool) -> Self {
        self.exact = exact;
        self
    }

    pub fn matches(&self, output: &KeyOutput) -> bool {
        if !output.pressed {
            return false;
        }
        if let Some(keycode) = self.keycode {
            if output.keycode != keycode {
                return false;
            }
        }
        if let Some(keysym) = self.keysym {
            if output.keysym != keysym && output.base_keysym != keysym {
                return false;
            }
        }
        let have = output.modifiers.shortcut_bits();
        let want = self.modifiers.shortcut_bits();
        if self.exact {
            have == want
        } else {
            have.contains(want)
        }
    }
}

/// Result of translating a key event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyOutput {
    /// Raw evdev keycode (as delivered by `wl_keyboard.key`).
    pub keycode: u32,
    /// Translated keysym including shift/altgr/caps effects.
    pub keysym: Keysym,
    /// Base (unshifted) keysym for the active group.
    pub base_keysym: Keysym,
    pub modifiers: Modifiers,
    pub pressed: bool,
    /// Printable text generated by this event, if any.
    pub text: Option<String>,
    /// True while a compose/dead-key sequence is in progress.
    pub composing: bool,
    /// True when this key was a modifier and only updated state.
    pub modifier: bool,
}

impl KeyOutput {
    pub fn matches_shortcut(&self, chord: &KeyChord) -> bool {
        chord.matches(self)
    }
}

/// Error parsing XKB keymap text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XkbError {
    pub message: String,
}

impl XkbError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for XkbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "XKB keymap error: {}", self.message)
    }
}

impl std::error::Error for XkbError {}

#[derive(Debug, Clone, PartialEq, Eq)]
struct KeyType {
    modifiers: u32,
    preserve: u32,
    /// XKB modifier mask -> 1-based level.
    map: BTreeMap<u32, u32>,
}

impl KeyType {
    fn level_for(&self, mask: u32) -> u32 {
        // Only modifiers named by the type are consumed.
        let active = mask & self.modifiers & !self.preserve;
        if let Some(level) = self.map.get(&active) {
            return *level;
        }
        // CapsLock + Shift cancels out for the usual ALPHABETIC type (no
        // explicit Shift+Lock entry): both latch Level2, so drop both before
        // falling back to dropping only Lock.
        if active & XKB_SHIFT != 0 && active & XKB_LOCK != 0 {
            let without_both = active & !(XKB_SHIFT | XKB_LOCK);
            if let Some(level) = self.map.get(&without_both) {
                return *level;
            }
        }
        let without_lock = active & !XKB_LOCK;
        if let Some(level) = self.map.get(&without_lock) {
            return *level;
        }
        if let Some(level) = self.map.get(&0) {
            return *level;
        }
        // Try a subset match with the largest matching entry.
        self.map
            .iter()
            .filter(|(mods, _)| (**mods & !active) == 0)
            .max_by_key(|(mods, _)| mods.count_ones())
            .map(|(_, level)| *level)
            .unwrap_or(1)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct KeyDef {
    groups: Vec<Vec<Keysym>>,
    type_name: Option<String>,
}

/// Parsed XKB keymap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XkbKeymap {
    keycodes: BTreeMap<String, u32>,
    aliases: BTreeMap<String, String>,
    types: BTreeMap<String, KeyType>,
    keys: BTreeMap<u32, KeyDef>,
    /// XKB keycode -> modifier bit supplied while pressed.
    modifier_maps: BTreeMap<u32, u32>,
}

impl XkbKeymap {
    /// Parse XKB keymap v1 text.  Unknown sections (`xkb_compat`,
    /// `xkb_geometry`) are skipped; keycodes, types and symbols are parsed.
    pub fn parse(text: &str) -> Result<Self, XkbError> {
        let tokens = tokenize(text)?;
        let mut brace_depth = 0i32;
        for token in &tokens {
            match token {
                Tok::Punct('{') => brace_depth += 1,
                Tok::Punct('}') => {
                    brace_depth -= 1;
                    if brace_depth < 0 {
                        return Err(XkbError::new("unmatched '}'"));
                    }
                }
                _ => {}
            }
        }
        if brace_depth != 0 {
            return Err(XkbError::new("unterminated '{' block"));
        }
        let mut parser = Parser::new(tokens);
        let mut keymap = XkbKeymap {
            keycodes: BTreeMap::new(),
            aliases: BTreeMap::new(),
            types: BTreeMap::new(),
            keys: BTreeMap::new(),
            modifier_maps: BTreeMap::new(),
        };
        let mut raw_keys: BTreeMap<String, KeyDef> = BTreeMap::new();
        let mut modifier_names: Vec<(String, String)> = Vec::new();

        while let Some(token) = parser.peek().cloned() {
            match &token {
                Tok::Ident(name) if name == "xkb_keycodes" => {
                    parser.next();
                    parser.skip_optional_string();
                    parser.expect_punct('{')?;
                    parser.parse_keycodes(&mut keymap.keycodes, &mut keymap.aliases)?;
                    parser.skip_optional_punct(';');
                }
                Tok::Ident(name) if name == "xkb_types" => {
                    parser.next();
                    parser.skip_optional_string();
                    parser.expect_punct('{')?;
                    parser.parse_types(&mut keymap.types)?;
                    parser.skip_optional_punct(';');
                }
                Tok::Ident(name) if name == "xkb_symbols" => {
                    parser.next();
                    parser.skip_optional_string();
                    parser.expect_punct('{')?;
                    parser.parse_symbols(&mut raw_keys, &mut modifier_names)?;
                    parser.skip_optional_punct(';');
                }
                Tok::Ident(name) if name == "xkb_keymap" => {
                    // Wrapper block: keep scanning sections inside it.
                    parser.next();
                    parser.skip_optional_string();
                    parser.skip_optional_punct('{');
                }
                Tok::Ident(name) if name == "xkb_compat" || name == "xkb_geometry" => {
                    parser.next();
                    parser.skip_optional_string();
                    if parser.check_punct('{') {
                        parser.skip_balanced_braces()?;
                    } else {
                        parser.skip_optional_punct(';');
                    }
                }
                Tok::Punct('}') | Tok::Punct(';') => {
                    parser.next();
                }
                _ => {
                    parser.next();
                }
            }
        }

        // Resolve modifier_map entries after all key names are known.
        let mut modifiers = BTreeMap::new();
        for (mod_name, key_name) in modifier_names {
            let mask = modifier_name_mask(&mod_name);
            if mask == 0 {
                continue;
            }
            if let Some(code) = resolve_keycode(&keymap.keycodes, &keymap.aliases, &key_name) {
                *modifiers.entry(code).or_insert(0) |= mask;
            }
        }
        keymap.modifier_maps = modifiers;

        // Resolve key names to XKB keycodes.
        for (name, def) in raw_keys {
            let code = resolve_keycode(&keymap.keycodes, &keymap.aliases, &name)
                .or_else(|| builtin_keycode_for_name(&name));
            if let Some(code) = code {
                keymap.keys.insert(code, def);
            }
        }
        Ok(keymap)
    }

    /// Built-in US (pc105) fallback layout, used before a compositor keymap
    /// arrives or if parsing a keymap fails.
    pub fn us_fallback() -> Self {
        let mut keymap = XkbKeymap {
            keycodes: BTreeMap::new(),
            aliases: BTreeMap::new(),
            types: BTreeMap::new(),
            keys: BTreeMap::new(),
            modifier_maps: BTreeMap::new(),
        };
        let mut add = |evdev: u32, syms: &[Keysym], kind: &str| {
            let mut groups = vec![syms.to_vec()];
            if groups[0].is_empty() {
                groups[0].push(Keysym::NO_SYMBOL);
            }
            keymap.keys.insert(
                evdev + 8,
                KeyDef {
                    groups,
                    type_name: Some(kind.to_string()),
                },
            );
        };
        const ALPHA: &str = "ALPHABETIC";
        const TWO: &str = "TWO_LEVEL";
        const ONE: &str = "ONE_LEVEL";

        add(1, &[Keysym::ESCAPE], ONE);
        add(2, &[Keysym(0x31), Keysym(0x21)], TWO); // 1 !
        add(3, &[Keysym(0x32), Keysym(0x40)], TWO); // 2 @
        add(4, &[Keysym(0x33), Keysym(0x23)], TWO); // 3 #
        add(5, &[Keysym(0x34), Keysym(0x24)], TWO); // 4 $
        add(6, &[Keysym(0x35), Keysym(0x25)], TWO); // 5 %
        add(7, &[Keysym(0x36), Keysym(0x5e)], TWO); // 6 ^
        add(8, &[Keysym(0x37), Keysym(0x26)], TWO); // 7 &
        add(9, &[Keysym(0x38), Keysym(0x2a)], TWO); // 8 *
        add(10, &[Keysym(0x39), Keysym(0x28)], TWO); // 9 (
        add(11, &[Keysym(0x30), Keysym(0x29)], TWO); // 0 )
        add(12, &[Keysym(0x2d), Keysym(0x5f)], TWO); // - _
        add(13, &[Keysym(0x3d), Keysym(0x2b)], TWO); // = +
        add(14, &[Keysym::BACKSPACE], ONE);
        add(15, &[Keysym::TAB], ONE);
        for (i, ch) in "qwertyuiop".chars().enumerate() {
            let upper = ch.to_ascii_uppercase() as u32;
            add(16 + i as u32, &[Keysym(ch as u32), Keysym(upper)], ALPHA);
        }
        add(26, &[Keysym(0x5b), Keysym(0x7b)], TWO); // [ {
        add(27, &[Keysym(0x5d), Keysym(0x7d)], TWO); // ] }
        add(28, &[Keysym::RETURN], ONE);
        add(29, &[Keysym::CONTROL_L], ONE);
        for (i, ch) in "asdfghjkl".chars().enumerate() {
            let upper = ch.to_ascii_uppercase() as u32;
            add(30 + i as u32, &[Keysym(ch as u32), Keysym(upper)], ALPHA);
        }
        add(39, &[Keysym(0x3b), Keysym(0x3a)], TWO); // ; :
        add(40, &[Keysym(0x27), Keysym(0x22)], TWO); // ' "
        add(41, &[Keysym(0x60), Keysym(0x7e)], TWO); // ` ~
        add(42, &[Keysym::SHIFT_L], ONE);
        add(43, &[Keysym(0x5c), Keysym(0x7c)], TWO); // \ |
        for (i, ch) in "zxcvbnm".chars().enumerate() {
            let upper = ch.to_ascii_uppercase() as u32;
            add(44 + i as u32, &[Keysym(ch as u32), Keysym(upper)], ALPHA);
        }
        add(51, &[Keysym(0x2c), Keysym(0x3c)], TWO); // , <
        add(52, &[Keysym(0x2e), Keysym(0x3e)], TWO); // . >
        add(53, &[Keysym(0x2f), Keysym(0x3f)], TWO); // / ?
        add(54, &[Keysym::SHIFT_R], ONE);
        add(55, &[Keysym::KP_MULTIPLY], ONE);
        add(56, &[Keysym::ALT_L], ONE);
        add(57, &[Keysym::SPACE], ONE);
        add(58, &[Keysym::CAPS_LOCK], ONE);
        add(59, &[Keysym::F1], ONE);
        add(60, &[Keysym::F2], ONE);
        add(61, &[Keysym::F3], ONE);
        add(62, &[Keysym::F4], ONE);
        add(63, &[Keysym::F5], ONE);
        add(64, &[Keysym::F6], ONE);
        add(65, &[Keysym::F7], ONE);
        add(66, &[Keysym::F8], ONE);
        add(67, &[Keysym::F9], ONE);
        add(68, &[Keysym::F10], ONE);
        add(69, &[Keysym::NUM_LOCK], ONE);
        add(70, &[Keysym::SCROLL_LOCK], ONE);
        add(71, &[Keysym::KP_7], ONE);
        add(72, &[Keysym::KP_8], ONE);
        add(73, &[Keysym::KP_9], ONE);
        add(74, &[Keysym::KP_SUBTRACT], ONE);
        add(75, &[Keysym::KP_4], ONE);
        add(76, &[Keysym::KP_5], ONE);
        add(77, &[Keysym::KP_6], ONE);
        add(78, &[Keysym::KP_ADD], ONE);
        add(79, &[Keysym::KP_1], ONE);
        add(80, &[Keysym::KP_2], ONE);
        add(81, &[Keysym::KP_3], ONE);
        add(82, &[Keysym::KP_0], ONE);
        add(83, &[Keysym::KP_DECIMAL], ONE);
        add(86, &[Keysym(0x3c), Keysym(0x3e), Keysym(0x7c)], TWO); // 102nd
        add(87, &[Keysym::F11], ONE);
        add(88, &[Keysym::F12], ONE);
        add(96, &[Keysym::KP_ENTER], ONE);
        add(97, &[Keysym::CONTROL_R], ONE);
        add(98, &[Keysym::KP_DIVIDE], ONE);
        add(99, &[Keysym::PRINT], ONE);
        add(100, &[Keysym::ALT_R], ONE);
        add(101, &[Keysym::HOME], ONE);
        add(102, &[Keysym::UP], ONE);
        add(103, &[Keysym::PAGE_UP], ONE);
        add(104, &[Keysym::LEFT], ONE);
        add(105, &[Keysym::RIGHT], ONE);
        add(106, &[Keysym::END], ONE);
        add(107, &[Keysym::DOWN], ONE);
        add(108, &[Keysym::PAGE_DOWN], ONE);
        add(109, &[Keysym::INSERT], ONE);
        add(110, &[Keysym::DELETE], ONE);
        add(119, &[Keysym::PAUSE], ONE);
        add(125, &[Keysym::SUPER_L], ONE);
        add(126, &[Keysym::SUPER_R], ONE);
        add(127, &[Keysym::MENU], ONE);
        add(133, &[Keysym(0x2e), Keysym(0x3e)], TWO); // KP separator
        add(135, &[Keysym::MENU], ONE);
        keymap
    }

    pub fn keys(&self) -> impl Iterator<Item = (u32, &[Keysym])> {
        self.keys.iter().map(|(code, def)| {
            (
                code.saturating_sub(8),
                def.groups.first().map(Vec::as_slice).unwrap_or(&[]),
            )
        })
    }

    /// Resolve the key definition for an evdev keycode.
    fn key_def(&self, evdev_keycode: u32) -> Option<&KeyDef> {
        self.keys
            .get(&(evdev_keycode + 8))
            .or_else(|| self.keys.get(&evdev_keycode))
    }

    fn type_for_key(&self, def: &KeyDef) -> Option<KeyType> {
        if let Some(name) = &def.type_name {
            if let Some(ty) = self.types.get(name) {
                return Some(ty.clone());
            }
            return match name.as_str() {
                "ONE_LEVEL" => Some(builtin_type_one()),
                "TWO_LEVEL" | "KEYPAD" => Some(builtin_type_two(false)),
                "ALPHABETIC" | "ALPHABETIC_KEYPAD" => Some(builtin_type_two(true)),
                _ => None,
            };
        }
        let symbols = def.groups.first().map(Vec::as_slice).unwrap_or(&[]);
        if symbols.len() <= 1 {
            Some(builtin_type_one())
        } else {
            let first_char = symbols.first().and_then(|s| s.to_char());
            if first_char.is_some_and(|c| c.is_alphabetic()) {
                Some(builtin_type_two(true))
            } else {
                Some(builtin_type_two(false))
            }
        }
    }

    /// Resolve the active keysym for an evdev keycode and XKB modifier mask.
    pub fn translate(&self, evdev_keycode: u32, xkb_mask: u32, group: u32) -> (Keysym, Keysym) {
        let Some(def) = self.key_def(evdev_keycode) else {
            return (Keysym::NO_SYMBOL, Keysym::NO_SYMBOL);
        };
        if def.groups.is_empty() {
            return (Keysym::NO_SYMBOL, Keysym::NO_SYMBOL);
        }
        let group_index = (group as usize).min(def.groups.len().saturating_sub(1));
        let symbols = &def.groups[group_index];
        if symbols.is_empty() {
            return (Keysym::NO_SYMBOL, Keysym::NO_SYMBOL);
        }
        let base = symbols[0];
        let level = self
            .type_for_key(def)
            .map(|ty| ty.level_for(xkb_mask))
            .unwrap_or(1)
            .max(1) as usize;
        let mut index = (level - 1).min(symbols.len().saturating_sub(1));
        while index > 0 && symbols[index] == Keysym::NO_SYMBOL {
            index -= 1;
        }
        (symbols[index], base)
    }

    fn modifier_mask_for(&self, evdev_keycode: u32, def: &KeyDef) -> u32 {
        let xkb_code = evdev_keycode + 8;
        if let Some(mask) = self.modifier_maps.get(&xkb_code) {
            return *mask;
        }
        for group in &def.groups {
            for sym in group {
                let mask = match *sym {
                    Keysym::SHIFT_L | Keysym::SHIFT_R => XKB_SHIFT,
                    Keysym::CONTROL_L | Keysym::CONTROL_R => XKB_CONTROL,
                    Keysym::CAPS_LOCK => XKB_LOCK,
                    Keysym::ALT_L | Keysym::ALT_R | Keysym::META_L | Keysym::META_R => XKB_MOD1,
                    Keysym::SUPER_L | Keysym::SUPER_R => XKB_MOD4,
                    Keysym::ISO_LEVEL3_SHIFT => XKB_MOD5,
                    Keysym::NUM_LOCK => XKB_MOD2,
                    _ => 0,
                };
                if mask != 0 {
                    return mask;
                }
            }
        }
        0
    }
}

impl Default for XkbKeymap {
    fn default() -> Self {
        Self::us_fallback()
    }
}

fn builtin_type_one() -> KeyType {
    let mut map = BTreeMap::new();
    map.insert(0, 1);
    KeyType {
        modifiers: 0,
        preserve: 0,
        map,
    }
}

fn builtin_type_two(alphabetic: bool) -> KeyType {
    let mut map = BTreeMap::new();
    map.insert(0, 1);
    map.insert(XKB_SHIFT, 2);
    let modifiers = if alphabetic {
        map.insert(XKB_LOCK, 2);
        XKB_SHIFT | XKB_LOCK
    } else {
        XKB_SHIFT
    };
    KeyType {
        modifiers,
        preserve: 0,
        map,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ComposeToken {
    Char(char),
    Dead(&'static str),
    MultiKey,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct ComposeState {
    tokens: Vec<ComposeToken>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComposeStatus {
    Prefix,
    Complete(char),
    Invalid,
}

fn compose_lookup(tokens: &[ComposeToken]) -> ComposeStatus {
    let mut seq = tokens;
    if matches!(seq.first(), Some(ComposeToken::MultiKey)) {
        seq = &seq[1..];
        if seq.is_empty() {
            return ComposeStatus::Prefix;
        }
    }
    if seq.is_empty() {
        return ComposeStatus::Prefix;
    }
    if let ComposeToken::Dead(accent) = seq[0] {
        if seq.len() == 1 {
            return ComposeStatus::Prefix;
        }
        if seq.len() != 2 {
            return ComposeStatus::Invalid;
        }
        let ComposeToken::Char(last) = seq[1] else {
            return ComposeStatus::Invalid;
        };
        return match compose_accent(accent, last) {
            Some(ch) => ComposeStatus::Complete(ch),
            None => ComposeStatus::Invalid,
        };
    }
    let ComposeToken::Char(first) = seq[0] else {
        return ComposeStatus::Invalid;
    };
    if seq.len() == 1 {
        return ComposeStatus::Prefix;
    }
    if seq.len() != 2 {
        return ComposeStatus::Invalid;
    }
    let ComposeToken::Char(last) = seq[1] else {
        return ComposeStatus::Invalid;
    };
    let accent = match first {
        '\'' => Some("acute"),
        '`' => Some("grave"),
        '^' => Some("circumflex"),
        '"' => Some("diaeresis"),
        '~' => Some("tilde"),
        ',' => Some("cedilla"),
        _ => None,
    };
    if let Some(accent) = accent {
        if let Some(ch) = compose_accent(accent, last) {
            return ComposeStatus::Complete(ch);
        }
    }
    match (first, last) {
        ('e', 'a') | ('a', 'e') => ComposeStatus::Complete('æ'),
        ('E', 'A') | ('A', 'E') => ComposeStatus::Complete('Æ'),
        ('o', 'e') => ComposeStatus::Complete('œ'),
        ('O', 'E') => ComposeStatus::Complete('Œ'),
        ('s', 's') => ComposeStatus::Complete('ß'),
        ('S', 'S') => ComposeStatus::Complete('ẞ'),
        ('/', 'o') => ComposeStatus::Complete('ø'),
        ('/', 'O') => ComposeStatus::Complete('Ø'),
        ('-', '>') => ComposeStatus::Complete('→'),
        _ => ComposeStatus::Invalid,
    }
}

fn compose_accent(accent: &str, ch: char) -> Option<char> {
    Some(match (accent, ch) {
        ("acute", 'a') => 'á',
        ("acute", 'e') => 'é',
        ("acute", 'i') => 'í',
        ("acute", 'o') => 'ó',
        ("acute", 'u') => 'ú',
        ("acute", 'y') => 'ý',
        ("acute", 'c') => 'ć',
        ("acute", 'n') => 'ń',
        ("acute", 's') => 'ś',
        ("acute", 'z') => 'ź',
        ("acute", 'A') => 'Á',
        ("acute", 'E') => 'É',
        ("acute", 'I') => 'Í',
        ("acute", 'O') => 'Ó',
        ("acute", 'U') => 'Ú',
        ("acute", 'Y') => 'Ý',
        ("grave", 'a') => 'à',
        ("grave", 'e') => 'è',
        ("grave", 'i') => 'ì',
        ("grave", 'o') => 'ò',
        ("grave", 'u') => 'ù',
        ("grave", 'A') => 'À',
        ("grave", 'E') => 'È',
        ("grave", 'I') => 'Ì',
        ("grave", 'O') => 'Ò',
        ("grave", 'U') => 'Ù',
        ("circumflex", 'a') => 'â',
        ("circumflex", 'e') => 'ê',
        ("circumflex", 'i') => 'î',
        ("circumflex", 'o') => 'ô',
        ("circumflex", 'u') => 'û',
        ("circumflex", 'A') => 'Â',
        ("circumflex", 'E') => 'Ê',
        ("circumflex", 'I') => 'Î',
        ("circumflex", 'O') => 'Ô',
        ("circumflex", 'U') => 'Û',
        ("diaeresis", 'a') => 'ä',
        ("diaeresis", 'e') => 'ë',
        ("diaeresis", 'i') => 'ï',
        ("diaeresis", 'o') => 'ö',
        ("diaeresis", 'u') => 'ü',
        ("diaeresis", 'y') => 'ÿ',
        ("diaeresis", 'A') => 'Ä',
        ("diaeresis", 'E') => 'Ë',
        ("diaeresis", 'I') => 'Ï',
        ("diaeresis", 'O') => 'Ö',
        ("diaeresis", 'U') => 'Ü',
        ("diaeresis", 'Y') => 'Ÿ',
        ("tilde", 'a') => 'ã',
        ("tilde", 'n') => 'ñ',
        ("tilde", 'o') => 'õ',
        ("tilde", 'A') => 'Ã',
        ("tilde", 'N') => 'Ñ',
        ("tilde", 'O') => 'Õ',
        ("cedilla", 'c') => 'ç',
        ("cedilla", 'C') => 'Ç',
        ("abovering", 'a') => 'å',
        ("abovering", 'A') => 'Å',
        _ => return None,
    })
}

fn dead_token(keysym: Keysym) -> Option<ComposeToken> {
    let name = match keysym {
        Keysym::DEAD_GRAVE => "grave",
        Keysym::DEAD_ACUTE => "acute",
        Keysym::DEAD_CIRCUMFLEX => "circumflex",
        Keysym::DEAD_TILDE => "tilde",
        Keysym::DEAD_DIAERESIS => "diaeresis",
        Keysym::DEAD_ABOVERING => "abovering",
        Keysym::DEAD_CEDILLA => "cedilla",
        Keysym::DEAD_MACRON => "macron",
        Keysym::DEAD_BREVE => "breve",
        Keysym::DEAD_ABOVEDOT => "abovedot",
        Keysym::DEAD_DOUBLEACUTE => "doubleacute",
        Keysym::DEAD_CARON => "caron",
        Keysym::DEAD_OGONEK => "ogonek",
        _ => return None,
    };
    Some(ComposeToken::Dead(name))
}

/// Stateful keyboard translator + modifier tracker.
#[derive(Debug, Clone)]
pub struct XkbState {
    keymap: XkbKeymap,
    pressed: BTreeSet<u32>,
    depressed: u32,
    latched: u32,
    locked: u32,
    group: u32,
    modifiers_serial: u32,
    compose: ComposeState,
    last_keymap_error: Option<String>,
}

impl Default for XkbState {
    fn default() -> Self {
        Self::new()
    }
}

impl XkbState {
    /// Create a state with the built-in US fallback keymap.
    pub fn new() -> Self {
        Self::with_keymap(XkbKeymap::us_fallback())
    }

    pub fn with_keymap(keymap: XkbKeymap) -> Self {
        Self {
            keymap,
            pressed: BTreeSet::new(),
            depressed: 0,
            latched: 0,
            locked: 0,
            group: 0,
            modifiers_serial: 0,
            compose: ComposeState::default(),
            last_keymap_error: None,
        }
    }

    pub fn keymap(&self) -> &XkbKeymap {
        &self.keymap
    }

    /// Replace the keymap from XKB keymap v1 text.  On failure the previous
    /// keymap is retained and the error is recorded / returned.
    pub fn set_keymap_text(&mut self, text: &str) -> Result<(), XkbError> {
        match XkbKeymap::parse(text) {
            Ok(keymap) => {
                self.keymap = keymap;
                self.last_keymap_error = None;
                self.compose = ComposeState::default();
                Ok(())
            }
            Err(err) => {
                self.last_keymap_error = Some(err.message.clone());
                Err(err)
            }
        }
    }

    pub fn last_keymap_error(&self) -> Option<&str> {
        self.last_keymap_error.as_deref()
    }

    /// Replace the keymap directly (used by tests and synthetic layouts).
    pub fn set_keymap(&mut self, keymap: XkbKeymap) {
        self.keymap = keymap;
        self.last_keymap_error = None;
        self.compose = ComposeState::default();
    }

    pub fn reset(&mut self) {
        self.pressed.clear();
        self.depressed = 0;
        self.latched = 0;
        self.locked = 0;
        self.group = 0;
        self.compose = ComposeState::default();
    }

    pub fn modifiers(&self) -> Modifiers {
        Modifiers::from_mask(self.effective_mask())
    }

    pub fn modifier_mask(&self) -> u32 {
        self.effective_mask()
    }

    fn effective_mask(&self) -> u32 {
        self.depressed | self.latched | self.locked
    }

    pub fn pressed_keys(&self) -> impl Iterator<Item = u32> + '_ {
        self.pressed.iter().copied()
    }

    pub fn modifiers_serial(&self) -> u32 {
        self.modifiers_serial
    }

    pub fn group(&self) -> u32 {
        self.group
    }

    /// Update modifier state from `wl_keyboard.modifiers`.
    pub fn update_modifiers(
        &mut self,
        serial: u32,
        depressed: u32,
        latched: u32,
        locked: u32,
        group: u32,
    ) {
        self.modifiers_serial = serial;
        self.depressed = depressed;
        self.latched = latched;
        self.locked = locked;
        self.group = group;
    }

    pub fn is_composing(&self) -> bool {
        !self.compose.tokens.is_empty()
    }

    /// Cancel an active compose/dead-key sequence.
    pub fn cancel_compose(&mut self) {
        self.compose.tokens.clear();
    }

    /// Translate without updating state (useful for shortcut hints/tests).
    pub fn translate_key(&self, keycode: u32, modifiers: Modifiers) -> (Keysym, Keysym) {
        self.keymap
            .translate(keycode, modifiers.to_mask(), self.group)
    }

    pub fn keysym_for(&self, keycode: u32, modifiers: Modifiers) -> Keysym {
        self.translate_key(keycode, modifiers).0
    }

    pub fn text_for(&self, keycode: u32, modifiers: Modifiers) -> Option<String> {
        let (keysym, _) = self.translate_key(keycode, modifiers);
        if modifiers.ctrl || modifiers.alt || modifiers.super_key {
            return None;
        }
        keysym.to_char().map(|c| c.to_string())
    }

    /// Feed a raw evdev key event.  Returns translated output for presses and
    /// releases (text is only produced for presses).
    pub fn handle_key(&mut self, keycode: u32, state: KeyState) -> Option<KeyOutput> {
        let def = self.keymap.key_def(keycode).cloned();
        let mask_before = self.effective_mask();
        let modifiers_before = Modifiers::from_mask(mask_before);

        match state {
            KeyState::Pressed => {
                let repeat = !self.pressed.insert(keycode);
                let modifier_mask = def
                    .as_ref()
                    .map(|def| self.keymap.modifier_mask_for(keycode, def))
                    .unwrap_or(0);
                if !repeat && modifier_mask != 0 {
                    if modifier_mask & XKB_LOCK != 0 {
                        self.locked ^= modifier_mask;
                    } else {
                        self.depressed |= modifier_mask;
                    }
                }
                if repeat && modifier_mask != 0 {
                    // Auto-repeat of a modifier key only repeats output.
                }
                let current_mask = self.effective_mask();
                let (keysym, base_keysym) =
                    self.keymap.translate(keycode, current_mask, self.group);
                let modifiers = Modifiers::from_mask(current_mask);
                let is_modifier = modifier_mask != 0 || keysym.is_modifier();

                if is_modifier {
                    return Some(KeyOutput {
                        keycode,
                        keysym,
                        base_keysym,
                        modifiers,
                        pressed: true,
                        text: None,
                        composing: self.is_composing(),
                        modifier: true,
                    });
                }

                // Escape cancels compose sequences.
                if keysym == Keysym::ESCAPE && self.is_composing() {
                    self.compose.tokens.clear();
                    return Some(KeyOutput {
                        keycode,
                        keysym,
                        base_keysym,
                        modifiers,
                        pressed: true,
                        text: None,
                        composing: false,
                        modifier: false,
                    });
                }

                // Start compose on Multi_key / dead keys.
                if keysym == Keysym::MULTI_KEY {
                    self.compose.tokens.clear();
                    self.compose.tokens.push(ComposeToken::MultiKey);
                    return Some(KeyOutput {
                        keycode,
                        keysym,
                        base_keysym,
                        modifiers,
                        pressed: true,
                        text: None,
                        composing: true,
                        modifier: false,
                    });
                }
                if let Some(dead) = dead_token(keysym) {
                    self.compose.tokens.clear();
                    self.compose.tokens.push(dead);
                    return Some(KeyOutput {
                        keycode,
                        keysym,
                        base_keysym,
                        modifiers,
                        pressed: true,
                        text: None,
                        composing: true,
                        modifier: false,
                    });
                }

                if self.is_composing() {
                    let Some(ch) = keysym.to_char() else {
                        self.compose.tokens.clear();
                        return Some(KeyOutput {
                            keycode,
                            keysym,
                            base_keysym,
                            modifiers,
                            pressed: true,
                            text: None,
                            composing: false,
                            modifier: false,
                        });
                    };
                    self.compose.tokens.push(ComposeToken::Char(ch));
                    match compose_lookup(&self.compose.tokens) {
                        ComposeStatus::Complete(composed) => {
                            self.compose.tokens.clear();
                            return Some(KeyOutput {
                                keycode,
                                keysym,
                                base_keysym,
                                modifiers,
                                pressed: true,
                                text: Some(composed.to_string()),
                                composing: false,
                                modifier: false,
                            });
                        }
                        ComposeStatus::Prefix => {
                            return Some(KeyOutput {
                                keycode,
                                keysym,
                                base_keysym,
                                modifiers,
                                pressed: true,
                                text: None,
                                composing: true,
                                modifier: false,
                            });
                        }
                        ComposeStatus::Invalid => {
                            self.compose.tokens.clear();
                            return Some(KeyOutput {
                                keycode,
                                keysym,
                                base_keysym,
                                modifiers,
                                pressed: true,
                                text: None,
                                composing: false,
                                modifier: false,
                            });
                        }
                    }
                }

                let text = if modifiers.ctrl || modifiers.alt || modifiers.super_key {
                    None
                } else {
                    keysym.to_char().map(|c| c.to_string())
                };
                Some(KeyOutput {
                    keycode,
                    keysym,
                    base_keysym,
                    modifiers,
                    pressed: true,
                    text,
                    composing: false,
                    modifier: false,
                })
            }
            KeyState::Released => {
                self.pressed.remove(&keycode);
                let modifier_mask = def
                    .as_ref()
                    .map(|def| self.keymap.modifier_mask_for(keycode, def))
                    .unwrap_or(0);
                if modifier_mask != 0 && modifier_mask & XKB_LOCK == 0 {
                    self.depressed &= !modifier_mask;
                }
                // Translate release with the modifier state that was active
                // before the release (typical compositor used this symbol).
                let (keysym, base_keysym) =
                    self.keymap.translate(keycode, mask_before, self.group);
                Some(KeyOutput {
                    keycode,
                    keysym,
                    base_keysym,
                    modifiers: modifiers_before,
                    pressed: false,
                    text: None,
                    composing: self.is_composing(),
                    modifier: modifier_mask != 0 || keysym.is_modifier(),
                })
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tokenizer / recursive-descent parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Key(String),
    Num(i64),
    Punct(char),
}

fn tokenize(input: &str) -> Result<Vec<Tok>, XkbError> {
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(chars.len());
            continue;
        }
        if c == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '"' {
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                    let escaped = match chars[i] {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        other => other,
                    };
                    s.push(escaped);
                } else {
                    s.push(chars[i]);
                }
                i += 1;
            }
            if i >= chars.len() {
                return Err(XkbError::new("unterminated string literal"));
            }
            i += 1;
            out.push(Tok::Str(s));
            continue;
        }
        if c == '<' {
            i += 1;
            let mut name = String::new();
            while i < chars.len() && chars[i] != '>' {
                name.push(chars[i]);
                i += 1;
            }
            if i >= chars.len() {
                return Err(XkbError::new("unterminated key name"));
            }
            i += 1;
            out.push(Tok::Key(name));
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            if c == '0' && i + 1 < chars.len() && (chars[i + 1] == 'x' || chars[i + 1] == 'X') {
                i += 2;
                let hex_start = i;
                while i < chars.len() && chars[i].is_ascii_hexdigit() {
                    i += 1;
                }
                if i == hex_start {
                    return Err(XkbError::new("invalid hex literal"));
                }
                let text: String = chars[hex_start..i].iter().collect();
                let value = i64::from_str_radix(&text, 16)
                    .map_err(|_| XkbError::new("invalid hex literal"))?;
                out.push(Tok::Num(value));
            } else {
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                let text: String = chars[start..i].iter().collect();
                let value = text
                    .parse::<i64>()
                    .map_err(|_| XkbError::new("invalid number"))?;
                out.push(Tok::Num(value));
            }
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_')
            {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            out.push(Tok::Ident(text));
            continue;
        }
        // Punctuation (including XKB operators and stray symbols).
        out.push(Tok::Punct(c));
        i += 1;
    }
    Ok(out)
}

struct Parser {
    tokens: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn new(tokens: Vec<Tok>) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let tok = self.tokens.get(self.pos).cloned();
        if tok.is_some() {
            self.pos += 1;
        }
        tok
    }

    fn check_punct(&self, c: char) -> bool {
        matches!(self.peek(), Some(Tok::Punct(p)) if *p == c)
    }

    fn skip_optional_punct(&mut self, c: char) -> bool {
        if self.check_punct(c) {
            self.next();
            true
        } else {
            false
        }
    }

    fn skip_optional_string(&mut self) {
        if matches!(self.peek(), Some(Tok::Str(_))) {
            self.next();
        }
    }

    fn expect_punct(&mut self, c: char) -> Result<(), XkbError> {
        match self.next() {
            Some(Tok::Punct(p)) if p == c => Ok(()),
            other => Err(XkbError::new(format!(
                "expected '{c}', found {other:?}"
            ))),
        }
    }

    fn skip_balanced_braces(&mut self) -> Result<(), XkbError> {
        self.expect_punct('{')?;
        let mut depth = 1usize;
        while depth > 0 {
            match self.next() {
                Some(Tok::Punct('{')) => depth += 1,
                Some(Tok::Punct('}')) => depth -= 1,
                Some(_) => {}
                None => return Err(XkbError::new("unterminated '{' block")),
            }
        }
        Ok(())
    }

    fn skip_balanced_brackets(&mut self) -> Result<(), XkbError> {
        self.expect_punct('[')?;
        let mut depth = 1usize;
        while depth > 0 {
            match self.next() {
                Some(Tok::Punct('[')) => depth += 1,
                Some(Tok::Punct(']')) => depth -= 1,
                Some(_) => {}
                None => return Err(XkbError::new("unterminated '[' block")),
            }
        }
        Ok(())
    }

    fn parse_keycodes(
        &mut self,
        keycodes: &mut BTreeMap<String, u32>,
        aliases: &mut BTreeMap<String, String>,
    ) -> Result<(), XkbError> {
        while !self.check_punct('}') {
            let Some(tok) = self.next() else {
                return Err(XkbError::new("unterminated xkb_keycodes section"));
            };
            match tok {
                Tok::Key(name) => {
                    if self.skip_optional_punct('=') {
                        match self.next() {
                            Some(Tok::Num(value)) => {
                                if value >= 0 {
                                    keycodes.insert(name, value as u32);
                                }
                                // Consume optional trailing tokens up to ';'.
                                while !self.check_punct(';') && !self.check_punct('}') {
                                    self.next();
                                }
                                self.skip_optional_punct(';');
                            }
                            Some(Tok::Key(alias)) => {
                                aliases.insert(name, alias);
                                while !self.check_punct(';') && !self.check_punct('}') {
                                    self.next();
                                }
                                self.skip_optional_punct(';');
                            }
                            _ => {
                                self.skip_to_semi_or_brace();
                            }
                        }
                    }
                }
                Tok::Ident(name) if name == "alias" => {
                    if let (Some(Tok::Key(from)), Some(Tok::Punct('=')), Some(Tok::Key(to))) =
                        (self.next(), self.next(), self.next())
                    {
                        aliases.insert(from, to);
                    }
                    self.skip_to_semi_or_brace();
                }
                Tok::Punct('{') => {
                    self.pos -= 1;
                    self.skip_balanced_braces()?;
                }
                _ => {
                    self.skip_statement();
                }
            }
        }
        self.expect_punct('}')
    }

    fn parse_types(&mut self, types: &mut BTreeMap<String, KeyType>) -> Result<(), XkbError> {
        while !self.check_punct('}') {
            let Some(tok) = self.next() else {
                return Err(XkbError::new("unterminated xkb_types section"));
            };
            match tok {
                Tok::Ident(name) if name == "type" => {
                    let type_name = match self.next() {
                        Some(Tok::Str(name)) | Some(Tok::Ident(name)) => name,
                        other => {
                            return Err(XkbError::new(format!(
                                "expected type name, found {other:?}"
                            )))
                        }
                    };
                    self.expect_punct('{')?;
                    let mut ty = KeyType {
                        modifiers: 0,
                        preserve: 0,
                        map: BTreeMap::new(),
                    };
                    while !self.check_punct('}') {
                        let Some(item) = self.next() else {
                            return Err(XkbError::new("unterminated type block"));
                        };
                        match item {
                            Tok::Ident(key) if key == "modifiers" => {
                                self.skip_optional_punct('=');
                                ty.modifiers = self.parse_modifiers_assignment();
                            }
                            Tok::Ident(key) if key == "preserve" => {
                                if self.check_punct('[') {
                                    let _ = self.skip_balanced_brackets();
                                }
                                self.skip_optional_punct('=');
                                ty.preserve = self.parse_modifiers_assignment();
                            }
                            Tok::Ident(key) if key == "map" => {
                                if self.check_punct('[') {
                                    self.next();
                                    let mask = self.parse_mod_expr_until(']');
                                    self.skip_optional_punct(']');
                                    self.skip_optional_punct('=');
                                    if let Some(Tok::Ident(level)) = self.next() {
                                        let level = level
                                            .strip_prefix("Level")
                                            .and_then(|n| n.parse::<u32>().ok())
                                            .unwrap_or(1);
                                        ty.map.insert(mask, level);
                                    }
                                    self.skip_to_semi_or_brace();
                                }
                            }
                            Tok::Punct('{') => {
                                self.pos -= 1;
                                self.skip_balanced_braces()?;
                            }
                            _ => {
                                self.skip_statement();
                            }
                        }
                    }
                    self.expect_punct('}')?;
                    self.skip_optional_punct(';');
                    types.insert(type_name, ty);
                }
                Tok::Punct('{') => {
                    self.pos -= 1;
                    self.skip_balanced_braces()?;
                }
                _ => {
                    self.skip_statement();
                }
            }
        }
        self.expect_punct('}')
    }

    fn parse_symbols(
        &mut self,
        raw_keys: &mut BTreeMap<String, KeyDef>,
        modifier_names: &mut Vec<(String, String)>,
    ) -> Result<(), XkbError> {
        while !self.check_punct('}') {
            let Some(tok) = self.next() else {
                return Err(XkbError::new("unterminated xkb_symbols section"));
            };
            match tok {
                Tok::Ident(name) if name == "key" => {
                    let key_name = match self.next() {
                        Some(Tok::Key(name)) => name,
                        Some(Tok::Ident(_)) => {
                            // `key.type[...]` etc. outside a key block: skip.
                            self.skip_statement();
                            continue;
                        }
                        _ => {
                            self.skip_statement();
                            continue;
                        }
                    };
                    if self.check_punct('[') {
                        let _ = self.skip_balanced_brackets();
                    }
                    if !self.check_punct('{') {
                        self.skip_statement();
                        continue;
                    }
                    self.expect_punct('{')?;
                    let def = self.parse_key_body()?;
                    self.expect_punct('}')?;
                    self.skip_optional_punct(';');
                    if !def.groups.is_empty() || def.type_name.is_some() {
                        raw_keys.insert(key_name, def);
                    }
                }
                Tok::Ident(name) if name == "modifier_map" => {
                    let Some(Tok::Ident(mod_name)) = self.next() else {
                        self.skip_statement();
                        continue;
                    };
                    if self.check_punct('{') {
                        self.next();
                        while !self.check_punct('}') {
                            match self.next() {
                                Some(Tok::Key(key)) => {
                                    modifier_names.push((mod_name.clone(), key));
                                }
                                Some(Tok::Punct(',')) => {}
                                Some(_) => {}
                                None => break,
                            }
                        }
                        self.skip_optional_punct('}');
                    }
                    self.skip_to_semi_or_brace();
                }
                Tok::Ident(name) if name == "replace" || name == "override" || name == "augment" => {
                    // Modifier keywords before a `key <...>` statement: the
                    // next loop iteration parses the key itself.
                }
                Tok::Punct('{') => {
                    self.pos -= 1;
                    self.skip_balanced_braces()?;
                }
                _ => {
                    self.skip_statement();
                }
            }
        }
        self.expect_punct('}')
    }

    fn parse_key_body(&mut self) -> Result<KeyDef, XkbError> {
        let mut def = KeyDef::default();
        while !self.check_punct('}') {
            let Some(tok) = self.next() else {
                return Err(XkbError::new("unterminated key block"));
            };
            match tok {
                Tok::Ident(name) if name == "type" => {
                    if self.check_punct('[') {
                        let _ = self.skip_balanced_brackets();
                    }
                    self.skip_optional_punct('=');
                    if let Some(tok) = self.next() {
                        let type_name = match tok {
                            Tok::Str(s) | Tok::Ident(s) => Some(s),
                            _ => None,
                        };
                        if def.type_name.is_none() {
                            def.type_name = type_name;
                        }
                    }
                }
                Tok::Ident(name) if name == "symbols" => {
                    let mut group = 0usize;
                    if self.check_punct('[') {
                        // parse `[Group1]`
                        self.next();
                        if let Some(Tok::Ident(label)) = self.next() {
                            if let Some(rest) = label.strip_prefix("Group") {
                                if let Ok(index) = rest.parse::<usize>() {
                                    group = index.saturating_sub(1);
                                }
                            }
                        }
                        self.skip_optional_punct(']');
                    }
                    self.skip_optional_punct('=');
                    if self.check_punct('[') {
                        let syms = self.parse_symbol_list()?;
                        if def.groups.len() <= group {
                            def.groups.resize(group + 1, Vec::new());
                        }
                        def.groups[group] = syms;
                    }
                }
                Tok::Punct('[') => {
                    self.pos -= 1;
                    let syms = self.parse_symbol_list()?;
                    def.groups.push(syms);
                }
                Tok::Punct('{') => {
                    self.pos -= 1;
                    self.skip_balanced_braces()?;
                }
                _ => {
                    // Skip one item up to comma/brace; key body entries may be
                    // `virtualMods=Alt`, `repeat=yes`, `actions[...]=...`.
                    while !self.check_punct(',')
                        && !self.check_punct('}')
                        && self.pos < self.tokens.len()
                    {
                        match self.peek() {
                            Some(Tok::Punct('[')) => {
                                let _ = self.skip_balanced_brackets();
                            }
                            Some(Tok::Punct('{')) => {
                                let _ = self.skip_balanced_braces();
                            }
                            _ => {
                                self.next();
                            }
                        }
                    }
                }
            }
            self.skip_optional_punct(',');
        }
        Ok(def)
    }

    fn parse_symbol_list(&mut self) -> Result<Vec<Keysym>, XkbError> {
        self.expect_punct('[')?;
        let mut syms = Vec::new();
        while !self.check_punct(']') {
            let Some(tok) = self.next() else {
                return Err(XkbError::new("unterminated symbol list"));
            };
            match tok {
                Tok::Ident(name) => syms.push(keysym_from_name(&name)),
                Tok::Num(value) => syms.push(Keysym(value as u32)),
                Tok::Str(text) => {
                    let sym = text
                        .chars()
                        .next()
                        .map(|c| Keysym(c as u32))
                        .unwrap_or(Keysym::NO_SYMBOL);
                    syms.push(sym);
                }
                Tok::Key(name) => syms.push(keysym_from_name(&name)),
                Tok::Punct(',') => {}
                Tok::Punct(']') => {
                    self.pos -= 1;
                    break;
                }
                Tok::Punct('{') => {
                    self.pos -= 1;
                    let _ = self.skip_balanced_braces();
                }
                _ => {}
            }
        }
        self.expect_punct(']')?;
        if syms.is_empty() {
            syms.push(Keysym::NO_SYMBOL);
        }
        Ok(syms)
    }

    fn parse_mod_expr_until(&mut self, stop: char) -> u32 {
        let mut mask = 0u32;
        while let Some(tok) = self.peek().cloned() {
            if matches!(tok, Tok::Punct(c) if c == stop) {
                break;
            }
            if matches!(tok, Tok::Punct(';') | Tok::Punct('}')) {
                break;
            }
            match tok {
                Tok::Ident(name) => {
                    mask |= modifier_name_mask(&name);
                    self.next();
                }
                Tok::Punct('+') | Tok::Punct('|') | Tok::Punct('!') | Tok::Punct('~') => {
                    self.next();
                }
                Tok::Punct(',') => {
                    // In `modifiers = ...;` comma is not expected.
                    self.next();
                }
                _ => {
                    self.next();
                }
            }
        }
        mask
    }

    fn skip_statement(&mut self) {
        while let Some(tok) = self.peek().cloned() {
            match tok {
                Tok::Punct(';') => {
                    self.next();
                    break;
                }
                Tok::Punct('}') => break,
                Tok::Punct('{') => {
                    let _ = self.skip_balanced_braces();
                }
                Tok::Punct('[') => {
                    let _ = self.skip_balanced_brackets();
                }
                _ => {
                    self.next();
                }
            }
        }
    }

    fn skip_to_semi_or_brace(&mut self) {
        while let Some(tok) = self.peek() {
            match tok {
                Tok::Punct(';') => {
                    self.next();
                    break;
                }
                Tok::Punct('}') => break,
                _ => {
                    self.next();
                }
            }
        }
    }
}

// Fix up modifier expression parsing: `parse_mod_expr_until_semi` must return
// the mask rather than discarding it.  Kept as a wrapper for readability.
impl Parser {
    fn parse_modifiers_assignment(&mut self) -> u32 {
        let mask = self.parse_mod_expr_until(';');
        self.skip_optional_punct(';');
        mask
    }
}

fn modifier_name_mask(name: &str) -> u32 {
    match name {
        "Shift" => XKB_SHIFT,
        "Lock" | "Caps" | "CapsLock" | "Caps_Lock" => XKB_LOCK,
        "Control" | "Ctrl" => XKB_CONTROL,
        "Mod1" | "Alt" | "Meta" => XKB_MOD1,
        "Mod2" | "NumLock" | "Num_Lock" => XKB_MOD2,
        "Mod3" => XKB_MOD3,
        "Mod4" | "Super" | "Logo" | "Super_L" | "Super_R" => XKB_MOD4,
        "Mod5" | "AltGr" | "LevelThree" | "Level3" | "ISO_Level3_Shift" => XKB_MOD5,
        "None" | "Any" => 0,
        _ => 0,
    }
}

fn resolve_keycode(
    keycodes: &BTreeMap<String, u32>,
    aliases: &BTreeMap<String, String>,
    name: &str,
) -> Option<u32> {
    if let Some(code) = keycodes.get(name) {
        return Some(*code);
    }
    let mut current = name;
    for _ in 0..8 {
        match aliases.get(current) {
            Some(next) => {
                if let Some(code) = keycodes.get(next) {
                    return Some(*code);
                }
                current = next;
            }
            None => break,
        }
    }
    builtin_keycode_for_name(name)
}

fn builtin_keycode_for_name(name: &str) -> Option<u32> {
    // Common pc105 evdev key names -> XKB keycodes (evdev + 8).
    Some(match name {
        "ESC" => 9,
        "AE01" => 10,
        "AE02" => 11,
        "AE03" => 12,
        "AE04" => 13,
        "AE05" => 14,
        "AE06" => 15,
        "AE07" => 16,
        "AE08" => 17,
        "AE09" => 18,
        "AE10" => 19,
        "AE11" => 20,
        "AE12" => 21,
        "BKSP" => 22,
        "TAB" => 23,
        "AD01" => 24,
        "AD02" => 25,
        "AD03" => 26,
        "AD04" => 27,
        "AD05" => 28,
        "AD06" => 29,
        "AD07" => 30,
        "AD08" => 31,
        "AD09" => 32,
        "AD10" => 33,
        "AD11" => 34,
        "AD12" => 35,
        "RTRN" => 36,
        "LCTL" => 37,
        "AB01" => 38,
        "AB02" => 39,
        "AB03" => 40,
        "AB04" => 41,
        "AB05" => 42,
        "AB06" => 43,
        "AB07" => 44,
        "AB08" => 45,
        "AB09" => 46,
        "AB10" => 47,
        "LFSH" => 50,
        "BKSL" => 51,
        "AC01" => 52,
        "AC02" => 53,
        "AC03" => 54,
        "AC04" => 55,
        "AC05" => 56,
        "AC06" => 57,
        "AC07" => 58,
        "AC08" => 59,
        "AC09" => 60,
        "AC10" => 61,
        "RTSH" => 62,
        "KPMU" => 63,
        "LALT" => 64,
        "SPCE" => 65,
        "CAPS" => 66,
        "FK01" => 67,
        "FK02" => 68,
        "FK03" => 69,
        "FK04" => 70,
        "FK05" => 71,
        "FK06" => 72,
        "FK07" => 73,
        "FK08" => 74,
        "FK09" => 75,
        "FK10" => 76,
        "NMLK" => 77,
        "SCLK" => 78,
        "KP7" => 79,
        "KP8" => 80,
        "KP9" => 81,
        "KPSU" => 82,
        "KP4" => 83,
        "KP5" => 84,
        "KP6" => 85,
        "KPAD" => 86,
        "KP1" => 87,
        "KP2" => 88,
        "KP3" => 89,
        "KP0" => 90,
        "KPDL" => 91,
        "KPDV" => 106,
        "KPEN" => 104,
        "RCTL" => 105,
        "RALT" | "LVL3" => 108,
        "HOME" => 110,
        "UP" => 111,
        "PGUP" => 112,
        "LEFT" => 113,
        "RGHT" => 114,
        "END" => 115,
        "DOWN" => 116,
        "PGDN" => 117,
        "INS" => 118,
        "DELE" => 119,
        "FK11" => 95,
        "FK12" => 96,
        "LWIN" => 133,
        "RWIN" => 134,
        "MENU" => 135,
        "SHIFT_L" => 50,
        "SHIFT_R" => 62,
        "PRSC" => 107,
        "PAUS" => 127,
        "MUTE" => 121,
        "VOL-" => 122,
        "VOL+" => 123,
        "POWR" => 124,
        _ => return None,
    })
}

/// Map an XKB keysym name to a keysym value.
pub fn keysym_from_name(name: &str) -> Keysym {
    // Unicode keysyms like U1F600 or U+00E9.
    if let Some(rest) = name.strip_prefix("U+") {
        if let Ok(cp) = u32::from_str_radix(rest, 16) {
            return if cp <= 0xff {
                Keysym(cp)
            } else {
                Keysym(0x0100_0000 | cp)
            };
        }
    }
    if let Some(rest) = name.strip_prefix('U') {
        if (4..=6).contains(&rest.len())
            && rest.chars().all(|c| c.is_ascii_hexdigit())
        {
            if let Ok(cp) = u32::from_str_radix(rest, 16) {
                return if cp <= 0xff {
                    Keysym(cp)
                } else {
                    Keysym(0x0100_0000 | cp)
                };
            }
        }
    }
    let value = match name {
        "NoSymbol" => 0,
        "space" => 0x20,
        "exclam" => 0x21,
        "quotedbl" => 0x22,
        "numbersign" => 0x23,
        "dollar" => 0x24,
        "percent" => 0x25,
        "ampersand" => 0x26,
        "apostrophe" | "quoteright" => 0x27,
        "parenleft" => 0x28,
        "parenright" => 0x29,
        "asterisk" => 0x2a,
        "plus" => 0x2b,
        "comma" => 0x2c,
        "minus" => 0x2d,
        "period" => 0x2e,
        "slash" => 0x2f,
        "0" => 0x30,
        "1" => 0x31,
        "2" => 0x32,
        "3" => 0x33,
        "4" => 0x34,
        "5" => 0x35,
        "6" => 0x36,
        "7" => 0x37,
        "8" => 0x38,
        "9" => 0x39,
        "colon" => 0x3a,
        "semicolon" => 0x3b,
        "less" => 0x3c,
        "equal" => 0x3d,
        "greater" => 0x3e,
        "question" => 0x3f,
        "at" => 0x40,
        "A" => 0x41,
        "B" => 0x42,
        "C" => 0x43,
        "D" => 0x44,
        "E" => 0x45,
        "F" => 0x46,
        "G" => 0x47,
        "H" => 0x48,
        "I" => 0x49,
        "J" => 0x4a,
        "K" => 0x4b,
        "L" => 0x4c,
        "M" => 0x4d,
        "N" => 0x4e,
        "O" => 0x4f,
        "P" => 0x50,
        "Q" => 0x51,
        "R" => 0x52,
        "S" => 0x53,
        "T" => 0x54,
        "U" => 0x55,
        "V" => 0x56,
        "W" => 0x57,
        "X" => 0x58,
        "Y" => 0x59,
        "Z" => 0x5a,
        "bracketleft" => 0x5b,
        "backslash" => 0x5c,
        "bracketright" => 0x5d,
        "asciicircum" => 0x5e,
        "underscore" => 0x5f,
        "grave" | "quoteleft" => 0x60,
        "a" => 0x61,
        "b" => 0x62,
        "c" => 0x63,
        "d" => 0x64,
        "e" => 0x65,
        "f" => 0x66,
        "g" => 0x67,
        "h" => 0x68,
        "i" => 0x69,
        "j" => 0x6a,
        "k" => 0x6b,
        "l" => 0x6c,
        "m" => 0x6d,
        "n" => 0x6e,
        "o" => 0x6f,
        "p" => 0x70,
        "q" => 0x71,
        "r" => 0x72,
        "s" => 0x73,
        "t" => 0x74,
        "u" => 0x75,
        "v" => 0x76,
        "w" => 0x77,
        "x" => 0x78,
        "y" => 0x79,
        "z" => 0x7a,
        "braceleft" => 0x7b,
        "bar" => 0x7c,
        "braceright" => 0x7d,
        "asciitilde" => 0x7e,
        "nobreakspace" => 0xa0,
        "exclamdown" => 0xa1,
        "cent" => 0xa2,
        "sterling" => 0xa3,
        "currency" => 0xa4,
        "yen" => 0xa5,
        "brokenbar" => 0xa6,
        "section" => 0xa7,
        "diaeresis" => 0xa8,
        "copyright" => 0xa9,
        "ordfeminine" => 0xaa,
        "guillemotleft" => 0xab,
        "notsign" => 0xac,
        "hyphen" => 0xad,
        "registered" => 0xae,
        "macron" => 0xaf,
        "degree" => 0xb0,
        "plusminus" => 0xb1,
        "twosuperior" => 0xb2,
        "threesuperior" => 0xb3,
        "acute" => 0xb4,
        "mu" => 0xb5,
        "paragraph" => 0xb6,
        "periodcentered" => 0xb7,
        "cedilla" => 0xb8,
        "onesuperior" => 0xb9,
        "masculine" => 0xba,
        "guillemotright" => 0xbb,
        "onequarter" => 0xbc,
        "onehalf" => 0xbd,
        "threequarters" => 0xbe,
        "questiondown" => 0xbf,
        "Agrave" => 0xc0,
        "Aacute" => 0xc1,
        "Acircumflex" => 0xc2,
        "Atilde" => 0xc3,
        "Adiaeresis" => 0xc4,
        "Aring" => 0xc5,
        "AE" => 0xc6,
        "Ccedilla" => 0xc7,
        "Egrave" => 0xc8,
        "Eacute" => 0xc9,
        "Ecircumflex" => 0xca,
        "Ediaeresis" => 0xcb,
        "Igrave" => 0xcc,
        "Iacute" => 0xcd,
        "Icircumflex" => 0xce,
        "Idiaeresis" => 0xcf,
        "ETH" => 0xd0,
        "Ntilde" => 0xd1,
        "Ograve" => 0xd2,
        "Oacute" => 0xd3,
        "Ocircumflex" => 0xd4,
        "Otilde" => 0xd5,
        "Odiaeresis" => 0xd6,
        "multiply" => 0xd7,
        "Oslash" => 0xd8,
        "Ugrave" => 0xd9,
        "Uacute" => 0xda,
        "Ucircumflex" => 0xdb,
        "Udiaeresis" => 0xdc,
        "Yacute" => 0xdd,
        "THORN" => 0xde,
        "ssharp" => 0xdf,
        "agrave" => 0xe0,
        "aacute" => 0xe1,
        "acircumflex" => 0xe2,
        "atilde" => 0xe3,
        "adiaeresis" => 0xe4,
        "aring" => 0xe5,
        "ae" => 0xe6,
        "ccedilla" => 0xe7,
        "egrave" => 0xe8,
        "eacute" => 0xe9,
        "ecircumflex" => 0xea,
        "ediaeresis" => 0xeb,
        "igrave" => 0xec,
        "iacute" => 0xed,
        "icircumflex" => 0xee,
        "idiaeresis" => 0xef,
        "eth" => 0xf0,
        "ntilde" => 0xf1,
        "ograve" => 0xf2,
        "oacute" => 0xf3,
        "ocircumflex" => 0xf4,
        "otilde" => 0xf5,
        "odiaeresis" => 0xf6,
        "division" => 0xf7,
        "oslash" => 0xf8,
        "ugrave" => 0xf9,
        "uacute" => 0xfa,
        "ucircumflex" => 0xfb,
        "udiaeresis" => 0xfc,
        "yacute" => 0xfd,
        "thorn" => 0xfe,
        "ydiaeresis" => 0xff,
        "BackSpace" => 0xff08,
        "Tab" => 0xff09,
        "Linefeed" => 0xff0a,
        "Clear" => 0xff0b,
        "Return" => 0xff0d,
        "Pause" => 0xff13,
        "Scroll_Lock" => 0xff14,
        "Escape" => 0xff1b,
        "Multi_key" => 0xff20,
        "Kanji" => 0xff21,
        "Home" => 0xff50,
        "Left" => 0xff51,
        "Up" => 0xff52,
        "Right" => 0xff53,
        "Down" => 0xff54,
        "Page_Up" | "Prior" => 0xff55,
        "Page_Down" | "Next" => 0xff56,
        "End" => 0xff57,
        "Begin" => 0xff58,
        "Print" | "PrintScreen" => 0xff61,
        "Insert" => 0xff63,
        "Menu" => 0xff67,
        "Num_Lock" => 0xff7f,
        "KP_Space" => 0xff80,
        "KP_Tab" => 0xff89,
        "KP_Enter" => 0xff8d,
        "KP_F1" => 0xff91,
        "KP_Equal" => 0xffbd,
        "KP_Multiply" => 0xffaa,
        "KP_Add" => 0xffab,
        "KP_Separator" => 0xffac,
        "KP_Subtract" => 0xffad,
        "KP_Decimal" => 0xffae,
        "KP_Divide" => 0xffaf,
        "KP_0" => 0xffb0,
        "KP_1" => 0xffb1,
        "KP_2" => 0xffb2,
        "KP_3" => 0xffb3,
        "KP_4" => 0xffb4,
        "KP_5" => 0xffb5,
        "KP_6" => 0xffb6,
        "KP_7" => 0xffb7,
        "KP_8" => 0xffb8,
        "KP_9" => 0xffb9,
        "KP_Delete" => 0xff9f,
        "F1" => 0xffbe,
        "F2" => 0xffbf,
        "F3" => 0xffc0,
        "F4" => 0xffc1,
        "F5" => 0xffc2,
        "F6" => 0xffc3,
        "F7" => 0xffc4,
        "F8" => 0xffc5,
        "F9" => 0xffc6,
        "F10" => 0xffc7,
        "F11" => 0xffc8,
        "F12" => 0xffc9,
        "Shift_L" => 0xffe1,
        "Shift_R" => 0xffe2,
        "Control_L" => 0xffe3,
        "Control_R" => 0xffe4,
        "Caps_Lock" => 0xffe5,
        "Shift_Lock" => 0xffe6,
        "Meta_L" => 0xffe7,
        "Meta_R" => 0xffe8,
        "Alt_L" => 0xffe9,
        "Alt_R" => 0xffea,
        "Super_L" => 0xffeb,
        "Super_R" => 0xffec,
        "Hyper_L" => 0xffed,
        "Hyper_R" => 0xffee,
        "Delete" => 0xffff,
        "ISO_Level3_Shift" => 0xfe03,
        "ISO_Level5_Shift" => 0xfe11,
        "dead_grave" => 0xfe50,
        "dead_acute" => 0xfe51,
        "dead_circumflex" => 0xfe52,
        "dead_tilde" => 0xfe53,
        "dead_macron" => 0xfe54,
        "dead_breve" => 0xfe55,
        "dead_abovedot" => 0xfe56,
        "dead_diaeresis" => 0xfe57,
        "dead_abovering" => 0xfe58,
        "dead_doubleacute" => 0xfe59,
        "dead_caron" => 0xfe5a,
        "dead_cedilla" => 0xfe5b,
        "dead_ogonek" => 0xfe5c,
        "dead_iota" => 0xfe5d,
        "dead_voiced_sound" => 0xfe5e,
        "dead_semivoiced_sound" => 0xfe5f,
        "dead_belowdot" => 0xfe60,
        "dead_hook" => 0xfe61,
        "dead_horn" => 0xfe62,
        "XF86AudioMute" => 0x1008ff12,
        "XF86AudioLowerVolume" => 0x1008ff11,
        "XF86AudioRaiseVolume" => 0x1008ff13,
        "XF86AudioPlay" => 0x1008ff14,
        "XF86AudioStop" => 0x1008ff15,
        "XF86AudioPrev" => 0x1008ff16,
        "XF86AudioNext" => 0x1008ff17,
        "XF86MonBrightnessDown" => 0x1008ff03,
        "XF86MonBrightnessUp" => 0x1008ff02,
        "XF86Search" => 0x1008ff1b,
        _ => {
            // Single-character symbol names are valid keysyms.
            let mut chars = name.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                c as u32
            } else {
                0
            }
        }
    };
    Keysym(value)
}

impl std::fmt::Display for Keysym {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(c) = self.to_char() {
            write!(f, "{c}")
        } else {
            write!(f, "0x{:x}", self.0)
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    const SYNTHETIC_KEYMAP: &str = r#"
xkb_keymap {
  xkb_keycodes "test" {
    minimum = 8;
    maximum = 255;
    <ESC> = 9;
    <AE01> = 10;
    <AD01> = 24;
    <AD02> = 25;
    <AC01> = 52;
    <AC02> = 53;
    <AC03> = 54;
    <LFSH> = 50;
    <RTSH> = 62;
    <CAPS> = 66;
    <LCTL> = 37;
    <LALT> = 64;
    <LWIN> = 133;
    <RALT> = 108;
  };
  xkb_types "test" {
    virtual_modifiers LevelThree;
    type "ONE_LEVEL" {
      modifiers = none;
      map[None] = Level1;
    };
    type "ALPHABETIC" {
      modifiers = Shift+Lock;
      map[None] = Level1;
      map[Shift] = Level2;
      map[Lock] = Level2;
      level_name[Level1] = "Base";
    };
    type "FOUR_LEVEL" {
      modifiers = Shift+Lock+LevelThree;
      map[None] = Level1;
      map[Shift] = Level2;
      map[LevelThree] = Level3;
      map[Shift+LevelThree] = Level4;
    };
    type "TWO_LEVEL" {
      modifiers = Shift;
      map[None] = Level1;
      map[Shift] = Level2;
    };
  };
  xkb_compat "test" {
    interpret Shift_L { action = SetMods(modifiers = Shift); };
  };
  xkb_symbols "test" {
    name[Group1] = "Synthetic";
    key <AE01> { type[Group1] = "TWO_LEVEL", [ apostrophe, quotedbl ] };
    key <AD01> { type[Group1] = "ALPHABETIC", symbols[Group1] = [ a, A ] };
    key <AD02> { type[Group1] = "FOUR_LEVEL", [ e, E, ae, AE ] };
    key <AC01> { [ s, S ] };
    key <AC02> { [ Multi_key ] };
    key <AC03> { [ dead_acute ] };
    key <ESC> { [ Escape ] };
    key <LFSH> { [ Shift_L ] };
    key <RTSH> { [ Shift_R ] };
    key <CAPS> { [ Caps_Lock ] };
    key <LCTL> { [ Control_L ] };
    key <LALT> { [ Alt_L ] };
    key <LWIN> { [ Super_L ] };
    key <RALT> { [ ISO_Level3_Shift ] };
    modifier_map Shift { <LFSH>, <RTSH> };
    modifier_map Lock { <CAPS> };
    modifier_map Control { <LCTL> };
    modifier_map Mod1 { <LALT> };
    modifier_map Mod4 { <LWIN> };
    modifier_map Mod5 { <RALT> };
  };
  xkb_geometry "test" { description = "ignored"; };
};
"#;

    fn state() -> XkbState {
        let km = XkbKeymap::parse(SYNTHETIC_KEYMAP).expect("parse synthetic keymap");
        XkbState::with_keymap(km)
    }

    #[test]
    fn parses_keycodes_types_and_symbols() {
        let km = XkbKeymap::parse(SYNTHETIC_KEYMAP).unwrap();
        assert_eq!(km.translate(16, 0, 0), (Keysym(0x61), Keysym(0x61)));
        assert_eq!(km.translate(16, XKB_SHIFT, 0).0, Keysym(0x41));
        assert_eq!(km.translate(17, XKB_MOD5, 0).0, Keysym(0xe6));
        assert_eq!(km.translate(17, XKB_SHIFT | XKB_MOD5, 0).0, Keysym(0xc6));
        assert_eq!(km.translate(2, 0, 0).0, Keysym(0x27));
        assert_eq!(km.translate(2, XKB_SHIFT, 0).0, Keysym(0x22));
        assert_eq!(km.translate(99, 0, 0).0, Keysym::NO_SYMBOL);
    }

    #[test]
    fn us_fallback_layout_and_modifiers() {
        let mut xkb = XkbState::new();
        let out = xkb.handle_key(30, KeyState::Pressed).unwrap(); // evdev 30 = a
        assert_eq!(out.text.as_deref(), Some("a"));
        assert_eq!(out.keysym, Keysym(0x61));
        xkb.handle_key(30, KeyState::Released);

        xkb.handle_key(42, KeyState::Pressed); // left shift
        assert!(xkb.modifiers().shift);
        let out = xkb.handle_key(30, KeyState::Pressed).unwrap();
        assert_eq!(out.text.as_deref(), Some("A"));
        assert_eq!(out.modifiers.shift, true);
        xkb.handle_key(30, KeyState::Released);
        xkb.handle_key(42, KeyState::Released);
        assert!(!xkb.modifiers().shift);

        // Caps lock toggles and combines with shift.
        xkb.handle_key(58, KeyState::Pressed);
        xkb.handle_key(58, KeyState::Released);
        assert!(xkb.modifiers().caps_lock);
        let upper = xkb.handle_key(30, KeyState::Pressed).unwrap();
        assert_eq!(upper.text.as_deref(), Some("A"));
        xkb.handle_key(30, KeyState::Released);
        xkb.handle_key(42, KeyState::Pressed);
        let lower = xkb.handle_key(30, KeyState::Pressed).unwrap();
        assert_eq!(lower.text.as_deref(), Some("a"));
        xkb.handle_key(30, KeyState::Released);
        xkb.handle_key(42, KeyState::Released);
        xkb.handle_key(58, KeyState::Pressed);
        xkb.handle_key(58, KeyState::Released);
        assert!(!xkb.modifiers().caps_lock);

        // Shifted digits and punctuation.
        assert_eq!(
            xkb.handle_key(2, KeyState::Pressed).unwrap().text.as_deref(),
            Some("1")
        );
        xkb.handle_key(2, KeyState::Released);
        xkb.handle_key(42, KeyState::Pressed);
        assert_eq!(
            xkb.handle_key(2, KeyState::Pressed).unwrap().text.as_deref(),
            Some("!")
        );
        xkb.handle_key(2, KeyState::Released);
        xkb.handle_key(42, KeyState::Released);
    }

    #[test]
    fn synthetic_keymap_shift_caps_ctrl_alt_super_and_altgr() {
        let mut xkb = state();
        assert_eq!(
            xkb.handle_key(16, KeyState::Pressed).unwrap().text.as_deref(),
            Some("a")
        );
        xkb.handle_key(16, KeyState::Released);

        xkb.handle_key(42, KeyState::Pressed);
        assert_eq!(
            xkb.handle_key(16, KeyState::Pressed).unwrap().text.as_deref(),
            Some("A")
        );
        xkb.handle_key(16, KeyState::Released);
        xkb.handle_key(42, KeyState::Released);

        xkb.handle_key(58, KeyState::Pressed);
        xkb.handle_key(58, KeyState::Released);
        assert_eq!(xkb.modifiers().caps_lock, true);
        assert_eq!(
            xkb.handle_key(16, KeyState::Pressed).unwrap().text.as_deref(),
            Some("A")
        );
        xkb.handle_key(16, KeyState::Released);
        xkb.handle_key(42, KeyState::Pressed);
        assert_eq!(
            xkb.handle_key(16, KeyState::Pressed).unwrap().text.as_deref(),
            Some("a")
        );
        xkb.handle_key(16, KeyState::Released);
        xkb.handle_key(42, KeyState::Released);
        xkb.handle_key(58, KeyState::Pressed);
        xkb.handle_key(58, KeyState::Released);

        xkb.handle_key(100, KeyState::Pressed); // AltGr / LevelThree
        assert!(xkb.modifiers().altgr);
        let out = xkb.handle_key(17, KeyState::Pressed).unwrap(); // evdev 17 = e
        assert_eq!(out.keysym, Keysym(0xe6));
        assert_eq!(out.text.as_deref(), Some("æ"));
        xkb.handle_key(17, KeyState::Released);
        xkb.handle_key(42, KeyState::Pressed);
        let out = xkb.handle_key(17, KeyState::Pressed).unwrap();
        assert_eq!(out.text.as_deref(), Some("Æ"));
        xkb.handle_key(17, KeyState::Released);
        xkb.handle_key(42, KeyState::Released);
        xkb.handle_key(100, KeyState::Released);
        assert!(!xkb.modifiers().altgr);

        // Ctrl/Alt/Super produce no text; shortcuts still match.
        xkb.handle_key(29, KeyState::Pressed); // left ctrl
        xkb.handle_key(44, KeyState::Pressed); // s
        let out = xkb.handle_key(44, KeyState::Pressed).unwrap();
        assert_eq!(out.text, None);
        assert!(out.modifiers.ctrl);
        let chord = KeyChord::keycode(44, Modifiers { ctrl: true, ..Modifiers::NONE });
        assert!(chord.matches(&out));
        assert!(out.matches_shortcut(&chord));
        assert!(!KeyChord::keycode(44, Modifiers { ctrl: true, shift: true, ..Modifiers::NONE }).matches(&out));
        assert!(!out.matches_shortcut(&KeyChord::keysym(Keysym(0x73), Modifiers::NONE)));
        xkb.handle_key(44, KeyState::Released);
        xkb.handle_key(29, KeyState::Released);

        xkb.handle_key(56, KeyState::Pressed); // Alt
        assert!(xkb.modifiers().alt);
        assert_eq!(xkb.handle_key(16, KeyState::Pressed).unwrap().text, None);
        xkb.handle_key(16, KeyState::Released);
        xkb.handle_key(56, KeyState::Released);

        xkb.handle_key(125, KeyState::Pressed); // Super
        assert!(xkb.modifiers().super_key);
        assert_eq!(xkb.handle_key(16, KeyState::Pressed).unwrap().text, None);
        xkb.handle_key(16, KeyState::Released);
        xkb.handle_key(125, KeyState::Released);
    }

    #[test]
    fn compose_sequences_dead_keys_cancel_and_invalid() {
        let mut xkb = state();
        let out = xkb.handle_key(45, KeyState::Pressed).unwrap(); // Multi_key
        assert!(out.composing);
        assert_eq!(out.text, None);
        xkb.handle_key(45, KeyState::Released);
        let out = xkb.handle_key(2, KeyState::Pressed).unwrap(); // apostrophe
        assert!(out.composing);
        xkb.handle_key(2, KeyState::Released);
        let out = xkb.handle_key(16, KeyState::Pressed).unwrap(); // a
        assert_eq!(out.text.as_deref(), Some("á"));
        assert!(!out.composing);
        assert!(!xkb.is_composing());
        xkb.handle_key(16, KeyState::Released);

        // Dead acute + e -> é.
        let out = xkb.handle_key(46, KeyState::Pressed).unwrap(); // dead_acute
        assert!(out.composing);
        xkb.handle_key(46, KeyState::Released);
        let out = xkb.handle_key(17, KeyState::Pressed).unwrap(); // e
        assert_eq!(out.text.as_deref(), Some("é"));
        xkb.handle_key(17, KeyState::Released);

        // Multi_key s s -> ß.
        xkb.handle_key(45, KeyState::Pressed);
        xkb.handle_key(45, KeyState::Released);
        xkb.handle_key(44, KeyState::Pressed);
        xkb.handle_key(44, KeyState::Released);
        let out = xkb.handle_key(44, KeyState::Pressed).unwrap();
        assert_eq!(out.text.as_deref(), Some("ß"));
        xkb.handle_key(44, KeyState::Released);

        // Escape cancels compose.
        xkb.handle_key(45, KeyState::Pressed);
        xkb.handle_key(45, KeyState::Released);
        assert!(xkb.is_composing());
        let out = xkb.handle_key(1, KeyState::Pressed).unwrap();
        assert!(!out.composing);
        assert_eq!(out.keysym, Keysym::ESCAPE);
        assert!(!xkb.is_composing());
        xkb.handle_key(1, KeyState::Released);

        // Invalid sequence resets without emitting text.
        xkb.handle_key(46, KeyState::Pressed);
        xkb.handle_key(46, KeyState::Released);
        let out = xkb.handle_key(2, KeyState::Pressed).unwrap(); // dead_acute + apostrophe invalid
        assert_eq!(out.text, None);
        assert!(!xkb.is_composing());
        xkb.handle_key(2, KeyState::Released);
    }

    #[test]
    fn modifier_events_and_keymap_replace_failure_preserves_previous() {
        let mut xkb = state();
        xkb.update_modifiers(7, XKB_SHIFT, 0, 0, 0);
        assert!(xkb.modifiers().shift);
        assert_eq!(xkb.modifiers_serial(), 7);
        let out = xkb.handle_key(16, KeyState::Pressed).unwrap();
        assert_eq!(out.text.as_deref(), Some("A"));
        xkb.handle_key(16, KeyState::Released);
        xkb.update_modifiers(8, 0, 0, XKB_LOCK, 0);
        assert!(xkb.modifiers().caps_lock);
        assert_eq!(xkb.handle_key(16, KeyState::Pressed).unwrap().text.as_deref(), Some("A"));
        xkb.handle_key(16, KeyState::Released);

        let before = xkb.keysym_for(16, Modifiers::NONE);
        assert!(xkb.set_keymap_text("xkb_keymap { not closed").is_err());
        assert!(xkb.last_keymap_error().is_some());
        assert_eq!(xkb.keysym_for(16, Modifiers::NONE), before);
    }

    #[test]
    fn text_generation_helpers() {
        let xkb = state();
        assert_eq!(xkb.text_for(16, Modifiers::NONE).as_deref(), Some("a"));
        assert_eq!(
            xkb.text_for(16, Modifiers { shift: true, ..Modifiers::NONE }).as_deref(),
            Some("A")
        );
        assert_eq!(
            xkb.text_for(16, Modifiers { ctrl: true, ..Modifiers::NONE }),
            None
        );
        assert_eq!(xkb.keysym_for(1, Modifiers::NONE), Keysym::ESCAPE);
        assert_eq!(Keysym::SPACE.to_char(), Some(' '));
        assert_eq!(keysym_from_name("U+1F600"), Keysym(0x0101_f600));
        assert_eq!(keysym_from_name("Return"), Keysym::RETURN);
    }
}
