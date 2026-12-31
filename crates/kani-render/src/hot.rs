// SPDX-License-Identifier: AGPL-3.0-only
//! Shader hot-reload manager: file polling (mtime + content hash), naga
//! validation and a bounded path+hash validation cache.
//!
//! The manager has no OS watcher dependency. Clock and filesystem access are
//! injectable through [`ShaderClock`] and [`ShaderFileSystem`], so tests can
//! drive reloads deterministically with a fake clock and temporary files.
//! Every reload validates WGSL with `naga`; an invalid edit
//! keeps the last good source/pipeline active and records a diagnostic.
//!
//! `NodeKind::Shader { wgsl, .. }` may reference a file with the convention
//! `"@file:<path>"`; the renderer resolves it through its [`ShaderRegistry`]
//! and reloads it in place without restarting the process.

use crate::shader::{validate_user_shader, ShaderError, ValidatedShader};
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Prefix that marks a `NodeKind::Shader.wgsl` value as a file reference.
pub const SHADER_FILE_PREFIX: &str = "@file:";

/// Returns the path referenced by a `@file:` shader source, if any.
pub fn parse_shader_file_ref(wgsl: &str) -> Option<&str> {
    let trimmed = wgsl.trim();
    trimmed.strip_prefix(SHADER_FILE_PREFIX).map(str::trim)
}

/// Injectable monotonic/millisecond clock for polling tests.
pub trait ShaderClock: Send + Sync {
    fn now_millis(&self) -> u64;
}

/// Wall clock backed by the system time.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl ShaderClock for SystemClock {
    fn now_millis(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}

/// Injectable shader source filesystem.
pub trait ShaderFileSystem: Send + Sync {
    fn read(&self, path: &Path) -> Result<Vec<u8>, String>;
    fn modified_millis(&self, path: &Path) -> Result<u64, String>;
}

/// Real filesystem reader using `std::fs`.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemFileSystem;

impl ShaderFileSystem for SystemFileSystem {
    fn read(&self, path: &Path) -> Result<Vec<u8>, String> {
        std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))
    }

    fn modified_millis(&self, path: &Path) -> Result<u64, String> {
        let meta = std::fs::metadata(path).map_err(|e| format!("stat {}: {e}", path.display()))?;
        let modified = meta
            .modified()
            .map_err(|e| format!("mtime {}: {e}", path.display()))?;
        Ok(modified
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0))
    }
}

/// Outcome of inspecting/reloading one shader file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderReload {
    /// Shader path as registered.
    pub path: PathBuf,
    /// Whether the file content hash changed (or was loaded for the first time).
    pub changed: bool,
    /// Whether the new content was valid and accepted.
    pub accepted: bool,
    /// Active generation (incremented on every accepted change).
    pub generation: u64,
    /// Content hash of the last accepted source (or of the rejected source on
    /// an initial failure when no last good exists).
    pub hash: u64,
    /// Validation/read error for a rejected reload.
    pub diagnostic: Option<String>,
}

/// Snapshot of one tracked shader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderEntryInfo {
    pub path: PathBuf,
    pub active_hash: u64,
    pub generation: u64,
    pub has_last_good: bool,
    pub last_error: Option<String>,
    pub reloads: u64,
    pub failures: u64,
    pub last_good_bytes: usize,
}

struct Entry {
    path: PathBuf,
    /// Inline sources (`register_source`) are not polled as files.
    inline: bool,
    active_source: Option<String>,
    active_hash: u64,
    generation: u64,
    last_mtime: Option<u64>,
    last_checked_ms: u64,
    last_error: Option<String>,
    reloads: u64,
    failures: u64,
}

/// Default poll interval between mtime checks (milliseconds).
pub const DEFAULT_SHADER_POLL_INTERVAL_MS: u64 = 250;
/// Default maximum tracked shaders / cached validations.
pub const DEFAULT_SHADER_CACHE_MAX: usize = 64;

