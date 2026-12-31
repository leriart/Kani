// SPDX-License-Identifier: AGPL-3.0-only
//! Clipboard / text-selection bridge contract and in-memory implementation.
//!
//! The pure selection/history model lives in `kani-shell`
//! ([`ClipboardModel`]); this module adds the read/write boundary a compositor
//! adapter must implement. There is no standard freedesktop D-Bus clipboard
//! protocol (the portal intentionally does not expose selection contents), so
//! real Wayland (`wl_data_device`, `zwlr_data_control_v1`,
//! `ext_data_control_v1`) or X11 selection code belongs in `kani-wayland`.
//! This crate ships only the trait, a deterministic memory backend and pure
//! model tests; `kani-dbus-extra` provides an additional channel bridge.

use std::collections::BTreeMap;

use kani_shell::services::clipboard::{
    ClipboardBackend, ClipboardContent, ClipboardModel, ClipboardSelection, MIME_HTML, MIME_PNG,
    MIME_TEXT, MIME_URI_LIST, MIME_UTF8,
};

pub use kani_shell::services::clipboard::ClipboardSelection as Selection;

/// Clipboard backend error type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardError {
    Backend(String),
    Unsupported(String),
}

impl std::fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClipboardError::Backend(message) => write!(f, "clipboard backend error: {message}"),
            ClipboardError::Unsupported(message) => write!(f, "clipboard operation unsupported: {message}"),
        }
    }
}

impl std::error::Error for ClipboardError {}

/// Bridge boundary between Kani's selection model and a compositor.
///
/// Implementations must be synchronous and non-blocking; a Wayland adapter
/// queues protocol requests and feeds selection events back through
/// [`ClipboardBridge::sync_from_compositor`].
pub trait TextSelectionBridge {
    /// Advertises content for a selection.
    fn offer(
        &mut self,
        selection: ClipboardSelection,
        content: &ClipboardContent,
    ) -> Result<(), ClipboardError>;

    /// Clears a selection.
    fn clear(&mut self, selection: ClipboardSelection) -> Result<(), ClipboardError>;

    /// Reads the current content of a selection from the compositor.
    fn read(
        &mut self,
        selection: ClipboardSelection,
    ) -> Result<Option<ClipboardContent>, ClipboardError>;
}

/// In-memory compositor bridge for tests and headless shells.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryTextSelectionBridge {
    pub selections: BTreeMap<ClipboardSelection, ClipboardContent>,
    pub writes: Vec<(ClipboardSelection, ClipboardContent)>,
    pub clears: Vec<ClipboardSelection>,
    pub read_error: Option<String>,
    pub write_error: Option<String>,
}

impl MemoryTextSelectionBridge {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts content as if it came from another client.
    pub fn inject_external(&mut self, selection: ClipboardSelection, content: ClipboardContent) {
        self.selections.insert(selection, content);
    }
}

impl TextSelectionBridge for MemoryTextSelectionBridge {
    fn offer(
        &mut self,
        selection: ClipboardSelection,
        content: &ClipboardContent,
    ) -> Result<(), ClipboardError> {
        if let Some(message) = &self.write_error {
            return Err(ClipboardError::Backend(message.clone()));
        }
        self.selections.insert(selection, content.clone());
        self.writes.push((selection, content.clone()));
        Ok(())
    }

    fn clear(&mut self, selection: ClipboardSelection) -> Result<(), ClipboardError> {
        if let Some(message) = &self.write_error {
            return Err(ClipboardError::Backend(message.clone()));
        }
        self.selections.remove(&selection);
        self.clears.push(selection);
        Ok(())
    }

    fn read(
        &mut self,
        selection: ClipboardSelection,
    ) -> Result<Option<ClipboardContent>, ClipboardError> {
        if let Some(message) = &self.read_error {
            return Err(ClipboardError::Backend(message.clone()));
        }
        Ok(self.selections.get(&selection).cloned())
    }
}

/// Adapter exposing a [`TextSelectionBridge`] as the write-only backend
/// expected by `kani_shell::ClipboardModel`.
#[derive(Debug)]
pub struct BridgeBackend<T: TextSelectionBridge> {
    inner: T,
}

impl<T: TextSelectionBridge> BridgeBackend<T> {
    pub fn new(inner: T) -> Self {
        Self { inner }
    }

    pub fn inner(&self) -> &T {
        &self.inner
    }

    pub fn inner_mut(&mut self) -> &mut T {
        &mut self.inner
    }
}

impl<T: TextSelectionBridge> ClipboardBackend for BridgeBackend<T> {
    fn offer(
        &mut self,
        selection: ClipboardSelection,
        content: &ClipboardContent,
    ) -> Result<(), String> {
        self.inner.offer(selection, content).map_err(|err| err.to_string())
    }

