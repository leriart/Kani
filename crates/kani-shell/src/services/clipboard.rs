//! Clipboard selection model with an injectable backend for the Wayland
//! data-device adapter.

use std::collections::BTreeMap;

pub const MIME_TEXT: &str = "text/plain;charset=utf-8";
pub const MIME_UTF8: &str = "UTF-8_STRING";
pub const MIME_URI_LIST: &str = "text/uri-list";
pub const MIME_PNG: &str = "image/png";
pub const MIME_HTML: &str = "text/html";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum ClipboardSelection {
    #[default]
    Clipboard,
    Primary,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClipboardContent {
    /// MIME type -> payload.
    pub data: BTreeMap<String, Vec<u8>>,
    pub source: Option<String>,
    pub timestamp_ms: u64,
}

impl ClipboardContent {
    pub fn from_text(text: impl Into<String>) -> Self {
        let bytes = text.into().into_bytes();
        let mut data = BTreeMap::new();
        data.insert(MIME_TEXT.into(), bytes.clone());
        data.insert(MIME_UTF8.into(), bytes);
        Self { data, timestamp_ms: 0, source: None }
    }

    pub fn mime_types(&self) -> Vec<&str> {
        self.data.keys().map(String::as_str).collect()
    }

    /// Best matching MIME payload per a priority list.
    pub fn best(&self, preferred: &[&str]) -> Option<(&str, &[u8])> {
        for mime in preferred {
            if let Some((key, data)) = self.data.iter().find(|(k, _)| k.as_str() == *mime) {
                return Some((key.as_str(), data.as_slice()));
            }
        }
        self.data.iter().next().map(|(k, v)| (k.as_str(), v.as_slice()))
    }

    pub fn text(&self) -> Option<String> {
        self.data
            .get(MIME_TEXT)
            .or_else(|| self.data.get(MIME_UTF8))
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
    }
}

/// Backend boundary for advertising/claiming a selection on the compositor.
pub trait ClipboardBackend {
    fn offer(&mut self, selection: ClipboardSelection, content: &ClipboardContent) -> Result<(), String>;
    fn clear(&mut self, selection: ClipboardSelection) -> Result<(), String>;
}

/// In-memory mock compositor backend.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MemoryClipboardBackend {
    pub offered: BTreeMap<ClipboardSelection, ClipboardContent>,
}

impl ClipboardBackend for MemoryClipboardBackend {
    fn offer(&mut self, selection: ClipboardSelection, content: &ClipboardContent) -> Result<(), String> {
        self.offered.insert(selection, content.clone());
        Ok(())
    }

    fn clear(&mut self, selection: ClipboardSelection) -> Result<(), String> {
        self.offered.remove(&selection);
        Ok(())
    }
}

/// Clipboard state with separate clipboard/primary selections and bounded
/// history for the clipboard selection.
pub struct ClipboardModel<T: ClipboardBackend = MemoryClipboardBackend> {
    selections: BTreeMap<ClipboardSelection, ClipboardContent>,
    history: Vec<ClipboardContent>,
    max_history: usize,
    backend: T,
}

impl<T: ClipboardBackend> ClipboardModel<T> {
    pub fn new(backend: T) -> Self {
        Self { selections: BTreeMap::new(), history: Vec::new(), max_history: 20, backend }
    }

    pub fn set_max_history(&mut self, max: usize) {
        self.max_history = max;
        if self.history.len() > max {
            let excess = self.history.len() - max;
            self.history.drain(..excess);
        }
    }

    /// Local copy: stores content, updates history and offers to the backend.
    pub fn copy(&mut self, content: ClipboardContent, now_ms: u64) -> Result<(), String> {
        let mut content = content;
        content.timestamp_ms = now_ms;
        self.backend.offer(ClipboardSelection::Clipboard, &content)?;
        self.selections.insert(ClipboardSelection::Clipboard, content.clone());
        if self.max_history > 0 {
            self.history.push(content);
            if self.history.len() > self.max_history {
                let excess = self.history.len() - self.max_history;
                self.history.drain(..excess);
            }
        }
        Ok(())
    }

    pub fn copy_text(&mut self, text: impl Into<String>, now_ms: u64) -> Result<(), String> {
        self.copy(ClipboardContent::from_text(text), now_ms)
    }

