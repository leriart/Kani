//! Headless `FileView`: reads/writes a file through an injectable filesystem
//! and polls for changes with an injectable monotonic clock. No Qt, no worker
//! threads, no display.

use std::path::PathBuf;

/// FileView error codes (matching Quickshell's `FileViewError` enum values).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileError {
    Success = 0,
    Unknown = 1,
    FileNotFound = 2,
    PermissionDenied = 3,
    NotAFile = 4,
}

impl FileError {
    pub fn as_usize(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            FileError::Success => "Success",
            FileError::Unknown => "Unknown",
            FileError::FileNotFound => "FileNotFound",
            FileError::PermissionDenied => "PermissionDenied",
            FileError::NotAFile => "NotAFile",
        }
    }
}

impl std::fmt::Display for FileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl std::error::Error for FileError {}

/// Injectable filesystem boundary for [`FileView`].
pub trait FileSystem {
    fn read(&mut self, path: &str) -> Result<Vec<u8>, FileError>;
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), FileError>;
    /// Last modification stamp in arbitrary monotonic units.
    fn modified(&mut self, path: &str) -> Result<u64, FileError>;
}

/// Real filesystem implementation (used when no mock is injected).
#[derive(Debug, Default)]
pub struct StdFileSystem;

impl FileSystem for StdFileSystem {
    fn read(&mut self, path: &str) -> Result<Vec<u8>, FileError> {
        match std::fs::read(path) {
            Ok(data) => Ok(data),
            Err(err) => Err(map_io_error(&err)),
        }
    }

    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), FileError> {
        std::fs::write(path, data).map_err(|err| map_io_error(&err))
    }

    fn modified(&mut self, path: &str) -> Result<u64, FileError> {
        let meta = std::fs::metadata(path).map_err(|err| map_io_error(&err))?;
        if !meta.is_file() {
            return Err(FileError::NotAFile);
        }
        let modified = meta.modified().map_err(|_| FileError::Unknown)?;
        Ok(modified
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0))
    }
}

fn map_io_error(err: &std::io::Error) -> FileError {
    match err.kind() {
        std::io::ErrorKind::NotFound => FileError::FileNotFound,
        std::io::ErrorKind::PermissionDenied => FileError::PermissionDenied,
        _ => FileError::Unknown,
    }
}

/// Header used to assemble a [`FileView`]; kept as a builder for tests and
/// future platform glue.
#[derive(Debug, Clone)]
pub struct FileViewConfig {
    pub path: String,
    pub watch_changes: bool,
    pub preload: bool,
    pub poll_interval_ms: u64,
}

impl Default for FileViewConfig {
    fn default() -> Self {
        Self {
            path: String::new(),
            watch_changes: false,
            preload: false,
            poll_interval_ms: 1000,
        }
    }
}

/// Event emitted by a [`FileView`] operation; callers can drain the log to
/// drive QML signals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileEvent {
    Loaded,
    LoadFailed(FileError),
    Saved,
    SaveFailed(FileError),
    FileChanged,
}

/// Adapter that transforms raw file bytes into the view's text (for example
/// `JsonAdapter`). Writes go through `adapt_write` so round-trips stay in the
/// adapter's format.
pub trait FileAdapter {
    fn name(&self) -> &str;
    fn adapt(&mut self, data: &[u8]) -> Result<String, FileError>;
    fn adapt_write(&mut self, text: &str) -> Result<Vec<u8>, FileError> {
        Ok(text.as_bytes().to_vec())
    }
}

/// Minimal `JsonAdapter`: decodes UTF-8 and preserves the document verbatim.
/// Structured JSON decoding is left to the QML/JS layer; this adapter mainly
/// documents the contract and validates UTF-8.
#[derive(Debug, Default)]
pub struct JsonAdapter;

impl FileAdapter for JsonAdapter {
    fn name(&self) -> &str {
        "JsonAdapter"
    }

