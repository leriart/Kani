// SPDX-License-Identifier: AGPL-3.0-only
//! Clipboard history service and compositor bridge contract.
//!
//! kani-shell owns the pure selection/history model
//! (`ClipboardModel`/`ClipboardBackend`). This module wraps it with a bounded
//! history/search API and a command-channel backend that a compositor thread
//! can drain. Real Wayland data-device / `wlr-data-control` / X11 selection
//! integration is intentionally deferred to `kani-wayland`; the
//! [`CompositorClipboard`] trait documents that boundary. There is no
//! standard freedesktop D-Bus clipboard interface (the portal does not expose
//! clipboard contents), so the D-Bus side is limited to the injected backend
//! contract below.

use std::sync::mpsc::{self, Receiver, Sender};

use kani_shell::services::clipboard::{
    ClipboardBackend, ClipboardContent, ClipboardModel, ClipboardSelection,
    MemoryClipboardBackend, MIME_HTML, MIME_PNG, MIME_TEXT, MIME_URI_LIST, MIME_UTF8,
};

/// Re-exported MIME constants for consumers that only import this module.
pub const CLIPBOARD_MIME_TEXT: &str = MIME_TEXT;
pub const CLIPBOARD_MIME_UTF8: &str = MIME_UTF8;
pub const CLIPBOARD_MIME_PNG: &str = MIME_PNG;
pub const CLIPBOARD_MIME_HTML: &str = MIME_HTML;
pub const CLIPBOARD_MIME_URI_LIST: &str = MIME_URI_LIST;

/// Command sent across the service → compositor boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardCommand {
    /// Advertise content for a selection.
    Offer {
        selection: ClipboardSelection,
        content: ClipboardContent,
    },
    /// Clear a selection.
    Clear { selection: ClipboardSelection },
    /// Ask the compositor to report the current selection content (the
    /// answer should be fed back with `sync_from_compositor`).
    RequestRead { selection: ClipboardSelection },
    /// Ask the compositor to synthesize a paste into the focused surface.
    InjectPaste {
        selection: ClipboardSelection,
        mime: Option<String>,
    },
}

/// Which compositor/desktop transport a backend is intended for. Used for
/// diagnostics/documentation; the actual implementation lives outside this
/// crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardTransportKind {
    WaylandDataDevice,
    WaylandDataControl,
    X11Selection,
    Portal,
    DbusBridge,
}

impl ClipboardTransportKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WaylandDataDevice => "wayland-data-device",
            Self::WaylandDataControl => "wayland-data-control",
            Self::X11Selection => "x11-selection",
            Self::Portal => "portal",
            Self::DbusBridge => "dbus-bridge",
        }
    }

    /// Whether this crate ships a concrete implementation for the transport.
    /// Only the injected channel bridge is implemented here.
    pub fn implemented_in_this_crate(self) -> bool {
        matches!(self, Self::DbusBridge)
    }
}

/// Extended compositor-side contract (read/write/paste). Implementations for
/// Wayland/X11 belong in `kani-wayland`; tests use in-memory or scripted
/// implementations.
pub trait CompositorClipboard {
    fn read_selection(
        &mut self,
        selection: ClipboardSelection,
    ) -> Result<Option<ClipboardContent>, String>;
    fn write_selection(
        &mut self,
        selection: ClipboardSelection,
        content: &ClipboardContent,
    ) -> Result<(), String>;
    fn clear_selection(&mut self, selection: ClipboardSelection) -> Result<(), String>;
    fn paste_to_focused(
        &mut self,
        selection: ClipboardSelection,
        mime: Option<&str>,
    ) -> Result<(), String>;
}

/// Explicit stub for compositors/portals that cannot provide clipboard I/O.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct UnsupportedCompositorClipboard {
    pub kind: Option<ClipboardTransportKind>,
}

impl UnsupportedCompositorClipboard {
    pub fn new(kind: ClipboardTransportKind) -> Self {
        Self { kind: Some(kind) }
    }
}

impl CompositorClipboard for UnsupportedCompositorClipboard {
    fn read_selection(
        &mut self,
        _selection: ClipboardSelection,
    ) -> Result<Option<ClipboardContent>, String> {
        Err("clipboard read requires the kani-wayland compositor integration".into())
    }