    /// Selects text in the primary selection (no history).
    pub fn set_primary_text(&mut self, text: impl Into<String>, now_ms: u64) -> Result<(), String> {
        let mut content = ClipboardContent::from_text(text);
        content.timestamp_ms = now_ms;
        self.backend.offer(ClipboardSelection::Primary, &content)?;
        self.selections.insert(ClipboardSelection::Primary, content);
        Ok(())
    }

    /// Updates state from a foreign compositor selection update without
    /// re-offering it to the backend.
    pub fn sync_from_compositor(&mut self, selection: ClipboardSelection, content: ClipboardContent) {
        if selection == ClipboardSelection::Clipboard && self.max_history > 0 {
            self.history.push(content.clone());
            if self.history.len() > self.max_history {
                let excess = self.history.len() - self.max_history;
                self.history.drain(..excess);
            }
        }
        self.selections.insert(selection, content);
    }

    pub fn content(&self, selection: ClipboardSelection) -> Option<&ClipboardContent> {
        self.selections.get(&selection)
    }

    pub fn paste(&self, selection: ClipboardSelection, mime: &str) -> Option<&[u8]> {
        self.selections
            .get(&selection)?
            .data
            .get(mime)
            .map(Vec::as_slice)
    }

    pub fn paste_text(&self) -> Option<String> {
        self.content(ClipboardSelection::Clipboard).and_then(ClipboardContent::text)
    }

    pub fn clear(&mut self, selection: ClipboardSelection) -> Result<(), String> {
        self.backend.clear(selection)?;
        self.selections.remove(&selection);
        Ok(())
    }

    pub fn history(&self) -> &[ClipboardContent] {
        &self.history
    }

    pub fn backend(&self) -> &T {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut T {
        &mut self.backend
    }
}

impl ClipboardModel<MemoryClipboardBackend> {
    pub fn in_memory() -> Self {
        Self::new(MemoryClipboardBackend::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_paste_text_and_mime_types() {
        let mut clipboard = ClipboardModel::in_memory();
        clipboard.copy_text("hello", 10).unwrap();
        assert_eq!(clipboard.paste_text().as_deref(), Some("hello"));
        assert_eq!(clipboard.paste(ClipboardSelection::Clipboard, MIME_TEXT), Some(&b"hello"[..]));
        let content = clipboard.content(ClipboardSelection::Clipboard).unwrap();
        assert_eq!(content.timestamp_ms, 10);
        assert!(content.mime_types().contains(&MIME_UTF8));
        assert_eq!(clipboard.backend().offered.len(), 1);
        // Newest history entry is last.
        assert_eq!(clipboard.history().len(), 1);
    }

    #[test]
    fn history_is_bounded_and_sync_does_not_reoffer() {
        let mut clipboard = ClipboardModel::in_memory();
        clipboard.set_max_history(2);
        for (i, text) in ["a", "b", "c"].into_iter().enumerate() {
            clipboard.copy_text(text, i as u64).unwrap();
        }
        assert_eq!(clipboard.history().len(), 2);
        assert_eq!(clipboard.history()[0].text().as_deref(), Some("b"));
        assert_eq!(clipboard.history()[1].text().as_deref(), Some("c"));

        let offered_before = clipboard.backend().offered.len();
        clipboard.sync_from_compositor(
            ClipboardSelection::Clipboard,
            ClipboardContent { timestamp_ms: 99, ..ClipboardContent::from_text("external") },
        );
        assert_eq!(clipboard.paste_text().as_deref(), Some("external"));
        assert_eq!(clipboard.backend().offered.len(), offered_before);
    }

    #[test]
    fn primary_selection_clear_and_binary_payloads() {
        let mut clipboard = ClipboardModel::in_memory();
        clipboard.set_primary_text("selected", 5).unwrap();
        assert_eq!(
            clipboard.paste(ClipboardSelection::Primary, MIME_TEXT),
            Some(&b"selected"[..])
        );
        assert!(clipboard.history().is_empty());
        clipboard.clear(ClipboardSelection::Primary).unwrap();
        assert!(clipboard.content(ClipboardSelection::Primary).is_none());
        assert!(clipboard.backend().offered.is_empty());

        let mut data = BTreeMap::new();
        data.insert(MIME_PNG.into(), vec![0x89, b'P', b'N', b'G']);
        let content = ClipboardContent { data, timestamp_ms: 0, source: Some("app".into()) };
        assert_eq!(content.best(&[MIME_TEXT, MIME_PNG]).unwrap().0, MIME_PNG);
        assert_eq!(content.text(), None);
    }
}