    fn adapt(&mut self, data: &[u8]) -> Result<String, FileError> {
        std::str::from_utf8(data).map(str::to_string).map_err(|_| FileError::Unknown)
    }
}

/// Headless `FileView` model.
pub struct FileView {
    path: PathBuf,
    text: String,
    data: Vec<u8>,
    preload: bool,
    loaded: bool,
    watch_changes: bool,
    block_writes: bool,
    atomic_writes: bool,
    last_modified: Option<u64>,
    last_poll_ms: Option<u64>,
    poll_interval_ms: u64,
    adapter: Option<Box<dyn FileAdapter>>,
    fs: Box<dyn FileSystem>,
    events: Vec<FileEvent>,
    last_error: Option<FileError>,
}

impl Default for FileView {
    fn default() -> Self {
        Self::new()
    }
}

impl FileView {
    pub fn new() -> Self {
        Self {
            path: PathBuf::new(),
            text: String::new(),
            data: Vec::new(),
            preload: false,
            loaded: false,
            watch_changes: false,
            block_writes: false,
            atomic_writes: false,
            last_modified: None,
            last_poll_ms: None,
            poll_interval_ms: 1000,
            adapter: None,
            fs: Box::new(StdFileSystem),
            events: Vec::new(),
            last_error: None,
        }
    }

    /// Replaces the filesystem boundary (tests inject an in-memory mock).
    pub fn with_fs(mut self, fs: Box<dyn FileSystem>) -> Self {
        self.fs = fs;
        self
    }

    pub fn with_adapter(mut self, adapter: Box<dyn FileAdapter>) -> Self {
        self.adapter = Some(adapter);
        self
    }

    pub fn path(&self) -> &str {
        self.path.to_str().unwrap_or("")
    }