/// Bounded shader registry with polling hot reload and path+hash validation
/// cache.
pub struct ShaderRegistry {
    entries: HashMap<String, Entry>,
    order: VecDeque<String>,
    max_entries: usize,
    validation_cache: HashMap<(String, u64), ValidatedShader>,
    validation_order: VecDeque<(String, u64)>,
    clock: Arc<dyn ShaderClock>,
    fs: Arc<dyn ShaderFileSystem>,
    poll_interval_ms: u64,
    checks: u64,
    reloads: u64,
    failures: u64,
    evictions: u64,
    cache_hits: u64,
    cache_misses: u64,
    diagnostics: Vec<String>,
}

impl Default for ShaderRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ShaderRegistry {
    pub fn new() -> Self {
        Self::with_backends(Arc::new(SystemClock), Arc::new(SystemFileSystem))
    }

    pub fn with_backends(
        clock: Arc<dyn ShaderClock>,
        fs: Arc<dyn ShaderFileSystem>,
    ) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            max_entries: DEFAULT_SHADER_CACHE_MAX,
            validation_cache: HashMap::new(),
            validation_order: VecDeque::new(),
            clock,
            fs,
            poll_interval_ms: DEFAULT_SHADER_POLL_INTERVAL_MS,
            checks: 0,
            reloads: 0,
            failures: 0,
            evictions: 0,
            cache_hits: 0,
            cache_misses: 0,
            diagnostics: Vec::new(),
        }
    }

    pub fn set_poll_interval_ms(&mut self, interval_ms: u64) {
        self.poll_interval_ms = interval_ms;
    }

    pub fn poll_interval_ms(&self) -> u64 {
        self.poll_interval_ms
    }

    pub fn max_entries(&self) -> usize {
        self.max_entries
    }

    pub fn set_max_entries(&mut self, max_entries: usize) {
        self.max_entries = max_entries.max(1);
        self.trim_entries();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn checks(&self) -> u64 {
        self.checks
    }

    pub fn reloads(&self) -> u64 {
        self.reloads
    }

    pub fn failures(&self) -> u64 {
        self.failures
    }

    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    pub fn validation_cache_hits(&self) -> u64 {
        self.cache_hits
    }

    pub fn validation_cache_misses(&self) -> u64 {
        self.cache_misses
    }

    pub fn validation_cache_len(&self) -> usize {
        self.validation_cache.len()
    }

    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    /// Maximum number of retained diagnostics (bounded against repeated
    /// failures from a shader that is constantly being edited).
    pub const MAX_DIAGNOSTICS: usize = 128;

    pub fn clear_diagnostics(&mut self) {
        self.diagnostics.clear();
    }

    fn push_diagnostic(&mut self, message: String) {
        if self.diagnostics.len() >= Self::MAX_DIAGNOSTICS {
            self.diagnostics.remove(0);
        }
        self.diagnostics.push(message);
    }

    fn normalize_key(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    fn hash_source(path_key: &str, source: &str) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        path_key.hash(&mut hasher);
        source.hash(&mut hasher);
        hasher.finish()
    }

    fn trim_entries(&mut self) {
        while self.entries.len() > self.max_entries {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if self.entries.remove(&old).is_some() {
                self.evictions += 1;
            }
        }
    }

    fn touch_entry(&mut self, key: &str) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            if let Some(k) = self.order.remove(pos) {
                self.order.push_back(k);
            }
        }
    }

    fn validate_cached(
        &mut self,
        path_key: &str,
        source: &str,
        hash: u64,
    ) -> Result<ValidatedShader, ShaderError> {
        let cache_key = (path_key.to_string(), hash);
        if let Some(info) = self.validation_cache.get(&cache_key) {
            self.cache_hits += 1;
            let info = info.clone();
            if let Some(pos) = self.validation_order.iter().position(|k| k == &cache_key) {
                if let Some(k) = self.validation_order.remove(pos) {
                    self.validation_order.push_back(k);
                }
            }
            return Ok(info);
        }
        self.cache_misses += 1;
        let info = validate_user_shader(source)?;
        while self.validation_cache.len() >= self.max_entries.max(1) {
            let Some(old) = self.validation_order.pop_front() else {
                break;
            };
            if self.validation_cache.remove(&old).is_some() {
                self.evictions += 1;
            }
        }
        self.validation_order.push_back(cache_key.clone());
        self.validation_cache.insert(cache_key, info.clone());
        Ok(info)
    }

    /// Registers/reloads a shader file and validates it immediately. On an
    /// invalid edit the previous accepted source stays active.
    pub fn reload_file(&mut self, path: impl AsRef<Path>) -> ShaderReload {
        let path = path.as_ref().to_path_buf();
        let key = Self::normalize_key(&path);
        let now = self.clock.now_millis();
        self.checks += 1;
        self.reload_at(path, key, now, true)
    }

    /// Registers a shader file if it is not tracked yet, otherwise behaves
    /// like [`ShaderRegistry::reload_file`].
    pub fn register_file(&mut self, path: impl AsRef<Path>) -> ShaderReload {
        self.reload_file(path)
    }

    /// Registers an inline source under an arbitrary key (useful for tests and
    /// non-file shader sources). Invalid sources are rejected without panic.
    pub fn register_source(&mut self, key: impl Into<String>, source: impl Into<String>) -> ShaderReload {
        let key = key.into();
        let path = PathBuf::from(&key);
        let source = source.into();
        let hash = Self::hash_source(&key, &source);
        let validation = self.validate_cached(&key, &source, hash);
        let mut entry = self.entries.remove(&key).unwrap_or(Entry {
            path: path.clone(),
            inline: true,
            active_source: None,
            active_hash: 0,
            generation: 0,
            last_mtime: None,
            last_checked_ms: 0,
            last_error: None,
            reloads: 0,
            failures: 0,
        });
        entry.last_checked_ms = self.clock.now_millis();
        let result = match validation {
            Ok(_) => {
                let changed = entry.active_hash != hash || entry.active_source.is_none();
                if changed {
                    entry.active_source = Some(source);
                    entry.active_hash = hash;
                    entry.generation += 1;
                    entry.reloads += 1;
                    entry.last_error = None;
                    self.reloads += 1;
                }
                let diagnostic = entry.last_error.clone();
                ShaderReload {
                    path,
                    changed,
                    accepted: true,
                    generation: entry.generation,
                    hash,
                    diagnostic,
                }
            }
            Err(err) => {
                entry.failures += 1;
                self.failures += 1;
                let diagnostic = err.to_string();
                entry.last_error = Some(diagnostic.clone());
                self.push_diagnostic(format!("{key}: {diagnostic}"));
                ShaderReload {
                    path,
                    changed: true,
                    accepted: false,
                    generation: entry.generation,
                    hash,
                    diagnostic: Some(diagnostic),
                }
            }
        };
        self.insert_entry(key, entry);
        result
    }

    fn insert_entry(&mut self, key: String, entry: Entry) {
        if self.order.iter().any(|k| k == &key) {
            self.touch_entry(&key);
        } else {
            self.order.push_back(key.clone());
        }
        self.entries.insert(key, entry);
        self.trim_entries();
    }

    fn reload_at(
        &mut self,
        path: PathBuf,
        key: String,
        now_ms: u64,
        force: bool,
    ) -> ShaderReload {
        let previous_mtime = self.entries.get(&key).and_then(|e| e.last_mtime);
        let mtime = self.fs.modified_millis(&path).ok();
        let existing_hash = self.entries.get(&key).map(|e| e.active_hash);
        let existing_count = self.entries.get(&key).map(|e| e.reloads);
        let should_read =
            force || previous_mtime.is_none() || mtime.is_none() || mtime != previous_mtime;
        if !force {
            if let Some(entry) = self.entries.get_mut(&key) {
                entry.last_checked_ms = now_ms;
            }
        }
        if !should_read {
            let entry = self.entries.get(&key).expect("checked above");
            let _ = (existing_hash, existing_count);
            return ShaderReload {
                path: entry.path.clone(),
                changed: false,
                accepted: entry.last_error.is_none() && entry.active_source.is_some(),
                generation: entry.generation,
                hash: entry.active_hash,
                diagnostic: entry.last_error.clone(),
            };
        }
        let bytes = match self.fs.read(&path) {
            Ok(bytes) => bytes,
            Err(err) => {
                let mut entry = self.entries.remove(&key).unwrap_or(Entry {
                    path: path.clone(),
                    inline: false,
                    active_source: None,
                    active_hash: 0,
                    generation: 0,
                    last_mtime: mtime,
                    last_checked_ms: now_ms,
                    last_error: None,
                    reloads: 0,
                    failures: 0,
                });
                entry.last_checked_ms = now_ms;
                entry.last_mtime = mtime;
                entry.failures += 1;
                self.failures += 1;
                entry.last_error = Some(err.clone());
                self.push_diagnostic(format!("{key}: {err}"));
                let result = ShaderReload {
                    path,
                    changed: true,
                    accepted: false,
                    generation: entry.generation,
                    hash: entry.active_hash,
                    diagnostic: Some(err),
                };
                self.insert_entry(key, entry);
                return result;
            }
        };
        let source = String::from_utf8_lossy(&bytes).into_owned();
        let hash = Self::hash_source(&key, &source);
        let validation = self.validate_cached(&key, &source, hash);
        let mut entry = self.entries.remove(&key).unwrap_or(Entry {
            path: path.clone(),
            inline: false,
            active_source: None,
            active_hash: 0,
            generation: 0,
            last_mtime: mtime,
            last_checked_ms: now_ms,
            last_error: None,
            reloads: 0,
            failures: 0,
        });
        entry.last_mtime = mtime;
        entry.last_checked_ms = now_ms;
        let changed = entry.active_hash != hash || entry.active_source.is_none();
        let result = match validation {
            Ok(_) => {
                if changed {
                    entry.active_source = Some(source);
                    entry.active_hash = hash;
                    entry.generation += 1;
                    entry.reloads += 1;
                    entry.last_error = None;
                    self.reloads += 1;
                }
                ShaderReload {
                    path,
                    changed,
                    accepted: true,
                    generation: entry.generation,
                    hash,
                    diagnostic: entry.last_error.clone(),
                }
            }
            Err(err) => {
                entry.failures += 1;
                self.failures += 1;
                let diagnostic = err.to_string();
                entry.last_error = Some(diagnostic.clone());
                self.push_diagnostic(format!("{key}: {diagnostic}"));
                ShaderReload {
                    path,
                    changed,
                    accepted: false,
                    generation: entry.generation,
                    hash,
                    diagnostic: Some(diagnostic),
                }
            }
        };
        self.insert_entry(key, entry);
        result
    }

    /// Polls every tracked file, respecting the poll interval. Returns one
    /// outcome per file whose mtime was checked.
    pub fn poll(&mut self) -> Vec<ShaderReload> {
        let now = self.clock.now_millis();
        self.poll_at(now)
    }

    /// Polls using an explicit timestamp (milliseconds).
    pub fn poll_at(&mut self, now_ms: u64) -> Vec<ShaderReload> {
        let keys: Vec<String> = self
            .order
            .iter()
            .filter(|key| {
                self.entries
                    .get(*key)
                    .map(|e| {
                        !e.inline
                            && (e.last_checked_ms == 0
                                || now_ms.saturating_sub(e.last_checked_ms) >= self.poll_interval_ms)
                    })
                    .unwrap_or(false)
            })
            .cloned()
            .collect();
        let mut results = Vec::new();
        for key in keys {
            let Some(entry) = self.entries.get(&key) else {
                continue;
            };
            let path = entry.path.clone();
            self.checks += 1;
            let outcome = self.reload_at(path, key, now_ms, false);
            results.push(outcome);
        }
        results
    }

    /// Ensures a `@file:` shader exists and is up to date, returning its last
    /// good source. Invalid updates keep the previous source.
    pub fn resolve_file(&mut self, path: &Path) -> Result<String, ShaderError> {
        let key = Self::normalize_key(path);
        let now = self.clock.now_millis();
        let needs_reload = match self.entries.get(&key) {
            None => true,
            Some(entry) => entry.active_source.is_none(),
        };
        if needs_reload {
            self.checks += 1;
            let existed = self.entries.contains_key(&key);
            let outcome = self.reload_at(path.to_path_buf(), key.clone(), now, !existed);
            if outcome.diagnostic.is_some() || !outcome.accepted {
                if let Some(entry) = self.entries.get(&key) {
                    if let Some(source) = &entry.active_source {
                        return Ok(source.clone());
                    }
                }
                return Err(ShaderError {
                    message: outcome
                        .diagnostic
                        .unwrap_or_else(|| "shader failed to load".to_string()),
                });
            }
        }
        let entry = self
            .entries
            .get(&key)
            .ok_or_else(|| ShaderError {
                message: format!("shader {} not registered", path.display()),
            })?;
        entry
            .active_source
            .clone()
            .ok_or_else(|| ShaderError {
                message: entry
                    .last_error
                    .clone()
                    .unwrap_or_else(|| format!("shader {} has no valid source", path.display())),
            })
    }

    /// Last accepted WGSL source for `path`.
    pub fn source(&self, path: impl AsRef<Path>) -> Option<&str> {
        let key = Self::normalize_key(path.as_ref());
        self.entries
            .get(&key)
            .and_then(|e| e.active_source.as_deref())
    }

    /// Current generation for `path` (0 if never accepted).
    pub fn generation(&self, path: impl AsRef<Path>) -> u64 {
        let key = Self::normalize_key(path.as_ref());
        self.entries.get(&key).map(|e| e.generation).unwrap_or(0)
    }

    /// Last error recorded for `path`, if any.
    pub fn last_error(&self, path: impl AsRef<Path>) -> Option<&str> {
        let key = Self::normalize_key(path.as_ref());
        self.entries.get(&key).and_then(|e| e.last_error.as_deref())
    }

    /// Snapshot of all tracked shaders in LRU order.
    pub fn entries(&self) -> Vec<ShaderEntryInfo> {
        self.order
            .iter()
            .filter_map(|key| self.entries.get(key))
            .map(|e| ShaderEntryInfo {
                path: e.path.clone(),
                active_hash: e.active_hash,
                generation: e.generation,
                has_last_good: e.active_source.is_some(),
                last_error: e.last_error.clone(),
                reloads: e.reloads,
                failures: e.failures,
                last_good_bytes: e.active_source.as_ref().map(|s| s.len()).unwrap_or(0),
            })
            .collect()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.validation_cache.clear();
        self.validation_order.clear();
        self.diagnostics.clear();
    }
}