    fn write_selection(
        &mut self,
        _selection: ClipboardSelection,
        _content: &ClipboardContent,
    ) -> Result<(), String> {
        Err("clipboard write requires the kani-wayland compositor integration".into())
    }

    fn clear_selection(&mut self, _selection: ClipboardSelection) -> Result<(), String> {
        Err("clipboard clear requires the kani-wayland compositor integration".into())
    }

    fn paste_to_focused(
        &mut self,
        _selection: ClipboardSelection,
        _mime: Option<&str>,
    ) -> Result<(), String> {
        Err("clipboard paste injection requires the kani-wayland compositor integration".into())
    }
}

/// `ClipboardBackend` implementation that forwards commands over an mpsc
/// channel to a compositor/helper thread.
pub struct ChannelClipboardBackend {
    tx: Sender<ClipboardCommand>,
}

impl ChannelClipboardBackend {
    pub fn new(tx: Sender<ClipboardCommand>) -> Self {
        Self { tx }
    }

    /// Creates a backend and the receiver a driver thread should drain.
    pub fn channel() -> (Self, Receiver<ClipboardCommand>) {
        let (tx, rx) = mpsc::channel();
        (Self::new(tx), rx)
    }

    /// Sends a read request; the answered content must be fed back via
    /// [`ClipboardService::sync_from_compositor`].
    pub fn request_read(&self, selection: ClipboardSelection) -> Result<(), String> {
        self.tx
            .send(ClipboardCommand::RequestRead { selection })
            .map_err(|err| format!("clipboard channel closed: {err}"))
    }

    /// Asks the backend to synthesize a paste for the focused surface.
    pub fn inject_paste(
        &self,
        selection: ClipboardSelection,
        mime: Option<&str>,
    ) -> Result<(), String> {
        self.tx
            .send(ClipboardCommand::InjectPaste {
                selection,
                mime: mime.map(str::to_string),
            })
            .map_err(|err| format!("clipboard channel closed: {err}"))
    }
}

impl ClipboardBackend for ChannelClipboardBackend {
    fn offer(
        &mut self,
        selection: ClipboardSelection,
        content: &ClipboardContent,
    ) -> Result<(), String> {
        self.tx
            .send(ClipboardCommand::Offer {
                selection,
                content: content.clone(),
            })
            .map_err(|err| format!("clipboard channel closed: {err}"))
    }

    fn clear(&mut self, selection: ClipboardSelection) -> Result<(), String> {
        self.tx
            .send(ClipboardCommand::Clear { selection })
            .map_err(|err| format!("clipboard channel closed: {err}"))
    }
}

/// Clipboard service wrapping kani-shell's model with a mutable, bounded
/// history list (remove/clear/search) that the base model does not expose.
pub struct ClipboardService<T: ClipboardBackend = MemoryClipboardBackend> {
    model: ClipboardModel<T>,
    history: Vec<ClipboardContent>,
    max_history: usize,
}

impl<T: ClipboardBackend> ClipboardService<T> {
    pub fn new(backend: T) -> Self {
        Self { model: ClipboardModel::new(backend), history: Vec::new(), max_history: 20 }
    }

    pub fn set_max_history(&mut self, max: usize) {
        self.max_history = max;
        self.model.set_max_history(max);
        if self.history.len() > max {
            let excess = self.history.len() - max;
            self.history.drain(..excess);
        }
    }

    fn push_history(&mut self, content: ClipboardContent) {
        if self.max_history == 0 {
            return;
        }
        self.history.push(content);
        if self.history.len() > self.max_history {
            let excess = self.history.len() - self.max_history;
            self.history.drain(..excess);
        }
    }

    pub fn copy(&mut self, mut content: ClipboardContent, now_ms: u64) -> Result<(), String> {
        content.timestamp_ms = now_ms;
        self.model.copy(content.clone(), now_ms)?;
        self.push_history(content);
        Ok(())
    }

    pub fn copy_text(
        &mut self,
        text: impl Into<String>,
        now_ms: u64,
    ) -> Result<(), String> {
        self.copy(ClipboardContent::from_text(text), now_ms)
    }

