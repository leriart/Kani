//! Pure text-input and input-method protocol abstractions.
//!
//! Models the client side of `zwp_text_input_v3` (preedit, commit, delete
//! surrounding text, cursor rectangle, content type, surrounding text and
//! enabled/disabled state) and the input-method side of `zwp_input_method_v2`
//! (activate/deactivate, surrounding text/content type events, preedit and
//! commit requests, serial handshake on `done`).  The high-level
//! [`KeyTextDispatch`] trait models the contract with the Kani engine/QML text
//! input: translated keyboard text is committed, IME edits are applied as
//! preedit/commit/delete operations and shortcuts can be consumed.
//!
//! All transitions are deterministic and headless.

use crate::input::Rect;
use crate::state::{KeyState, SurfaceId};
use crate::xkb::{KeyOutput, Modifiers, XkbState};

/// `zwp_text_input_v3.content_hint` bit flags.
pub mod content_hint {
    pub const NONE: u32 = 0;
    pub const COMPLETION: u32 = 1 << 0;
    pub const SPELLCHECK: u32 = 1 << 1;
    pub const AUTO_CORRECTION: u32 = 1 << 2;
    pub const AUTO_CAPITALIZATION: u32 = 1 << 3;
    pub const LOWERCASE: u32 = 1 << 4;
    pub const UPPERCASE: u32 = 1 << 5;
    pub const TITLECASE: u32 = 1 << 6;
    pub const HIDDEN_TEXT: u32 = 1 << 7;
    pub const SENSITIVE_DATA: u32 = 1 << 8;
    pub const LATIN: u32 = 1 << 9;
    pub const MULTILINE: u32 = 1 << 10;
}

/// `zwp_text_input_v3.content_purpose` values.
pub mod content_purpose {
    pub const NORMAL: u32 = 0;
    pub const ALPHA: u32 = 1;
    pub const DIGITS: u32 = 2;
    pub const NUMBER: u32 = 3;
    pub const PHONE: u32 = 4;
    pub const URL: u32 = 5;
    pub const EMAIL: u32 = 6;
    pub const NAME: u32 = 7;
    pub const PASSWORD: u32 = 8;
    pub const PIN: u32 = 9;
    pub const DATE: u32 = 10;
    pub const TIME: u32 = 11;
    pub const DATETIME: u32 = 12;
    pub const TERMINAL: u32 = 13;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextChangeCause {
    #[default]
    InputMethod,
    Other,
}

impl TextChangeCause {
    pub fn from_wire(value: u32) -> Self {
        if value == 1 {
            TextChangeCause::Other
        } else {
            TextChangeCause::InputMethod
        }
    }