impl std::fmt::Debug for ShaderRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShaderRegistry")
            .field("entries", &self.entries.len())
            .field("validation_cache", &self.validation_cache.len())
            .field("reloads", &self.reloads)
            .field("failures", &self.failures)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader::USER_SHADER_TEMPLATE;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    struct FakeClock(AtomicU64);
    impl FakeClock {
        fn new() -> Self {
            Self(AtomicU64::new(1000))
        }
        fn set(&self, ms: u64) {
            self.0.store(ms, Ordering::SeqCst);
        }
        fn advance(&self, ms: u64) {
            self.0.fetch_add(ms, Ordering::SeqCst);
        }
    }
    impl ShaderClock for FakeClock {
        fn now_millis(&self) -> u64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    #[derive(Default)]
    struct FakeFs {
        files: Mutex<HashMap<PathBuf, (u64, Vec<u8>)>>,
        reads: AtomicU64,
    }
    impl FakeFs {
        fn write(&self, path: &str, mtime: u64, contents: &str) {
            self.files.lock().unwrap().insert(
                PathBuf::from(path),
                (mtime, contents.as_bytes().to_vec()),
            );
        }
    }
    impl ShaderFileSystem for FakeFs {
        fn read(&self, path: &Path) -> Result<Vec<u8>, String> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            self.files
                .lock()
                .unwrap()
                .get(path)
                .map(|(_, bytes)| bytes.clone())
                .ok_or_else(|| format!("read {}: not found", path.display()))
        }
        fn modified_millis(&self, path: &Path) -> Result<u64, String> {
            self.files
                .lock()
                .unwrap()
                .get(path)
                .map(|(mtime, _)| *mtime)
                .ok_or_else(|| format!("stat {}: not found", path.display()))
        }
    }

    fn valid_shader(color: &str) -> String {
        USER_SHADER_TEMPLATE.replace(
            "return vec4<f32>(base.rgb * pulse, base.a * u.viewport_opacity.z);",
            &format!("return vec4<f32>({color} * pulse, base.a * u.viewport_opacity.z);"),
        )
    }

    #[test]
    fn fake_clock_and_fs_reload_and_keep_last_good() {
        let clock = Arc::new(FakeClock::new());
        let fs = Arc::new(FakeFs::default());
        fs.write("/tmp/kani-render-hot/shader.wgsl", 10, &valid_shader("vec3<f32>(1.0, 0.0, 0.0)"));
        let mut reg = ShaderRegistry::with_backends(clock.clone(), fs.clone());
        reg.set_poll_interval_ms(100);
        let first = reg.register_file("/tmp/kani-render-hot/shader.wgsl");
        assert!(first.accepted && first.changed);
        assert_eq!(first.generation, 1);
        assert_eq!(reg.reloads(), 1);
        assert!(reg.source("/tmp/kani-render-hot/shader.wgsl").is_some());
        let initial_hash = first.hash;

        // No changes within the interval: poll is a no-op.
        clock.set(1050);
        assert!(reg.poll().is_empty());
        // Interval elapsed, file unchanged: mtime check yields unchanged.
        clock.set(1150);
        let poll = reg.poll();
        assert_eq!(poll.len(), 1);
        assert!(!poll[0].changed);
        assert!(poll[0].accepted);
        assert_eq!(poll[0].hash, initial_hash);
        assert_eq!(fs.reads.load(Ordering::SeqCst), 1);

        // Valid change: content reloads and generation increments.
        let second_src = valid_shader("vec3<f32>(0.0, 1.0, 0.0)");
        fs.write("/tmp/kani-render-hot/shader.wgsl", 20, &second_src);
        clock.advance(200);
        let poll = reg.poll();
        assert_eq!(poll.len(), 1);
        assert!(poll[0].changed && poll[0].accepted);
        assert_eq!(poll[0].generation, 2);
        assert_eq!(reg.source("/tmp/kani-render-hot/shader.wgsl"), Some(second_src.as_str()));

        // Invalid edit: rejected, last good source kept, diagnostics recorded.
        fs.write("/tmp/kani-render-hot/shader.wgsl", 30, "fn broken( -> {");
        clock.advance(200);
        let poll = reg.poll();
        assert_eq!(poll.len(), 1);
        assert!(poll[0].changed && !poll[0].accepted);
        assert_eq!(poll[0].generation, 2);
        assert!(poll[0].diagnostic.as_deref().unwrap_or("").contains("shader"));
        assert_eq!(reg.source("/tmp/kani-render-hot/shader.wgsl"), Some(second_src.as_str()));
        assert_eq!(reg.failures(), 1);
        assert_eq!(reg.generation("/tmp/kani-render-hot/shader.wgsl"), 2);
        assert!(reg.resolve_file(Path::new("/tmp/kani-render-hot/shader.wgsl")).is_ok());

        // Same invalid mtime again does not re-read; valid edit recovers.
        clock.advance(200);
        let poll = reg.poll();
        assert!(!poll[0].changed);
        fs.write("/tmp/kani-render-hot/shader.wgsl", 40, &valid_shader("vec3<f32>(0.0, 0.0, 1.0)"));
        clock.advance(200);
        let poll = reg.poll();
        assert!(poll[0].changed && poll[0].accepted);
        assert_eq!(poll[0].generation, 3);
    }

    #[test]
    fn validation_cache_reuses_path_hash_and_bounds_entries() {
        let clock = Arc::new(FakeClock::new());
        let fs = Arc::new(FakeFs::default());
        fs.write("/tmp/kani-render-hot/a.wgsl", 1, &valid_shader("vec3<f32>(1.0, 0.0, 0.0)"));
        fs.write("/tmp/kani-render-hot/b.wgsl", 1, &valid_shader("vec3<f32>(0.0, 1.0, 0.0)"));
        let mut reg = ShaderRegistry::with_backends(clock, fs.clone());
        reg.set_max_entries(2);
        assert!(reg.register_file("/tmp/kani-render-hot/a.wgsl").accepted);
        assert!(reg.register_file("/tmp/kani-render-hot/b.wgsl").accepted);
        assert_eq!(reg.validation_cache_misses(), 2);
        // Re-registering the same content hits the path+hash cache.
        assert!(reg.reload_file("/tmp/kani-render-hot/a.wgsl").accepted);
        assert_eq!(reg.validation_cache_hits(), 1);
        // Third path evicts the LRU tracked entry, keeping bounded state.
        fs.write("/tmp/kani-render-hot/c.wgsl", 1, &valid_shader("vec3<f32>(0.0, 0.0, 1.0)"));
        assert!(reg.register_file("/tmp/kani-render-hot/c.wgsl").accepted);
        assert_eq!(reg.len(), 2);
        assert!(reg.evictions() >= 1);
        assert!(reg.validation_cache_len() <= 2);
    }

    #[test]
    fn invalid_initial_shader_reports_error_without_panic() {
        let clock = Arc::new(FakeClock::new());
        let fs = Arc::new(FakeFs::default());
        fs.write("/tmp/kani-render-hot/bad.wgsl", 1, "not wgsl");
        let mut reg = ShaderRegistry::with_backends(clock, fs);
        let outcome = reg.register_file("/tmp/kani-render-hot/bad.wgsl");
        assert!(!outcome.accepted);
        assert!(outcome.diagnostic.is_some());
        assert_eq!(outcome.generation, 0);
        assert!(reg.source("/tmp/kani-render-hot/bad.wgsl").is_none());
        assert!(reg.resolve_file(Path::new("/tmp/kani-render-hot/bad.wgsl")).is_err());
        assert_eq!(reg.failures(), 1);
        assert!(!reg.diagnostics().is_empty());
    }

    #[test]
    fn inline_sources_are_not_polled_as_files() {
        let clock = Arc::new(FakeClock::new());
        let mut reg = ShaderRegistry::with_backends(clock.clone(), Arc::new(FakeFs::default()));
        let valid = valid_shader("vec3<f32>(1.0, 0.0, 0.0)");
        let registered = reg.register_source("inline:demo", &valid);
        assert!(registered.accepted);
        clock.advance(1000);
        assert!(reg.poll().is_empty());
        assert_eq!(reg.failures(), 0);
        assert!(reg.diagnostics().is_empty());
        assert_eq!(reg.source("inline:demo"), Some(valid.as_str()));
        assert_eq!(reg.checks(), 0);
    }

    #[test]
    fn file_ref_prefix_parsing() {
        assert_eq!(parse_shader_file_ref("@file: /tmp/kani-render-hot/x.wgsl"), Some("/tmp/kani-render-hot/x.wgsl"));
        assert_eq!(parse_shader_file_ref("  @file:foo.wgsl "), Some("foo.wgsl"));
        assert_eq!(parse_shader_file_ref("@vertex fn vs_main() {}"), None);
    }

    #[test]
    fn real_filesystem_roundtrip_under_temp_dir() {
        let dir = std::env::temp_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("kani-render-hot-{}.wgsl", std::process::id()));
        std::fs::write(&path, valid_shader("vec3<f32>(1.0, 0.0, 0.0)")).unwrap();
        let clock = Arc::new(FakeClock::new());
        let mut reg = ShaderRegistry::with_backends(clock.clone(), Arc::new(SystemFileSystem));
        let first = reg.register_file(&path);
        assert!(first.accepted && first.changed);
        let resolved = reg.resolve_file(&path).unwrap();
        assert!(resolved.contains("vs_main"));
        // Timestamp check with system FS and forced reload after rewrite.
        std::fs::write(&path, valid_shader("vec3<f32>(0.0, 0.0, 1.0)")).unwrap();
        let second = reg.reload_file(&path);
        assert!(second.accepted);
        assert_eq!(second.generation, 2);
        std::fs::write(&path, "broken shader").unwrap();
        let third = reg.reload_file(&path);
        assert!(!third.accepted);
        assert_eq!(reg.generation(&path), 2);
        assert!(reg.resolve_file(&path).is_ok());
        let _ = std::fs::remove_file(&path);
        // Missing file failure keeps last good.
        let missing = reg.reload_file(&path);
        assert!(!missing.accepted);
        assert_eq!(reg.generation(&path), 2);
    }
}