    pub fn set_primary_text(
        &mut self,
        text: impl Into<String>,
        now_ms: u64,
    ) -> Result<(), String> {
        self.model.set_primary_text(text, now_ms)
    }

    pub fn sync_from_compositor(
        &mut self,
        selection: ClipboardSelection,
        content: ClipboardContent,
    ) {
        if selection == ClipboardSelection::Clipboard {
            self.push_history(content.clone());
        }
        self.model.sync_from_compositor(selection, content);
    }

    pub fn content(&self, selection: ClipboardSelection) -> Option<&ClipboardContent> {
        self.model.content(selection)
    }

    pub fn paste(&self, selection: ClipboardSelection, mime: &str) -> Option<&[u8]> {
        self.model.paste(selection, mime)
    }

    pub fn paste_text(&self) -> Option<String> {
        self.model.paste_text()
    }

    pub fn clear(&mut self, selection: ClipboardSelection) -> Result<(), String> {
        self.model.clear(selection)
    }

    pub fn history(&self) -> &[ClipboardContent] {
        &self.history
    }

    pub fn history_texts(&self) -> Vec<String> {
        self.history
            .iter()
            .filter_map(ClipboardContent::text)
            .collect()
    }

    /// Case-insensitive substring search across history text entries.
    pub fn search_history(&self, query: &str) -> Vec<&ClipboardContent> {
        let needle = query.to_lowercase();
        self.history
            .iter()
            .filter(|entry| {
                entry
                    .text()
                    .is_some_and(|text| text.to_lowercase().contains(&needle))
            })
            .collect()
    }

    /// Removes a history entry by index (oldest = 0) without touching the
    /// current selection.
    pub fn remove_history(&mut self, index: usize) -> Option<ClipboardContent> {
        if index >= self.history.len() {
            return None;
        }
        Some(self.history.remove(index))
    }

    /// Clears the history list while preserving the current selections and
    /// backend.
    pub fn clear_history(&mut self) {
        self.history.clear();
    }

    /// Copies a history entry again, refreshing its timestamp and moving it
    /// to the end of the history.
    pub fn restore_history_entry(
        &mut self,
        index: usize,
        now_ms: u64,
    ) -> Result<bool, String> {
        let Some(entry) = self.history.get(index).cloned() else {
            return Ok(false);
        };
        self.copy(entry, now_ms)?;
        Ok(true)
    }

    pub fn backend(&self) -> &T {
        self.model.backend()
    }

    pub fn backend_mut(&mut self) -> &mut T {
        self.model.backend_mut()
    }

    pub fn model(&self) -> &ClipboardModel<T> {
        &self.model
    }

    pub fn model_mut(&mut self) -> &mut ClipboardModel<T> {
        &mut self.model
    }
}

impl ClipboardService<MemoryClipboardBackend> {
    pub fn in_memory() -> Self {
        Self::new(MemoryClipboardBackend::default())
    }
}

impl ClipboardService<ChannelClipboardBackend> {
    /// Creates a service plus the receiver that a compositor driver thread
    /// should drain.
    pub fn channel() -> (Self, Receiver<ClipboardCommand>) {
        let (backend, rx) = ChannelClipboardBackend::channel();
        (Self::new(backend), rx)
    }

    pub fn request_read(&self, selection: ClipboardSelection) -> Result<(), String> {
        self.backend().request_read(selection)
    }

    pub fn inject_paste(
        &self,
        selection: ClipboardSelection,
        mime: Option<&str>,
    ) -> Result<(), String> {
        self.backend().inject_paste(selection, mime)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_history_search_and_primary_selection() {
        let mut service = ClipboardService::in_memory();
        service.set_max_history(3);
        service.copy_text("first", 1).unwrap();
        service.copy_text("Second line", 2).unwrap();
        service.copy_text("THIRD", 3).unwrap();
        service.copy_text("fourth", 4).unwrap();
        assert_eq!(
            service.history_texts(),
            vec!["Second line".to_string(), "THIRD".to_string(), "fourth".to_string()]
        );
        assert_eq!(service.paste_text().as_deref(), Some("fourth"));
        let found = service.search_history("second");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].text().as_deref(), Some("Second line"));
        assert!(service.search_history("missing").is_empty());