    pub fn set_path(&mut self, path: impl Into<String>) -> bool {
        let path = PathBuf::from(path.into());
        if self.path == path {
            return false;
        }
        self.path = path;
        self.loaded = false;
        self.last_modified = None;
        self.last_poll_ms = None;
        if self.preload {
            let _ = self.reload(0);
        }
        true
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn preload(&self) -> bool {
        self.preload
    }

    pub fn set_preload(&mut self, preload: bool) {
        self.preload = preload;
    }

    pub fn loaded(&self) -> bool {
        self.loaded
    }

    pub fn watch_changes(&self) -> bool {
        self.watch_changes
    }

    pub fn set_watch_changes(&mut self, watch: bool) {
        self.watch_changes = watch;
    }

    pub fn block_writes(&self) -> bool {
        self.block_writes
    }

    pub fn set_block_writes(&mut self, block: bool) {
        self.block_writes = block;
    }

    pub fn atomic_writes(&self) -> bool {
        self.atomic_writes
    }

    pub fn set_atomic_writes(&mut self, atomic: bool) {
        self.atomic_writes = atomic;
    }

    pub fn poll_interval_ms(&self) -> u64 {
        self.poll_interval_ms
    }

    pub fn set_poll_interval_ms(&mut self, ms: u64) {
        self.poll_interval_ms = ms;
    }

    pub fn last_error(&self) -> Option<FileError> {
        self.last_error
    }

    pub fn adapter_name(&self) -> Option<&str> {
        self.adapter.as_deref().map(FileAdapter::name)
    }

    pub fn adapter(&self) -> Option<&dyn FileAdapter> {
        self.adapter.as_deref()
    }

    pub fn set_adapter(&mut self, adapter: Option<Box<dyn FileAdapter>>) {
        self.adapter = adapter;
        if self.loaded {
            self.refresh_text_from_data();
        }
    }

    pub fn drain_events(&mut self) -> Vec<FileEvent> {
        std::mem::take(&mut self.events)
    }

    fn refresh_text_from_data(&mut self) {
        self.text = match self.adapter.as_mut() {
            Some(adapter) => match adapter.adapt(&self.data) {
                Ok(text) => text,
                Err(_) => String::from_utf8_lossy(&self.data).into_owned(),
            },
            None => String::from_utf8_lossy(&self.data).into_owned(),
        };
    }

    /// Loads the file immediately (`reload()` with a caller-supplied clock for
    /// the poll timestamp).
    pub fn reload(&mut self, now_ms: u64) -> Result<(), FileError> {
        if self.path.as_os_str().is_empty() {
            return Err(FileError::FileNotFound);
        }
        let path = self.path.to_string_lossy().into_owned();
        match self.fs.read(&path) {
            Ok(data) => {
                self.data = data;
                self.refresh_text_from_data();
                self.loaded = true;
                self.last_error = None;
                self.last_modified = self.fs.modified(&path).ok();
                self.last_poll_ms = Some(now_ms);
                self.events.push(FileEvent::Loaded);
                Ok(())
            }
            Err(err) => {
                self.loaded = false;
                self.last_error = Some(err);
                self.events.push(FileEvent::LoadFailed(err));
                Err(err)
            }
        }
    }

    /// Polls for changes using the injected clock. `now_ms` gates polling to
    /// `poll_interval_ms` (first poll runs immediately). Only re-reads when the
    /// modification stamp differs from the last load. Returns true when a
    /// `FileChanged` was emitted.
    pub fn poll(&mut self, now_ms: u64) -> bool {
        if !self.watch_changes || self.path.as_os_str().is_empty() {
            return false;
        }
        if let Some(last) = self.last_poll_ms
            && now_ms.saturating_sub(last) < self.poll_interval_ms
        {
            return false;
        }
        self.last_poll_ms = Some(now_ms);
        self.poll_change(false)
    }

    /// Poll immediately, bypassing the monotonic poll interval. The runtime
    /// background watcher calls this after observing a real filesystem change
    /// so `watchChanges` reacts without waiting for a slow timer tick. The
    /// content is read even when the coarse filesystem timestamp did not move.
    pub fn poll_now(&mut self, now_ms: u64) -> bool {
        if !self.watch_changes || self.path.as_os_str().is_empty() {
            return false;
        }
        self.last_poll_ms = Some(now_ms);
        self.poll_change(true)
    }

    fn poll_change(&mut self, force: bool) -> bool {
        let path = self.path.to_string_lossy().into_owned();
        if !force {
            match self.fs.modified(&path) {
                Ok(modified) => {
                    if self.last_modified == Some(modified) && self.loaded {
                        return false;
                    }
                    self.last_modified = Some(modified);
                }
                Err(_) => return false,
            }
        }
        match self.fs.read(&path) {
            Ok(data) => {
                if data == self.data && self.loaded {
                    if self.last_modified.is_none() {
                        self.last_modified = self.fs.modified(&path).ok();
                    }
                    return false;
                }
                self.data = data;
                self.refresh_text_from_data();
                self.loaded = true;
                self.last_error = None;
                self.last_modified = self.fs.modified(&path).ok();
                self.events.push(FileEvent::FileChanged);
                true
            }
            Err(err) => {
                self.last_error = Some(err);
                self.events.push(FileEvent::LoadFailed(err));
                false
            }
        }
    }

    /// Writes `text` through the adapter and updates `data`/`text` + `last_modified`.
    pub fn set_text(&mut self, text: &str, now_ms: u64) -> Result<(), FileError> {
        if self.block_writes {
            self.events.push(FileEvent::SaveFailed(FileError::PermissionDenied));
            return Err(FileError::PermissionDenied);
        }
        let bytes = match self.adapter.as_mut() {
            Some(adapter) => adapter.adapt_write(text)?,
            None => text.as_bytes().to_vec(),
        };
        self.write_bytes(bytes, now_ms, Some(text.to_string()))
    }

    pub fn set_data(&mut self, data: &[u8], now_ms: u64) -> Result<(), FileError> {
        if self.block_writes {
            self.events.push(FileEvent::SaveFailed(FileError::PermissionDenied));
            return Err(FileError::PermissionDenied);
        }
        self.write_bytes(data.to_vec(), now_ms, None)
    }

    fn write_bytes(
        &mut self,
        bytes: Vec<u8>,
        now_ms: u64,
        explicit_text: Option<String>,
    ) -> Result<(), FileError> {
        let path = self.path.to_string_lossy().into_owned();
        match self.fs.write(&path, &bytes) {
            Ok(()) => {
                self.data = bytes;
                match explicit_text {
                    Some(text) => self.text = text,
                    None => self.refresh_text_from_data(),
                }
                self.loaded = true;
                self.last_error = None;
                self.last_modified = self.fs.modified(&path).ok();
                self.last_poll_ms = Some(now_ms);
                self.events.push(FileEvent::Saved);
                Ok(())
            }
            Err(err) => {
                self.last_error = Some(err);
                self.events.push(FileEvent::SaveFailed(err));
                Err(err)
            }
        }
    }

    /// For adapters that produce text from structured state, re-run the adapter
    /// and write its output (`writeAdapter()` in Quickshell).
    pub fn write_adapter(&mut self, now_ms: u64) -> Result<(), FileError> {
        let Some(adapter) = self.adapter.as_mut() else {
            return Ok(());
        };
        let adapted = adapter.adapt_write(&self.text.clone())?;
        self.write_bytes(adapted, now_ms, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct MemFs {
        files: HashMap<String, Vec<u8>>,
        stamps: HashMap<String, u64>,
    }

    impl MemFs {
        fn put(&mut self, path: &str, data: &str, stamp: u64) {
            self.files.insert(path.to_string(), data.as_bytes().to_vec());
            self.stamps.insert(path.to_string(), stamp);
        }
    }

    impl FileSystem for MemFs {
        fn read(&mut self, path: &str) -> Result<Vec<u8>, FileError> {
            self.files.get(path).cloned().ok_or(FileError::FileNotFound)
        }

        fn write(&mut self, path: &str, data: &[u8]) -> Result<(), FileError> {
            self.files.insert(path.to_string(), data.to_vec());
            let stamp = self.stamps.get(path).copied().unwrap_or(0) + 1;
            self.stamps.insert(path.to_string(), stamp);
            Ok(())
        }

        fn modified(&mut self, path: &str) -> Result<u64, FileError> {
            self.stamps.get(path).copied().ok_or(FileError::FileNotFound)
        }
    }

    fn view_with_mem() -> (FileView, std::rc::Rc<std::cell::RefCell<MemFs>>) {
        let fs = std::rc::Rc::new(std::cell::RefCell::new(MemFs::default()));
        struct SharedFs(std::rc::Rc<std::cell::RefCell<MemFs>>);
        impl FileSystem for SharedFs {
            fn read(&mut self, path: &str) -> Result<Vec<u8>, FileError> {
                self.0.borrow_mut().read(path)
            }
            fn write(&mut self, path: &str, data: &[u8]) -> Result<(), FileError> {
                self.0.borrow_mut().write(path, data)
            }
            fn modified(&mut self, path: &str) -> Result<u64, FileError> {
                self.0.borrow_mut().modified(path)
            }
        }
        let view = FileView::new().with_fs(Box::new(SharedFs(fs.clone())));
        (view, fs)
    }

    #[test]
    fn reload_reads_text_and_data_and_missing_file_errors() {
        let (mut view, fs) = view_with_mem();
        fs.borrow_mut().put("/a.conf", "hello\n", 1);
        view.set_path("/a.conf");
        assert!(!view.loaded());
        view.reload(10).unwrap();
        assert!(view.loaded());
        assert_eq!(view.text(), "hello\n");
        assert_eq!(view.data(), b"hello\n");
        assert_eq!(view.drain_events(), vec![FileEvent::Loaded]);

        view.set_path("/missing");
        assert_eq!(view.reload(20), Err(FileError::FileNotFound));
        assert_eq!(view.last_error(), Some(FileError::FileNotFound));
        assert_eq!(view.drain_events(), vec![FileEvent::LoadFailed(FileError::FileNotFound)]);
    }

    #[test]
    fn preload_reads_on_path_change() {
        let (mut view, fs) = view_with_mem();
        fs.borrow_mut().put("/x", "abc", 1);
        view.set_preload(true);
        view.set_path("/x");
        assert!(view.loaded());
        assert_eq!(view.text(), "abc");
    }

    #[test]
    fn poll_respects_interval_and_detects_changes() {
        let (mut view, fs) = view_with_mem();
        fs.borrow_mut().put("/w", "one", 1);
        view.set_path("/w");
        view.reload(0).unwrap();
        view.set_watch_changes(true);
        assert!(!view.poll(500), "before interval");
        fs.borrow_mut().put("/w", "two", 2);
        assert!(view.poll(1000));
        assert_eq!(view.text(), "two");
        assert_eq!(view.drain_events(), vec![FileEvent::Loaded, FileEvent::FileChanged]);
        assert!(!view.poll(1500), "unchanged");
        assert!(!view.poll(2000), "no change at next poll");
    }

    #[test]
    fn writes_update_data_and_block_writes_errors() {
        let (mut view, _fs) = view_with_mem();
        view.set_path("/out");
        view.set_text("written", 5).unwrap();
        assert_eq!(view.text(), "written");
        assert_eq!(view.data(), b"written");
        assert_eq!(view.drain_events(), vec![FileEvent::Saved]);
        view.set_block_writes(true);
        assert_eq!(view.set_text("nope", 6), Err(FileError::PermissionDenied));
        assert_eq!(view.text(), "written");
        assert_eq!(view.drain_events(), vec![FileEvent::SaveFailed(FileError::PermissionDenied)]);
    }

    #[test]
    fn adapter_transforms_loaded_and_saved_text() {
        struct Upper;
        impl FileAdapter for Upper {
            fn name(&self) -> &str {
                "Upper"
            }
            fn adapt(&mut self, data: &[u8]) -> Result<String, FileError> {
                Ok(String::from_utf8_lossy(data).to_uppercase())
            }
            fn adapt_write(&mut self, text: &str) -> Result<Vec<u8>, FileError> {
                Ok(text.to_lowercase().into_bytes())
            }
        }
        let (mut view, fs) = view_with_mem();
        fs.borrow_mut().put("/j", "{\"a\":1}", 1);
        view = view.with_adapter(Box::new(Upper));
        assert_eq!(view.adapter_name(), Some("Upper"));
        view.set_path("/j");
        view.reload(0).unwrap();
        assert_eq!(view.text(), "{\"A\":1}");
        view.set_text("Hello", 1).unwrap();
        assert_eq!(view.data(), b"hello");
        // Swapping adapters re-adapts the current data.
        view.set_adapter(Some(Box::new(JsonAdapter)));
        assert_eq!(view.adapter_name(), Some("JsonAdapter"));
        assert_eq!(view.text(), "hello");
        view.set_adapter(None);
        assert_eq!(view.text(), "hello");
    }

    #[test]
    fn file_error_names_match_enum_values() {
        assert_eq!(FileError::Success.as_usize(), 0);
        assert_eq!(FileError::FileNotFound.as_usize(), 2);
        assert_eq!(FileError::NotAFile.to_string(), "NotAFile");
    }

    #[test]
    fn std_fs_reads_missing_file_as_not_found() {
        let mut view = FileView::new();
        view.set_path("/tmp/kani-definitely-missing-file-123456");
        assert_eq!(view.reload(0), Err(FileError::FileNotFound));
    }
}