    fn clear(&mut self, selection: ClipboardSelection) -> Result<(), String> {
        self.inner.clear(selection).map_err(|err| err.to_string())
    }
}

/// Clipboard change events produced by [`ClipboardBridge`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardEvent {
    /// Local copy/primary write reached the model and backend.
    Changed {
        selection: ClipboardSelection,
        content: ClipboardContent,
    },
    /// Content was pulled from or pushed by the compositor.
    External {
        selection: ClipboardSelection,
        content: ClipboardContent,
    },
    Cleared { selection: ClipboardSelection },
}

/// Clipboard service composing `kani-shell`'s [`ClipboardModel`] with a
/// [`TextSelectionBridge`].
pub struct ClipboardBridge<T: TextSelectionBridge = MemoryTextSelectionBridge> {
    model: ClipboardModel<BridgeBackend<T>>,
    events: Vec<ClipboardEvent>,
}

impl<T: TextSelectionBridge> ClipboardBridge<T> {
    pub fn new(bridge: T) -> Self {
        Self {
            model: ClipboardModel::new(BridgeBackend::new(bridge)),
            events: Vec::new(),
        }
    }

    pub fn bridge(&self) -> &T {
        self.model.backend().inner()
    }

    pub fn bridge_mut(&mut self) -> &mut T {
        self.model.backend_mut().inner_mut()
    }

    pub fn model(&self) -> &ClipboardModel<BridgeBackend<T>> {
        &self.model
    }

    pub fn set_max_history(&mut self, max: usize) {
        self.model.set_max_history(max);
    }

    pub fn copy(
        &mut self,
        content: ClipboardContent,
        now_ms: u64,
    ) -> Result<(), ClipboardError> {
        self.model
            .copy(content, now_ms)
            .map_err(ClipboardError::Backend)?;
        let content = self
            .model
            .content(ClipboardSelection::Clipboard)
            .cloned()
            .expect("model stores clipboard content after successful copy");
        self.events.push(ClipboardEvent::Changed {
            selection: ClipboardSelection::Clipboard,
            content,
        });
        Ok(())
    }

    pub fn copy_text(&mut self, text: impl Into<String>, now_ms: u64) -> Result<(), ClipboardError> {
        self.copy(ClipboardContent::from_text(text), now_ms)
    }

    pub fn set_primary_text(
        &mut self,
        text: impl Into<String>,
        now_ms: u64,
    ) -> Result<(), ClipboardError> {
        self.model
            .set_primary_text(text, now_ms)
            .map_err(ClipboardError::Backend)?;
        let content = self
            .model
            .content(ClipboardSelection::Primary)
            .cloned()
            .expect("model stores primary content after successful write");
        self.events.push(ClipboardEvent::Changed {
            selection: ClipboardSelection::Primary,
            content,
        });
        Ok(())
    }

    pub fn paste(&self, selection: ClipboardSelection, mime: &str) -> Option<&[u8]> {
        self.model.paste(selection, mime)
    }

    pub fn paste_text(&self) -> Option<String> {
        self.model.paste_text()
    }

    pub fn content(&self, selection: ClipboardSelection) -> Option<&ClipboardContent> {
        self.model.content(selection)
    }

    pub fn history(&self) -> &[ClipboardContent] {
        self.model.history()
    }

    /// Pulls the current selection from the compositor and syncs the model.
    pub fn pull(
        &mut self,
        selection: ClipboardSelection,
    ) -> Result<Option<ClipboardContent>, ClipboardError> {
        let content = self.bridge_mut().read(selection)?;
        if let Some(content) = &content {
            self.model
                .sync_from_compositor(selection, content.clone());
            self.events.push(ClipboardEvent::External {
                selection,
                content: content.clone(),
            });
        }
        Ok(content)
    }

    /// Pushes a compositor-originated selection update into the model without
    /// re-offering it to the backend.
    pub fn sync_from_compositor(
        &mut self,
        selection: ClipboardSelection,
        content: ClipboardContent,
    ) {
        self.model
            .sync_from_compositor(selection, content.clone());
        self.events.push(ClipboardEvent::External { selection, content });
    }

    pub fn clear(&mut self, selection: ClipboardSelection) -> Result<(), ClipboardError> {
        self.model
            .clear(selection)
            .map_err(ClipboardError::Backend)?;
        self.events.push(ClipboardEvent::Cleared { selection });
        Ok(())
    }

    pub fn drain_events(&mut self) -> Vec<ClipboardEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn pending_events(&self) -> Vec<ClipboardEvent> {
        self.events.clone()
    }
}

impl ClipboardBridge<MemoryTextSelectionBridge> {
    pub fn in_memory() -> Self {
        Self::new(MemoryTextSelectionBridge::new())
    }
}