    pub fn to_wire(self) -> u32 {
        match self {
            TextChangeCause::InputMethod => 0,
            TextChangeCause::Other => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ContentType {
    pub hint: u32,
    pub purpose: u32,
}

impl ContentType {
    pub fn new(hint: u32, purpose: u32) -> Self {
        Self { hint, purpose }
    }

    pub fn password() -> Self {
        Self {
            hint: content_hint::SENSITIVE_DATA | content_hint::HIDDEN_TEXT,
            purpose: content_purpose::PASSWORD,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SurroundingText {
    pub text: String,
    pub cursor: u32,
    pub anchor: u32,
}

impl SurroundingText {
    pub fn new(text: impl Into<String>, cursor: u32, anchor: u32) -> Self {
        Self {
            text: text.into(),
            cursor,
            anchor,
        }
    }

    pub fn selection(&self) -> (u32, u32) {
        if self.cursor <= self.anchor {
            (self.cursor, self.anchor)
        } else {
            (self.anchor, self.cursor)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Preedit {
    pub text: String,
    pub cursor_begin: u32,
    pub cursor_end: u32,
}

impl Preedit {
    pub fn new(text: impl Into<String>, cursor_begin: u32, cursor_end: u32) -> Self {
        Self {
            text: text.into(),
            cursor_begin,
            cursor_end,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn cursor(&self) -> (u32, u32) {
        (self.cursor_begin, self.cursor_end)
    }
}

/// Requests sent from the client text-input object to the compositor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextInputRequest {
    Enable,
    Disable,
    SetSurroundingText(SurroundingText),
    SetContentType(ContentType),
    SetCursorRectangle(Rect),
    SetTextChangeCause(TextChangeCause),
    Commit,
}

/// Protocol events sent from the compositor to a `zwp_text_input_v3`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextInputEvent {
    Enter {
        surface: SurfaceId,
    },
    Leave {
        surface: SurfaceId,
    },
    Preedit {
        text: String,
        cursor_begin: u32,
        cursor_end: u32,
    },
    Commit {
        text: String,
    },
    DeleteSurrounding {
        before_length: u32,
        after_length: u32,
    },
    Done {
        serial: u32,
    },
}

/// Edits applied atomically when `done` arrives.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppliedTextEdit {
    pub serial: u32,
    /// Current preedit after this batch (`None` means cleared).
    pub preedit: Option<Preedit>,
    pub preedit_updated: bool,
    pub committed: Option<String>,
    pub delete_surrounding: Option<(u32, u32)>,
}

impl AppliedTextEdit {
    pub fn has_changes(&self) -> bool {
        self.preedit_updated || self.committed.is_some() || self.delete_surrounding.is_some()
    }
}

#[derive(Debug, Clone, Default)]
struct PendingTextInput {
    preedit: Option<Preedit>,
    commit: Option<String>,
    delete: Option<(u32, u32)>,
    has_any: bool,
}

/// Client-side `zwp_text_input_v3` state machine.
#[derive(Debug, Clone, Default)]
pub struct TextInputState {
    enabled: bool,
    active_surface: Option<SurfaceId>,
    entered_surface: Option<SurfaceId>,
    surrounding: Option<SurroundingText>,
    content_type: ContentType,
    cursor_rectangle: Option<Rect>,
    cause: TextChangeCause,
    pending: PendingTextInput,
    preedit: Option<Preedit>,
    commit_log: Vec<String>,
    delete_log: Vec<(u32, u32)>,
    last_done_serial: Option<u32>,
    outbox: Vec<TextInputRequest>,
}

impl TextInputState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn active_surface(&self) -> Option<SurfaceId> {
        self.active_surface
    }

    pub fn entered_surface(&self) -> Option<SurfaceId> {
        self.entered_surface
    }

    pub fn surrounding_text(&self) -> Option<&SurroundingText> {
        self.surrounding.as_ref()
    }

    pub fn content_type(&self) -> ContentType {
        self.content_type
    }

    pub fn cursor_rectangle(&self) -> Option<Rect> {
        self.cursor_rectangle
    }

    pub fn text_change_cause(&self) -> TextChangeCause {
        self.cause
    }

    pub fn preedit(&self) -> Option<&Preedit> {
        self.preedit.as_ref()
    }

    pub fn committed_text(&self) -> &[String] {
        &self.commit_log
    }

    pub fn deleted_surrounding(&self) -> &[(u32, u32)] {
        &self.delete_log
    }

    pub fn last_done_serial(&self) -> Option<u32> {
        self.last_done_serial
    }

    pub fn take_requests(&mut self) -> Vec<TextInputRequest> {
        std::mem::take(&mut self.outbox)
    }

    /// Enable text input for a surface and queue the protocol requests.
    pub fn enable(&mut self, surface: SurfaceId) {
        self.enabled = true;
        self.active_surface = Some(surface);
        self.outbox.push(TextInputRequest::Enable);
        self.outbox
            .push(TextInputRequest::SetContentType(self.content_type));
        self.outbox
            .push(TextInputRequest::SetTextChangeCause(self.cause));
        if let Some(surrounding) = &self.surrounding {
            self.outbox
                .push(TextInputRequest::SetSurroundingText(surrounding.clone()));
        }
        if let Some(rect) = self.cursor_rectangle {
            self.outbox.push(TextInputRequest::SetCursorRectangle(rect));
        }
        self.outbox.push(TextInputRequest::Commit);
    }

    /// Disable text input, clearing any active preedit.
    pub fn disable(&mut self) {
        self.enabled = false;
        self.active_surface = None;
        self.entered_surface = None;
        self.preedit = None;
        self.pending = PendingTextInput::default();
        self.outbox.push(TextInputRequest::Disable);
        self.outbox.push(TextInputRequest::Commit);
    }

    pub fn set_surrounding_text(&mut self, text: impl Into<String>, cursor: u32, anchor: u32) {
        let surrounding = SurroundingText::new(text, cursor, anchor);
        self.surrounding = Some(surrounding.clone());
        self.outbox
            .push(TextInputRequest::SetSurroundingText(surrounding));
    }

    pub fn set_content_type(&mut self, hint: u32, purpose: u32) {
        self.content_type = ContentType::new(hint, purpose);
        self.outbox
            .push(TextInputRequest::SetContentType(self.content_type));
    }

    pub fn set_cursor_rectangle(&mut self, rect: Rect) {
        self.cursor_rectangle = Some(rect);
        self.outbox.push(TextInputRequest::SetCursorRectangle(rect));
    }

    pub fn set_text_change_cause(&mut self, cause: TextChangeCause) {
        self.cause = cause;
        self.outbox
            .push(TextInputRequest::SetTextChangeCause(cause));
    }

    /// Queue the `zwp_text_input_v3.commit` request flushing state changes.
    pub fn commit(&mut self) {
        self.outbox.push(TextInputRequest::Commit);
    }

    /// Cancel local preedit (e.g. focus loss or explicit IME cancel).
    pub fn cancel_preedit(&mut self) -> Option<Preedit> {
        self.pending.preedit = None;
        self.pending.has_any = self.pending.commit.is_some() || self.pending.delete.is_some();
        self.preedit.take()
    }

    /// Handle a compositor text-input event, applying pending edits on `done`.
    pub fn handle_event(&mut self, event: TextInputEvent) -> Option<AppliedTextEdit> {
        match event {
            TextInputEvent::Enter { surface } => {
                self.entered_surface = Some(surface);
            }
            TextInputEvent::Leave { surface } => {
                if self.entered_surface == Some(surface) {
                    self.entered_surface = None;
                }
                if self.active_surface == Some(surface) {
                    self.preedit = None;
                    self.pending = PendingTextInput::default();
                }
            }
            TextInputEvent::Preedit {
                text,
                cursor_begin,
                cursor_end,
            } => {
                self.pending.preedit = Some(Preedit::new(text, cursor_begin, cursor_end));
                self.pending.has_any = true;
            }
            TextInputEvent::Commit { text } => {
                self.pending.commit = Some(text);
                self.pending.has_any = true;
            }
            TextInputEvent::DeleteSurrounding {
                before_length,
                after_length,
            } => {
                self.pending.delete = Some((before_length, after_length));
                self.pending.has_any = true;
            }
            TextInputEvent::Done { serial } => {
                self.last_done_serial = Some(serial);
                let pending = std::mem::take(&mut self.pending);
                let mut edit = AppliedTextEdit {
                    serial,
                    preedit: self.preedit.clone(),
                    preedit_updated: false,
                    committed: None,
                    delete_surrounding: pending.delete,
                };
                if let Some((before, after)) = pending.delete {
                    self.delete_log.push((before, after));
                }
                // A commit finalizes composition and clears any preedit.
                if pending.commit.is_some() {
                    if self.preedit.take().is_some() {
                        edit.preedit_updated = true;
                    }
                } else if let Some(preedit) = pending.preedit {
                    edit.preedit_updated = true;
                    if preedit.text.is_empty() {
                        self.preedit = None;
                    } else {
                        self.preedit = Some(preedit);
                    }
                }
                edit.preedit = self.preedit.clone();
                if edit.preedit.is_some() || edit.preedit_updated {
                    edit.preedit_updated = true;
                }
                if let Some(commit) = pending.commit {
                    self.commit_log.push(commit.clone());
                    edit.committed = Some(commit);
                }
                let _ = pending.has_any;
                return Some(edit);
            }
        }
        None
    }

    /// Clear all transient state (used on surface destroy).
    pub fn reset(&mut self) {
        self.enabled = false;
        self.active_surface = None;
        self.entered_surface = None;
        self.pending = PendingTextInput::default();
        self.preedit = None;
    }
}

/// Events sent from the compositor to `zwp_input_method_v2`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputMethodEvent {
    Activate,
    Deactivate,
    SurroundingText(SurroundingText),
    TextChangeCause(TextChangeCause),
    ContentType(ContentType),
    Done { serial: u32 },
    Unavailable,
}

/// Requests sent from `zwp_input_method_v2` to the compositor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputMethodRequest {
    CommitString(String),
    SetPreeditString {
        text: String,
        cursor_begin: u32,
        cursor_end: u32,
    },
    DeleteSurroundingText {
        before_length: u32,
        after_length: u32,
    },
    Commit {
        serial: u32,
    },
    GrabKeyboard,
    /// Create a popup surface wrapping `surface` (the IME candidate window).
    /// The model records the requested surface so the live client can call
    /// `zwp_input_method_v2.get_input_popup_surface` with that `wl_surface`.
    GetInputPopupSurface {
        surface: Option<SurfaceId>,
    },
}

/// Server/IME-side `zwp_input_method_v2` state machine.
#[derive(Debug, Clone, Default)]
pub struct InputMethodState {
    active: bool,
    unavailable: bool,
    surrounding: Option<SurroundingText>,
    content_type: ContentType,
    cause: TextChangeCause,
    preedit: Option<Preedit>,
    last_done_serial: Option<u32>,
    /// Running count of `done` events. On the `zwp_input_method_v2` wire
    /// `done` has no serial argument; the commit serial is this count.
    done_count: u32,
    /// `wl_surface` currently wrapped as the IME popup (`None` until the
    /// host supplies one via [`Self::set_popup_surface`]).
    popup_surface: Option<SurfaceId>,
    /// Whether the compositor has granted a keyboard grab
    /// (`zwp_input_method_keyboard_grab_v2` created).
    keyboard_grabbed: bool,
    outbox: Vec<InputMethodRequest>,
}

impl InputMethodState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn is_unavailable(&self) -> bool {
        self.unavailable
    }

    pub fn surrounding_text(&self) -> Option<&SurroundingText> {
        self.surrounding.as_ref()
    }

    pub fn content_type(&self) -> ContentType {
        self.content_type
    }

    pub fn text_change_cause(&self) -> TextChangeCause {
        self.cause
    }

    pub fn preedit(&self) -> Option<&Preedit> {
        self.preedit.as_ref()
    }

    pub fn last_done_serial(&self) -> Option<u32> {
        self.last_done_serial
    }

    pub fn take_requests(&mut self) -> Vec<InputMethodRequest> {
        std::mem::take(&mut self.outbox)
    }

    pub fn handle_event(&mut self, event: InputMethodEvent) {
        match event {
            InputMethodEvent::Activate => {
                self.active = true;
                self.unavailable = false;
            }
            InputMethodEvent::Deactivate => {
                self.active = false;
                self.preedit = None;
                self.keyboard_grabbed = false;
            }
            InputMethodEvent::SurroundingText(surrounding) => {
                self.surrounding = Some(surrounding);
            }
            InputMethodEvent::TextChangeCause(cause) => {
                self.cause = cause;
            }
            InputMethodEvent::ContentType(content_type) => {
                self.content_type = content_type;
            }
            InputMethodEvent::Done { serial } => {
                // `zwp_input_method_v2.done` has no wire serial (the commit
                // serial is the done count). Callers feeding raw wire events
                // pass the counted serial; synthetic callers may pass their
                // own serial, which we adopt while still tracking the count.
                self.done_count = self.done_count.saturating_add(1);
                self.last_done_serial = Some(if serial != 0 { serial } else { self.done_count });
            }
            InputMethodEvent::Unavailable => {
                self.unavailable = true;
                self.active = false;
                self.keyboard_grabbed = false;
            }
        }
    }

    pub fn commit_string(&mut self, text: impl Into<String>) -> bool {
        if !self.active {
            return false;
        }
        self.preedit = None;
        self.outbox
            .push(InputMethodRequest::CommitString(text.into()));
        true
    }

    pub fn set_preedit_string(
        &mut self,
        text: impl Into<String>,
        cursor_begin: u32,
        cursor_end: u32,
    ) -> bool {
        if !self.active {
            return false;
        }
        let text = text.into();
        if text.is_empty() {
            self.preedit = None;
        } else {
            self.preedit = Some(Preedit::new(text.clone(), cursor_begin, cursor_end));
        }
        self.outbox.push(InputMethodRequest::SetPreeditString {
            text,
            cursor_begin,
            cursor_end,
        });
        true
    }

    pub fn delete_surrounding_text(&mut self, before_length: u32, after_length: u32) -> bool {
        if !self.active {
            return false;
        }
        self.outbox.push(InputMethodRequest::DeleteSurroundingText {
            before_length,
            after_length,
        });
        true
    }

    /// Request the compositor to apply the pending input-method state using
    /// the serial from the most recent `done` event.
    pub fn commit(&mut self) -> Option<u32> {
        if !self.active {
            return None;
        }
        let serial = self.last_done_serial?;
        self.outbox.push(InputMethodRequest::Commit { serial });
        Some(serial)
    }

    pub fn grab_keyboard(&mut self) -> bool {
        if !self.active {
            return false;
        }
        self.outbox.push(InputMethodRequest::GrabKeyboard);
        true
    }

    /// Record the `wl_surface` the IME popup should wrap. The live client
    /// passes the host's live `wl_surface` for this model surface when it
    /// handles the resulting `GetInputPopupSurface` request.
    pub fn set_popup_surface(&mut self, surface: Option<SurfaceId>) {
        self.popup_surface = surface;
    }

    pub fn popup_surface(&self) -> Option<SurfaceId> {
        self.popup_surface
    }

    pub fn done_count(&self) -> u32 {
        self.done_count
    }

    pub fn keyboard_grabbed(&self) -> bool {
        self.keyboard_grabbed
    }

    pub fn set_keyboard_grabbed(&mut self, grabbed: bool) {
        self.keyboard_grabbed = grabbed;
    }

    pub fn get_input_popup_surface(&mut self) -> bool {
        if !self.active {
            return false;
        }
        self.outbox.push(InputMethodRequest::GetInputPopupSurface {
            surface: self.popup_surface,
        });
        true
    }

    pub fn cancel_preedit(&mut self) -> Option<Preedit> {
        let previous = self.preedit.take();
        self.outbox.push(InputMethodRequest::SetPreeditString {
            text: String::new(),
            cursor_begin: 0,
            cursor_end: 0,
        });
        previous
    }

    pub fn reset(&mut self) {
        self.active = false;
        self.preedit = None;
        self.last_done_serial = None;
        self.done_count = 0;
        self.popup_surface = None;
        self.keyboard_grabbed = false;
    }
}

/// Contract with the Kani engine/QML text input.
pub trait KeyTextDispatch {
    /// Insert committed text into the focused text input.
    fn commit_text(&mut self, text: &str);
    /// Update or clear the preedit string.
    fn set_preedit(&mut self, preedit: Option<&Preedit>);
    /// Delete surrounding text before/after the cursor.
    fn delete_surrounding(&mut self, before: u32, after: u32);
    /// Handle a shortcut key.  Return true when consumed.
    fn key_shortcut(&mut self, output: &KeyOutput) -> bool {
        let _ = output;
        false
    }
}

/// Result of routing a key through XKB + text-input state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatchOutcome {
    pub keycode: u32,
    pub keysym: crate::xkb::Keysym,
    pub modifiers: Modifiers,
    pub pressed: bool,
    pub text: Option<String>,
    pub shortcut: bool,
    pub composing: bool,
    pub modifier: bool,
}

/// Combines an [`XkbState`] with [`TextInputState`] to route keys to a
/// [`KeyTextDispatch`].
#[derive(Debug, Clone, Default)]
pub struct EngineInputAdapter {
    xkb: XkbState,
    text_input: TextInputState,
}

impl EngineInputAdapter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_xkb(xkb: XkbState) -> Self {
        Self {
            xkb,
            text_input: TextInputState::new(),
        }
    }

    pub fn xkb(&self) -> &XkbState {
        &self.xkb
    }

    pub fn xkb_mut(&mut self) -> &mut XkbState {
        &mut self.xkb
    }

    pub fn set_xkb(&mut self, xkb: XkbState) {
        self.xkb = xkb;
    }

    pub fn text_input(&self) -> &TextInputState {
        &self.text_input
    }

    pub fn text_input_mut(&mut self) -> &mut TextInputState {
        &mut self.text_input
    }

    /// Apply an [`AppliedTextEdit`] from a text-input/IME update to the
    /// dispatch target (preedit, delete, commit in protocol order).
    pub fn apply_text_edit<D: KeyTextDispatch + ?Sized>(edit: &AppliedTextEdit, dispatch: &mut D) {
        if let Some((before, after)) = edit.delete_surrounding {
            dispatch.delete_surrounding(before, after);
        }
        if edit.preedit_updated {
            dispatch.set_preedit(edit.preedit.as_ref());
        }
        if let Some(commit) = &edit.committed {
            dispatch.commit_text(commit);
        }
    }

    /// Process a key event, translate it with XKB and dispatch text or
    /// shortcuts.  When text-input is enabled the compositor/IME owns text
    /// commits, so local key text is not committed directly.
    pub fn dispatch_key<D: KeyTextDispatch + ?Sized>(
        &mut self,
        keycode: u32,
        state: KeyState,
        dispatch: &mut D,
    ) -> Option<DispatchOutcome> {
        let output = self.xkb.handle_key(keycode, state)?;
        let mut text = None;
        let mut shortcut = false;
        if output.pressed && !output.modifier {
            if output.modifiers.has_shortcut_modifier() {
                shortcut = true;
                let _ = dispatch.key_shortcut(&output);
            } else if !output.composing && !self.text_input.is_enabled() {
                if let Some(value) = &output.text {
                    dispatch.commit_text(value);
                    text = Some(value.clone());
                }
            }
        }
        Some(DispatchOutcome {
            keycode: output.keycode,
            keysym: output.keysym,
            modifiers: output.modifiers,
            pressed: output.pressed,
            text,
            shortcut,
            composing: output.composing,
            modifier: output.modifier,
        })
    }

    /// Feed a text-input event through the client state and apply the
    /// resulting edit on `done`.
    pub fn handle_text_input_event<D: KeyTextDispatch + ?Sized>(
        &mut self,
        event: TextInputEvent,
        dispatch: &mut D,
    ) -> Option<AppliedTextEdit> {
        let edit = self.text_input.handle_event(event)?;
        if edit.has_changes() {
            Self::apply_text_edit(&edit, dispatch);
        }
        Some(edit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xkb::Keysym;

    #[derive(Default)]
    struct RecordingDispatch {
        preedit: Option<String>,
        text: String,
        deletes: Vec<(u32, u32)>,
        shortcuts: Vec<(Keysym, Modifiers)>,
        shortcut_consumed: bool,
    }

    impl KeyTextDispatch for RecordingDispatch {
        fn commit_text(&mut self, text: &str) {
            self.text.push_str(text);
        }

        fn set_preedit(&mut self, preedit: Option<&Preedit>) {
            self.preedit = preedit.map(|p| p.text.clone());
        }

        fn delete_surrounding(&mut self, before: u32, after: u32) {
            self.deletes.push((before, after));
        }

        fn key_shortcut(&mut self, output: &KeyOutput) -> bool {
            self.shortcuts.push((output.keysym, output.modifiers));
            self.shortcut_consumed
        }
    }

    #[test]
    fn client_requests_enable_surrounding_cursor_and_disable() {
        let mut client = TextInputState::new();
        let surface = SurfaceId(4);
        client.set_content_type(content_hint::AUTO_CORRECTION, content_purpose::EMAIL);
        client.set_surrounding_text("hello world", 5, 0);
        client.set_cursor_rectangle(Rect::new(10, 20, 100, 24));
        client.set_text_change_cause(TextChangeCause::Other);
        client.enable(surface);
        assert!(client.is_enabled());
        assert_eq!(client.active_surface(), Some(surface));
        let requests = client.take_requests();
        assert!(requests.contains(&TextInputRequest::Enable));
        assert!(
            requests.contains(&TextInputRequest::SetContentType(ContentType::new(
                content_hint::AUTO_CORRECTION,
                content_purpose::EMAIL
            )))
        );
        assert!(
            requests.contains(&TextInputRequest::SetSurroundingText(SurroundingText::new(
                "hello world",
                5,
                0
            )))
        );
        assert!(
            requests.contains(&TextInputRequest::SetCursorRectangle(Rect::new(
                10, 20, 100, 24
            )))
        );
        assert!(requests.contains(&TextInputRequest::SetTextChangeCause(
            TextChangeCause::Other
        )));
        assert_eq!(requests.last(), Some(&TextInputRequest::Commit));

        client.set_surrounding_text("abc", 1, 3);
        assert_eq!(client.surrounding_text().unwrap().selection(), (1, 3));
        client.commit();
        assert_eq!(
            client.take_requests(),
            vec![
                TextInputRequest::SetSurroundingText(SurroundingText::new("abc", 1, 3)),
                TextInputRequest::Commit
            ]
        );

        client.disable();
        assert!(!client.is_enabled());
        assert_eq!(client.active_surface(), None);
        let requests = client.take_requests();
        assert!(requests.contains(&TextInputRequest::Disable));
        assert_eq!(requests.last(), Some(&TextInputRequest::Commit));
    }

    #[test]
    fn client_preedit_commit_delete_and_cancel_sequences() {
        let mut client = TextInputState::new();
        let surface = SurfaceId(1);
        client.enable(surface);
        let _ = client.take_requests();
        client.handle_event(TextInputEvent::Enter { surface });

        // Preedit only, applied on done.
        assert!(client
            .handle_event(TextInputEvent::Preedit {
                text: "ni".into(),
                cursor_begin: 2,
                cursor_end: 2,
            })
            .is_none());
        let edit = client
            .handle_event(TextInputEvent::Done { serial: 11 })
            .unwrap();
        assert_eq!(edit.serial, 11);
        assert_eq!(edit.preedit.as_ref().unwrap().text, "ni");
        assert!(edit.preedit_updated);
        assert_eq!(edit.committed, None);
        assert_eq!(client.preedit().unwrap().text, "ni");

        // Commit clears the old preedit when no replacement preedit is sent.
        assert!(client
            .handle_event(TextInputEvent::Preedit {
                text: "nihao".into(),
                cursor_begin: 5,
                cursor_end: 5,
            })
            .is_none());
        assert!(client
            .handle_event(TextInputEvent::Commit {
                text: "你好".into()
            })
            .is_none());
        let edit = client
            .handle_event(TextInputEvent::Done { serial: 12 })
            .unwrap();
        assert_eq!(edit.committed.as_deref(), Some("你好"));
        assert!(edit.preedit_updated);
        assert_eq!(edit.preedit, None);
        assert_eq!(client.preedit(), None);
        assert_eq!(client.committed_text(), &["你好".to_string()]);

        // Delete surrounding + empty preedit clearing.
        client.handle_event(TextInputEvent::DeleteSurrounding {
            before_length: 2,
            after_length: 1,
        });
        client.handle_event(TextInputEvent::Preedit {
            text: String::new(),
            cursor_begin: 0,
            cursor_end: 0,
        });
        let edit = client
            .handle_event(TextInputEvent::Done { serial: 13 })
            .unwrap();
        assert_eq!(edit.delete_surrounding, Some((2, 1)));
        assert_eq!(edit.preedit, None);
        assert_eq!(client.deleted_surrounding(), &[(2, 1)]);

        // Cancel preedit explicitly clears local state.
        client.handle_event(TextInputEvent::Preedit {
            text: "draft".into(),
            cursor_begin: 5,
            cursor_end: 5,
        });
        client.handle_event(TextInputEvent::Done { serial: 14 });
        assert_eq!(client.preedit().unwrap().text, "draft");
        let cancelled = client.cancel_preedit().unwrap();
        assert_eq!(cancelled.text, "draft");
        assert_eq!(client.preedit(), None);

        // Leave clears preedit and entered surface.
        client.handle_event(TextInputEvent::Preedit {
            text: "x".into(),
            cursor_begin: 1,
            cursor_end: 1,
        });
        client.handle_event(TextInputEvent::Done { serial: 15 });
        client.handle_event(TextInputEvent::Leave { surface });
        assert_eq!(client.entered_surface(), None);
        assert_eq!(client.preedit(), None);
    }

    #[test]
    fn input_method_handshake_requests_and_cancel() {
        let mut im = InputMethodState::new();
        assert!(!im.commit_string("x"));
        im.handle_event(InputMethodEvent::Activate);
        assert!(im.is_active());
        im.handle_event(InputMethodEvent::SurroundingText(SurroundingText::new(
            "hi", 2, 2,
        )));
        im.handle_event(InputMethodEvent::TextChangeCause(TextChangeCause::Other));
        im.handle_event(InputMethodEvent::ContentType(ContentType::password()));
        assert_eq!(im.surrounding_text().unwrap().text, "hi");
        assert_eq!(im.content_type().purpose, content_purpose::PASSWORD);
        assert_eq!(im.text_change_cause(), TextChangeCause::Other);

        assert!(im.set_preedit_string("n", 1, 1));
        assert_eq!(im.preedit().unwrap().text, "n");
        assert!(im.delete_surrounding_text(1, 0));
        // Commit requires the serial received from done.
        assert_eq!(im.commit(), None);
        im.handle_event(InputMethodEvent::Done { serial: 42 });
        assert_eq!(im.last_done_serial(), Some(42));
        assert_eq!(im.commit(), Some(42));
        assert!(im.grab_keyboard());
        assert!(im.get_input_popup_surface());
        let requests = im.take_requests();
        assert!(requests.contains(&InputMethodRequest::SetPreeditString {
            text: "n".into(),
            cursor_begin: 1,
            cursor_end: 1,
        }));
        assert!(
            requests.contains(&InputMethodRequest::DeleteSurroundingText {
                before_length: 1,
                after_length: 0,
            })
        );
        assert!(requests.contains(&InputMethodRequest::Commit { serial: 42 }));
        assert!(requests.contains(&InputMethodRequest::GrabKeyboard));
        assert!(requests.contains(&InputMethodRequest::GetInputPopupSurface { surface: None }));

        // Cancel preedit queues an empty preedit and clears local state.
        let previous = im.cancel_preedit().unwrap();
        assert_eq!(previous.text, "n");
        assert!(im.preedit().is_none());
        assert_eq!(
            im.take_requests(),
            vec![InputMethodRequest::SetPreeditString {
                text: String::new(),
                cursor_begin: 0,
                cursor_end: 0,
            }]
        );
        assert!(im.set_preedit_string("final", 5, 5));
        assert!(im.commit_string("done"));
        assert!(im.preedit().is_none());
        let requests = im.take_requests();
        assert!(requests.contains(&InputMethodRequest::SetPreeditString {
            text: "final".into(),
            cursor_begin: 5,
            cursor_end: 5,
        }));
        assert!(requests.contains(&InputMethodRequest::CommitString("done".into())));

        im.handle_event(InputMethodEvent::Deactivate);
        assert!(!im.is_active());
        im.handle_event(InputMethodEvent::Unavailable);
        assert!(im.is_unavailable());
        assert!(!im.commit_string("no"));
    }

    #[test]
    fn input_method_to_client_preedit_commit_roundtrip() {
        let mut im = InputMethodState::new();
        im.handle_event(InputMethodEvent::Activate);
        im.handle_event(InputMethodEvent::Done { serial: 5 });
        im.set_preedit_string("ka", 2, 2);
        assert_eq!(im.commit(), Some(5));

        let mut client = TextInputState::new();
        let surface = SurfaceId(2);
        client.enable(surface);
        let _ = client.take_requests();
        client.handle_event(TextInputEvent::Enter { surface });
        // Translate input-method preedit request into client protocol events.
        for request in im.take_requests() {
            if let InputMethodRequest::SetPreeditString {
                text,
                cursor_begin,
                cursor_end,
            } = request
            {
                client.handle_event(TextInputEvent::Preedit {
                    text,
                    cursor_begin,
                    cursor_end,
                });
            }
        }
        let edit = client
            .handle_event(TextInputEvent::Done { serial: 6 })
            .unwrap();
        assert_eq!(edit.preedit.as_ref().unwrap().text, "ka");

        im.set_preedit_string("kani", 4, 4);
        let p = im.cancel_preedit();
        assert_eq!(p.unwrap().text, "kani");
        im.set_preedit_string(String::new(), 0, 0);
        im.commit_string("kani");
        im.handle_event(InputMethodEvent::Done { serial: 7 });
        im.commit();
        let requests = im.take_requests();
        for request in requests {
            match request {
                InputMethodRequest::SetPreeditString {
                    text,
                    cursor_begin,
                    cursor_end,
                } => {
                    client.handle_event(TextInputEvent::Preedit {
                        text,
                        cursor_begin,
                        cursor_end,
                    });
                }
                InputMethodRequest::CommitString(text) => {
                    client.handle_event(TextInputEvent::Commit { text });
                }
                InputMethodRequest::Commit { .. } => {
                    client.handle_event(TextInputEvent::Done { serial: 8 });
                }
                _ => {}
            }
        }
        assert_eq!(client.committed_text(), &["kani".to_string()]);
        assert!(client.preedit().is_none());
    }

    #[test]
    fn engine_adapter_translates_text_shortcuts_and_applies_edits() {
        let mut adapter = EngineInputAdapter::new();
        let mut dispatch = RecordingDispatch::default();
        let out = adapter
            .dispatch_key(30, KeyState::Pressed, &mut dispatch)
            .unwrap();
        assert_eq!(out.text.as_deref(), Some("a"));
        assert_eq!(dispatch.text, "a");
        adapter
            .dispatch_key(30, KeyState::Released, &mut dispatch)
            .unwrap();
        adapter
            .dispatch_key(42, KeyState::Pressed, &mut dispatch)
            .unwrap();
        let out = adapter
            .dispatch_key(30, KeyState::Pressed, &mut dispatch)
            .unwrap();
        assert_eq!(out.text.as_deref(), Some("A"));
        assert_eq!(dispatch.text, "aA");
        adapter
            .dispatch_key(30, KeyState::Released, &mut dispatch)
            .unwrap();
        adapter
            .dispatch_key(42, KeyState::Released, &mut dispatch)
            .unwrap();

        // Ctrl+S is a shortcut, not text.
        adapter
            .dispatch_key(29, KeyState::Pressed, &mut dispatch)
            .unwrap();
        let out = adapter
            .dispatch_key(31, KeyState::Pressed, &mut dispatch)
            .unwrap(); // s
        assert!(out.shortcut);
        assert_eq!(out.text, None);
        assert_eq!(dispatch.shortcuts.len(), 1);
        assert_eq!(dispatch.shortcuts[0].1.ctrl, true);
        adapter
            .dispatch_key(31, KeyState::Released, &mut dispatch)
            .unwrap();
        adapter
            .dispatch_key(29, KeyState::Released, &mut dispatch)
            .unwrap();

        // Enabling text input suppresses local commits (IME owns the text).
        adapter.text_input_mut().enable(SurfaceId(9));
        let _ = adapter.text_input_mut().take_requests();
        let before = dispatch.text.clone();
        let out = adapter
            .dispatch_key(32, KeyState::Pressed, &mut dispatch)
            .unwrap(); // d
        assert_eq!(out.text, None);
        assert_eq!(dispatch.text, before);
        adapter
            .dispatch_key(32, KeyState::Released, &mut dispatch)
            .unwrap();

        // Apply a text-input edit batch to the dispatch.
        adapter.handle_text_input_event(
            TextInputEvent::Preedit {
                text: "pre".into(),
                cursor_begin: 3,
                cursor_end: 3,
            },
            &mut dispatch,
        );
        let edit = adapter
            .handle_text_input_event(TextInputEvent::Done { serial: 1 }, &mut dispatch)
            .unwrap();
        assert_eq!(edit.preedit.as_ref().unwrap().text, "pre");
        assert_eq!(dispatch.preedit.as_deref(), Some("pre"));

        adapter.handle_text_input_event(
            TextInputEvent::DeleteSurrounding {
                before_length: 1,
                after_length: 0,
            },
            &mut dispatch,
        );
        adapter.handle_text_input_event(
            TextInputEvent::Commit {
                text: "hello".into(),
            },
            &mut dispatch,
        );
        adapter.handle_text_input_event(TextInputEvent::Done { serial: 2 }, &mut dispatch);
        assert_eq!(dispatch.text, "aAhello");
        assert_eq!(dispatch.preedit, None);
        assert_eq!(dispatch.deletes, vec![(1, 0)]);
        assert_eq!(adapter.text_input().last_done_serial(), Some(2));
    }
}