        service.set_primary_text("selected", 5).unwrap();
        assert_eq!(
            service.paste(ClipboardSelection::Primary, MIME_TEXT),
            Some(&b"selected"[..])
        );
        assert_eq!(service.history().len(), 3);
        assert!(service.restore_history_entry(0, 10).unwrap());
        assert_eq!(service.paste_text().as_deref(), Some("Second line"));
        assert_eq!(service.history().last().unwrap().timestamp_ms, 10);
        assert!(!service.restore_history_entry(99, 11).unwrap());

        service.clear(ClipboardSelection::Primary).unwrap();
        assert!(service.content(ClipboardSelection::Primary).is_none());
        service.clear_history();
        assert!(service.history().is_empty());
        assert_eq!(service.paste_text().as_deref(), Some("Second line"));
    }

    #[test]
    fn sync_from_compositor_is_not_echoed_to_backend() {
        let mut service = ClipboardService::in_memory();
        service.copy_text("local", 1).unwrap();
        let offered_before = service.backend().offered.len();
        service.sync_from_compositor(
            ClipboardSelection::Clipboard,
            ClipboardContent {
                timestamp_ms: 7,
                ..ClipboardContent::from_text("external")
            },
        );
        assert_eq!(service.paste_text().as_deref(), Some("external"));
        assert_eq!(service.backend().offered.len(), offered_before);
        assert_eq!(service.history_texts().last().map(String::as_str), Some("external"));
    }

    #[test]
    fn channel_backend_emits_commands_for_compositor_thread() {
        let (mut service, rx) = ClipboardService::channel();
        service.copy_text("hello", 3).unwrap();
        service.set_primary_text("primary", 4).unwrap();
        service.clear(ClipboardSelection::Primary).unwrap();
        service.request_read(ClipboardSelection::Clipboard).unwrap();
        service.inject_paste(ClipboardSelection::Clipboard, Some("text/plain")).unwrap();

        let commands: Vec<ClipboardCommand> = rx.try_iter().collect();
        assert_eq!(commands.len(), 5);
        match &commands[0] {
            ClipboardCommand::Offer { selection, content } => {
                assert_eq!(*selection, ClipboardSelection::Clipboard);
                assert_eq!(content.text().as_deref(), Some("hello"));
                assert_eq!(content.timestamp_ms, 3);
            }
            other => panic!("unexpected command {other:?}"),
        }
        assert!(matches!(
            &commands[1],
            ClipboardCommand::Offer { selection: ClipboardSelection::Primary, .. }
        ));
        assert_eq!(
            commands[2],
            ClipboardCommand::Clear { selection: ClipboardSelection::Primary }
        );
        assert_eq!(
            commands[3],
            ClipboardCommand::RequestRead { selection: ClipboardSelection::Clipboard }
        );
        assert_eq!(
            commands[4],
            ClipboardCommand::InjectPaste {
                selection: ClipboardSelection::Clipboard,
                mime: Some("text/plain".into())
            }
        );
        drop(rx);
        assert!(service.copy_text("closed", 5).is_err());
    }

    #[test]
    fn unsupported_compositor_stub_and_mime_constants() {
        let mut stub =
            UnsupportedCompositorClipboard::new(ClipboardTransportKind::WaylandDataDevice);
        assert!(stub.read_selection(ClipboardSelection::Clipboard).is_err());
        assert!(stub
            .write_selection(ClipboardSelection::Clipboard, &ClipboardContent::from_text("x"))
            .is_err());
        assert!(stub.clear_selection(ClipboardSelection::Primary).is_err());
        assert!(stub
            .paste_to_focused(ClipboardSelection::Clipboard, None)
            .is_err());
        assert_eq!(ClipboardTransportKind::WaylandDataDevice.as_str(), "wayland-data-device");
        assert!(!ClipboardTransportKind::WaylandDataDevice.implemented_in_this_crate());
        assert!(!ClipboardTransportKind::Portal.implemented_in_this_crate());
        assert!(ClipboardTransportKind::DbusBridge.implemented_in_this_crate());
        assert_eq!(CLIPBOARD_MIME_TEXT, "text/plain;charset=utf-8");
        assert_eq!(CLIPBOARD_MIME_HTML, "text/html");
    }
}