/// Re-exported MIME constants from `kani-shell`.
pub const CLIPBOARD_MIME_TEXT: &str = MIME_TEXT;
pub const CLIPBOARD_MIME_UTF8: &str = MIME_UTF8;
pub const CLIPBOARD_MIME_PNG: &str = MIME_PNG;
pub const CLIPBOARD_MIME_HTML: &str = MIME_HTML;
pub const CLIPBOARD_MIME_URI_LIST: &str = MIME_URI_LIST;

/// Re-export of `kani-shell` clipboard types for convenience.
pub use kani_shell::services::clipboard::MemoryClipboardBackend;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_paste_and_events_use_kani_shell_model() {
        let mut bridge = ClipboardBridge::in_memory();
        bridge.copy_text("hello", 10).unwrap();
        assert_eq!(bridge.paste_text().as_deref(), Some("hello"));
        assert_eq!(
            bridge.paste(ClipboardSelection::Clipboard, MIME_TEXT),
            Some(&b"hello"[..])
        );
        assert_eq!(bridge.history().len(), 1);
        assert_eq!(bridge.bridge().writes.len(), 1);
        assert_eq!(
            bridge.bridge().selections.get(&ClipboardSelection::Clipboard),
            bridge.content(ClipboardSelection::Clipboard)
        );

        let events = bridge.drain_events();
        assert_eq!(events.len(), 1);
        match &events[0] {
            ClipboardEvent::Changed { selection, content } => {
                assert_eq!(*selection, ClipboardSelection::Clipboard);
                assert_eq!(content.text().as_deref(), Some("hello"));
                assert_eq!(content.timestamp_ms, 10);
            }
            other => panic!("unexpected event {other:?}"),
        }
        assert!(bridge.pending_events().is_empty());
    }

    #[test]
    fn primary_selection_has_no_history_and_clear_works() {
        let mut bridge = ClipboardBridge::in_memory();
        bridge.copy_text("clip", 1).unwrap();
        bridge.set_primary_text("selected", 2).unwrap();
        assert_eq!(
            bridge.paste(ClipboardSelection::Primary, MIME_TEXT),
            Some(&b"selected"[..])
        );
        assert_eq!(bridge.history().len(), 1);
        bridge.drain_events();

        bridge.clear(ClipboardSelection::Primary).unwrap();
        assert!(bridge.content(ClipboardSelection::Primary).is_none());
        assert!(bridge.bridge().selections.get(&ClipboardSelection::Primary).is_none());
        assert_eq!(
            bridge.drain_events(),
            vec![ClipboardEvent::Cleared {
                selection: ClipboardSelection::Primary
            }]
        );
    }

    #[test]
    fn pull_syncs_external_content_and_respects_history_limit() {
        let mut bridge = ClipboardBridge::in_memory();
        bridge.set_max_history(2);
        let external = ClipboardContent {
            timestamp_ms: 42,
            source: Some("other-client".into()),
            ..ClipboardContent::from_text("from compositor")
        };
        bridge
            .bridge_mut()
            .inject_external(ClipboardSelection::Clipboard, external.clone());
        let pulled = bridge.pull(ClipboardSelection::Clipboard).unwrap().unwrap();
        assert_eq!(pulled.text().as_deref(), Some("from compositor"));
        assert_eq!(bridge.paste_text().as_deref(), Some("from compositor"));
        assert_eq!(bridge.history().len(), 1);
        // Pulling must not re-offer the selection to the backend.
        assert!(bridge.bridge().writes.is_empty());
        let events = bridge.drain_events();
        assert_eq!(
            events,
            vec![ClipboardEvent::External {
                selection: ClipboardSelection::Clipboard,
                content: external
            }]
        );

        // Compositor push path.
        bridge.sync_from_compositor(
            ClipboardSelection::Clipboard,
            ClipboardContent::from_text("pushed"),
        );
        assert_eq!(bridge.paste_text().as_deref(), Some("pushed"));
        assert_eq!(bridge.history().len(), 2);
    }

    #[test]
    fn backend_errors_are_propagated_and_state_is_unchanged() {
        let mut backend = MemoryTextSelectionBridge::new();
        backend.write_error = Some("compositor disconnected".into());
        let mut bridge = ClipboardBridge::new(backend);
        let err = bridge.copy_text("x", 1).unwrap_err();
        assert!(matches!(err, ClipboardError::Backend(_)));
        assert!(bridge.content(ClipboardSelection::Clipboard).is_none());
        assert!(bridge.history().is_empty());

        bridge.bridge_mut().write_error = None;
        bridge.bridge_mut().read_error = Some("read failed".into());
        assert!(matches!(
            bridge.pull(ClipboardSelection::Clipboard),
            Err(ClipboardError::Backend(_))
        ));
    }
}
