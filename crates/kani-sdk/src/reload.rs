// SPDX-License-Identifier: AGPL-3.0-only
//! Injectable clock and file-change watcher plus reload state hooks.
//!
//! The default watcher is a pure content-hash poller driven by an injectable
//! [`Clock`]. Tests use [`FakeClock`] together with temporary shell files so
//! reloads are deterministic and never touch user directories.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Monotonic millisecond clock used by watchers and service hooks.
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> u64;
}

/// Real wall/monotonic clock for production use.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}

/// Deterministic clock for tests and fake hosts.
#[derive(Debug, Clone)]
pub struct FakeClock {
    now_ms: Arc<AtomicU64>,
}

impl FakeClock {
    pub fn new(start_ms: u64) -> Self {
        Self {
            now_ms: Arc::new(AtomicU64::new(start_ms)),
        }
    }

    pub fn advance(&self, delta_ms: u64) {
        self.now_ms.fetch_add(delta_ms, Ordering::SeqCst);
    }

    pub fn set(&self, now_ms: u64) {
        self.now_ms.store(now_ms, Ordering::SeqCst);
    }

    pub fn get(&self) -> u64 {
        self.now_ms.load(Ordering::SeqCst)
    }
}

impl Clock for FakeClock {
    fn now_ms(&self) -> u64 {
        self.get()
    }
}

/// Source of filesystem change notifications.
///
/// Implementations must be deterministic when driven by a fake clock. `poll`
/// returns the paths changed since the previous poll.
pub trait WatchSource: Send {
    /// Start watching `path`; the current content is recorded as baseline.
    fn watch(&mut self, path: PathBuf);

    /// Stop watching a path.
    fn unwatch(&mut self, path: &Path);

    /// Currently watched paths, sorted.
    fn watched(&self) -> Vec<PathBuf>;

    /// Poll for changes at `now_ms`.
    fn poll(&mut self, now_ms: u64) -> Vec<PathBuf>;
}

/// Polling watcher that hashes file contents and only scans on its interval.
#[derive(Debug)]
pub struct PollingFileWatcher {
    interval_ms: u64,
    last_poll_ms: Option<u64>,
    entries: BTreeMap<PathBuf, Option<u64>>,
}

impl PollingFileWatcher {
    pub fn new(interval_ms: u64) -> Self {
        Self {
            interval_ms,
            last_poll_ms: None,
            entries: BTreeMap::new(),
        }
    }

    pub fn interval_ms(&self) -> u64 {
        self.interval_ms
    }

    pub fn set_interval_ms(&mut self, interval_ms: u64) {
        self.interval_ms = interval_ms;
    }

    /// Force the next poll to happen immediately.
    pub fn reset_timer(&mut self) {
        self.last_poll_ms = None;
    }
}

impl Default for PollingFileWatcher {
    fn default() -> Self {
        Self::new(100)
    }
}

impl WatchSource for PollingFileWatcher {
    fn watch(&mut self, path: PathBuf) {
        // Re-watching refreshes the baseline to the current content, which is
        // what the SDK wants after a reload has consumed a change.
        self.entries.insert(path.clone(), hash_file(&path));
    }

    fn unwatch(&mut self, path: &Path) {
        self.entries.remove(path);
    }

    fn watched(&self) -> Vec<PathBuf> {
        self.entries.keys().cloned().collect()
    }

    fn poll(&mut self, now_ms: u64) -> Vec<PathBuf> {
        if self.entries.is_empty() {
            return Vec::new();
        }
        if let Some(last) = self.last_poll_ms {
            if now_ms >= last && now_ms - last < self.interval_ms {
                return Vec::new();
            }
        }
        self.last_poll_ms = Some(now_ms);
        let mut changed = Vec::new();
        for (path, previous) in self.entries.iter_mut() {
            let current = hash_file(path);
            if *previous != current {
                *previous = current;
                changed.push(path.clone());
            }
        }
        changed
    }
}

#[derive(Debug, Default)]
struct FakeWatcherState {
    watched: BTreeSet<PathBuf>,
    pending: Vec<PathBuf>,
}

/// Scripted watcher for tests that do not need filesystem polling.
///
/// Clones share the same state, so `let watcher = FakeWatcher::new(); let
/// handle = watcher.clone(); builder.with_watcher(watcher); handle.trigger(..)`
/// can inject changes while the app owns the watcher.
#[derive(Debug, Clone, Default)]
pub struct FakeWatcher {
    inner: Arc<Mutex<FakeWatcherState>>,
}

impl FakeWatcher {
    pub fn new() -> Self {
        Self::default()
    }

    /// Queue a change notification for `path` (and implicitly watch it).
    pub fn trigger(&self, path: impl Into<PathBuf>) {
        let path = path.into();
        let mut state = self.inner.lock().unwrap();
        state.watched.insert(path.clone());
        state.pending.push(path);
    }

    pub fn trigger_all(&self, paths: impl IntoIterator<Item = PathBuf>) {
        for path in paths {
            self.trigger(path);
        }
    }
}

impl WatchSource for FakeWatcher {
    fn watch(&mut self, path: PathBuf) {
        self.inner.lock().unwrap().watched.insert(path);
    }

    fn unwatch(&mut self, path: &Path) {
        self.inner.lock().unwrap().watched.remove(path);
    }

    fn watched(&self) -> Vec<PathBuf> {
        self.inner
            .lock()
            .unwrap()
            .watched
            .iter()
            .cloned()
            .collect()
    }

    fn poll(&mut self, _now_ms: u64) -> Vec<PathBuf> {
        std::mem::take(&mut self.inner.lock().unwrap().pending)
    }
}

/// Hook that preserves application-level state across reload generations.
///
/// `capture` runs before the QML document is replaced; `restore` runs after a
/// successful reload (and again with the old snapshot if a reload fails) so
/// native services can keep ad-hoc state outside the QML object tree.
pub trait ReloadStateHook: Send {
    fn capture(&mut self, state: &BTreeMap<String, String>) -> String;
    fn restore(&mut self, state: &mut BTreeMap<String, String>, snapshot: &str);
}

/// Reason why a reload was triggered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReloadReason {
    Manual,
    Watcher(Vec<PathBuf>),
}

/// FNV-1a content hash of a file; `None` when the file cannot be read.
pub fn hash_file(path: &Path) -> Option<u64> {
    let bytes = std::fs::read(path).ok()?;
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    Some(hash)
}

/// Recursively collect shell source files under `root`.
///
/// Only known QML/JS/module/shader extensions are returned, sorted for
/// deterministic watch registration.
pub fn collect_shell_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    collect_shell_files_inner(root, 0, &mut files);
    files.sort();
    files.dedup();
    files
}

fn collect_shell_files_inner(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 64 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if matches!(name.as_ref(), ".git" | "target" | "node_modules") {
                continue;
            }
            collect_shell_files_inner(&path, depth + 1, out);
            continue;
        }
        if !file_type.is_file() {
            // Do not follow symlinks to avoid cycles and escapes.
            continue;
        }
        let is_shell_file = entry
            .file_name()
            .to_str()
            .map(|name| name == "qmldir")
            .unwrap_or(false)
            || path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| {
                    matches!(
                        ext,
                        "qml" | "js" | "mjs" | "qmldir" | "json" | "wgsl" | "shader"
                    )
                })
                .unwrap_or(false);
        if is_shell_file {
            out.push(path);
        }
    }
}

/// Whether a path looks like a shader source for hot reload classification.
pub fn is_shader_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| matches!(ext, "wgsl" | "shader"))
        .unwrap_or(false)
}
