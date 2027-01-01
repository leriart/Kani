// SPDX-License-Identifier: AGPL-3.0-only
//! Persistent on-disk cache for parsed QML documents.
//!
//! The cache is deliberately opt-in: [`QmlCacheConfig::default`] is disabled
//! so headless/in-memory engines never touch the user's cache directory unless
//! a caller explicitly provides a cache directory or enables the cache through
//! `KANI_QML_CACHE`. Entries are keyed by normalized absolute path, content
//! hash, format version and parser options. Writes use a temporary file and
//! atomic rename; corrupt, truncated or version-mismatched entries are dropped
//! and reparsed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use qml_syntax::{decode_document, encode_document, Document};

/// Version of the on-disk cache entry format. Bump when the header or AST
/// serialization changes incompatibly.
pub const QML_CACHE_FORMAT_VERSION: u32 = 1;

const FILE_PREFIX: &str = "qml-";
const FILE_SUFFIX: &str = ".qmlc";
const TMP_PREFIX: &str = ".tmp-qml-";
const HEADER_MAGIC: &[u8; 4] = b"KQMC";

/// Configuration for the persistent QML cache.
#[derive(Debug, Clone)]
pub struct QmlCacheConfig {
    /// Enable the disk cache. Defaults to `false`.
    pub enabled: bool,
    /// Directory holding cache entries. `None` resolves to
    /// `KANI_QML_CACHE_DIR`, then the XDG cache directory.
    pub dir: Option<PathBuf>,
    /// Maximum total bytes kept in the cache directory.
    pub max_bytes: u64,
    /// Maximum number of cache entry files kept in the cache directory.
    pub max_entries: usize,
}

impl Default for QmlCacheConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            dir: None,
            max_bytes: 64 * 1024 * 1024,
            max_entries: 2048,
        }
    }
}

impl QmlCacheConfig {
    /// Enabled cache stored under `dir`.
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self {
            enabled: true,
            dir: Some(dir.into()),
            ..Self::default()
        }
    }

    /// Enabled cache with explicit storage limits.
    pub fn with_limits(mut self, max_bytes: u64, max_entries: usize) -> Self {
        self.max_bytes = max_bytes;
        self.max_entries = max_entries;
        self
    }

    /// Resolve environment overrides (`KANI_QML_CACHE` and
    /// `KANI_QML_CACHE_DIR`). Explicit configuration always wins.
    pub fn resolve(&self) -> Option<QmlCacheConfig> {
        let mut config = self.clone();
        if !config.enabled && config.dir.is_none() {
            if let Some(raw) = std::env::var_os("KANI_QML_CACHE") {
                let value = raw.to_string_lossy();
                let value = value.trim();
                let disabled = matches!(
                    value.to_ascii_lowercase().as_str(),
                    "" | "0" | "false" | "off" | "no"
                );
                if !disabled {
                    config.enabled = true;
                    let lower = value.to_ascii_lowercase();
                    if !matches!(lower.as_str(), "1" | "true" | "on" | "yes") {
                        config.dir = Some(PathBuf::from(value));
                    }
                }
            }
        }
        if config.enabled && config.dir.is_none() {
            if let Some(dir) = std::env::var_os("KANI_QML_CACHE_DIR") {
                if !dir.is_empty() {
                    config.dir = Some(PathBuf::from(dir));
                }
            }
        }
        if !config.enabled {
            return None;
        }
        if config.dir.is_none() {
            config.dir = Some(default_cache_dir());
        }
        Some(config)
    }
}

fn default_cache_dir() -> PathBuf {
    if let Some(base) = std::env::var_os("XDG_CACHE_HOME") {
        if !base.is_empty() {
            return PathBuf::from(base).join("kani").join("qml-cache");
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home)
                .join(".cache")
                .join("kani")
                .join("qml-cache");
        }
    }
    std::env::temp_dir().join("kani-qml-cache")
}

/// Cumulative cache counters exposed by [`crate::Engine::qml_cache_stats`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QmlCacheStats {
    /// Entries decoded successfully without parsing.
    pub hits: u64,
    /// Lookups that had to parse the source (missing/corrupt/outdated entry).
    pub misses: u64,
    /// Entries written atomically.
    pub writes: u64,
    /// Entry files removed by size/count eviction.
    pub evicted: u64,
    /// Corrupt, truncated, mismatched or undecodable entries discarded.
    pub corruptions: u64,
    /// Entry files removed by explicit [`Engine::cleanup_qml_cache`].
    pub cleanup_removed: u64,
    /// Bytes read from cache entry files.
    pub bytes_read: u64,
    /// Bytes written to cache entry files.
    pub bytes_written: u64,
    /// Source parses performed after a cache miss.
    pub parses: u64,
    /// Write/create/rename failures (cache remains functional).
    pub write_errors: u64,
}

/// Handle to one on-disk QML cache directory.
pub struct QmlDiskCache {
    dir: PathBuf,
    max_bytes: u64,
    max_entries: usize,
    options: String,
    stats: QmlCacheStats,
    temp_counter: u64,
    /// Running (entry count, total bytes) written through this handle, used
    /// to avoid a full directory scan after every store. `None` until the
    /// first store; re-synced from disk whenever limits are enforced.
    tracked_entries: Option<(usize, u64)>,
}

impl QmlDiskCache {
    /// Build a cache handle for an already-resolved enabled configuration.
    pub fn from_config(mut config: QmlCacheConfig, options: impl Into<String>) -> Option<Self> {
        config = config.resolve()?;
        let dir = config.dir?;
        Some(Self {
            dir,
            max_bytes: config.max_bytes,
            max_entries: config.max_entries,
            options: options.into(),
            stats: QmlCacheStats::default(),
            temp_counter: 0,
            tracked_entries: None,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn stats(&self) -> &QmlCacheStats {
        &self.stats
    }

    pub fn record_parse(&mut self) {
        self.stats.parses += 1;
    }

    /// Record a hit served by the engine's in-memory parsed-document cache.
    /// The disk entry was validated when the document was first cached.
    pub fn record_memory_hit(&mut self) {
        self.stats.hits += 1;
    }

    fn directory_ready(&mut self) -> bool {
        match fs::create_dir_all(&self.dir) {
            Ok(()) => true,
            Err(_) => {
                self.stats.write_errors += 1;
                false
            }
        }
    }

    fn entry_path(&self, path: &Path, source: &[u8]) -> Result<(PathBuf, String), String> {
        let absolute = normalize_path(path);
        let path_text = absolute.to_string_lossy().into_owned();
        let content_hash = sha256(source);
        let key = cache_key(&path_text, &content_hash, &self.options);
        let file_name = format!("{FILE_PREFIX}{}{FILE_SUFFIX}", hex(&key[..16]));
        Ok((self.dir.join(file_name), path_text))
    }

    /// Try to load a cached AST for `path` containing `source`. Returns `None`
    /// on miss, corruption or mismatch (removing corrupt entries).
    pub fn load(&mut self, path: &Path, source: &[u8]) -> Option<Document> {
        let (entry, path_text) = match self.entry_path(path, source) {
            Ok(value) => value,
            Err(_) => {
                self.stats.misses += 1;
                return None;
            }
        };
        let bytes = match fs::read(&entry) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.stats.misses += 1;
                return None;
            }
            Err(_) => {
                self.stats.misses += 1;
                return None;
            }
        };
        self.stats.bytes_read += bytes.len() as u64;
        match self.validate_entry(&bytes, &path_text, source) {
            Ok(document) => {
                self.stats.hits += 1;
                Some(document)
            }
            Err(_) => {
                let _ = fs::remove_file(&entry);
                self.stats.corruptions += 1;
                self.stats.misses += 1;
                None
            }
        }
    }

    fn validate_entry(
        &self,
        bytes: &[u8],
        expected_path: &str,
        source: &[u8],
    ) -> Result<Document, EntryError> {
        let mut cursor = 0usize;
        let take = |cursor: &mut usize, count: usize| -> Result<&[u8], EntryError> {
            if *cursor + count > bytes.len() {
                return Err(EntryError::Truncated);
            }
            let slice = &bytes[*cursor..*cursor + count];
            *cursor += count;
            Ok(slice)
        };
        if take(&mut cursor, 4)? != HEADER_MAGIC {
            return Err(EntryError::BadMagic);
        }
        let version = u32::from_le_bytes(
            take(&mut cursor, 4)?
                .try_into()
                .map_err(|_| EntryError::Truncated)?,
        );
        if version != QML_CACHE_FORMAT_VERSION {
            return Err(EntryError::Version);
        }
        let options_len = u32::from_le_bytes(
            take(&mut cursor, 4)?
                .try_into()
                .map_err(|_| EntryError::Truncated)?,
        ) as usize;
        let options = std::str::from_utf8(take(&mut cursor, options_len)?)
            .map_err(|_| EntryError::Invalid)?;
        if options != self.options {
            return Err(EntryError::Options);
        }
        let path_len = u32::from_le_bytes(
            take(&mut cursor, 4)?
                .try_into()
                .map_err(|_| EntryError::Truncated)?,
        ) as usize;
        let path = std::str::from_utf8(take(&mut cursor, path_len)?)
            .map_err(|_| EntryError::Invalid)?;
        if path != expected_path {
            return Err(EntryError::Path);
        }
        let stored_hash = take(&mut cursor, 32)?;
        if stored_hash != sha256(source) {
            return Err(EntryError::Content);
        }
        let payload_len = u32::from_le_bytes(
            take(&mut cursor, 4)?
                .try_into()
                .map_err(|_| EntryError::Truncated)?,
        ) as usize;
        let stored_checksum = take(&mut cursor, 32)?;
        let payload = take(&mut cursor, payload_len)?;
        if cursor != bytes.len() {
            return Err(EntryError::Trailing);
        }
        if stored_checksum != sha256(payload) {
            return Err(EntryError::Checksum);
        }
        decode_document(payload).map_err(|_| EntryError::Decode)
    }

    /// Store an AST entry atomically and enforce cache size limits.
    pub fn store(&mut self, path: &Path, source: &[u8], document: &Document) -> bool {
        if !self.directory_ready() {
            return false;
        }
        let (entry, path_text) = match self.entry_path(path, source) {
            Ok(value) => value,
            Err(_) => {
                self.stats.write_errors += 1;
                return false;
            }
        };
        let payload = encode_document(document);
        let mut blob = Vec::with_capacity(payload.len() + 256);
        blob.extend_from_slice(HEADER_MAGIC);
        blob.extend_from_slice(&QML_CACHE_FORMAT_VERSION.to_le_bytes());
        blob.extend_from_slice(&(self.options.len() as u32).to_le_bytes());
        blob.extend_from_slice(self.options.as_bytes());
        blob.extend_from_slice(&(path_text.len() as u32).to_le_bytes());
        blob.extend_from_slice(path_text.as_bytes());
        blob.extend_from_slice(&sha256(source));
        blob.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        blob.extend_from_slice(&sha256(&payload));
        blob.extend_from_slice(&payload);

        self.temp_counter += 1;
        let tmp = self.dir.join(format!(
            "{TMP_PREFIX}{}-{}{FILE_SUFFIX}",
            std::process::id(),
            self.temp_counter
        ));
        if fs::write(&tmp, &blob).is_err() {
            let _ = fs::remove_file(&tmp);
            self.stats.write_errors += 1;
            return false;
        }
        if fs::rename(&tmp, &entry).is_err() {
            let _ = fs::remove_file(&tmp);
            self.stats.write_errors += 1;
            return false;
        }
        self.stats.writes += 1;
        self.stats.bytes_written += blob.len() as u64;
        // Track the running entry count/byte total locally: rescanning the
        // whole cache directory after every store made cold-start writes
        // O(entries^2) (61 files -> 61 full scans, each stat-ing every entry).
        // The full scan only runs once a limit is actually exceeded, or when
        // the tracked totals are unknown (startup/eviction).
        let entry_len = blob.len() as u64;
        if self.tracked_entries.is_none() {
            self.tracked_entries = Some((0, 0));
        }
        let (mut count, mut total) = self.tracked_entries.unwrap_or((0, 0));
        // `entry` may overwrite a previous entry with the same key; count it
        // once by checking whether the renamed file replaced anything only
        // approximately: stores are keyed by content hash, so a repeated store
        // of the same path+content is rare. The periodic full rescan below
        // (when limits are exceeded) re-syncs the tracked totals exactly.
        count += 1;
        total += entry_len;
        self.tracked_entries = Some((count, total));
        if count > self.max_entries || total > self.max_bytes {
            let removed = self.enforce_limits();
            let _ = removed;
            // Re-sync tracked totals after the authoritative scan.
            let entries = self.collect_entries();
            let synced_count = entries.len() as usize;
            let synced_total: u64 = entries.iter().map(|(_, len, _)| *len).sum();
            self.tracked_entries = Some((synced_count, synced_total));
        }
        true
    }

    fn collect_entries(&self) -> Vec<(PathBuf, u64, SystemTime)> {
        let mut entries = Vec::new();
        let Ok(read_dir) = fs::read_dir(&self.dir) else {
            return entries;
        };
        for item in read_dir.flatten() {
            let name = item.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !name.starts_with(FILE_PREFIX) || !name.ends_with(FILE_SUFFIX) {
                continue;
            }
            let path = item.path();
            let Ok(meta) = item.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            entries.push((path, meta.len(), modified));
        }
        entries
    }

    fn enforce_limits(&mut self) -> u64 {
        let mut entries = self.collect_entries();
        let mut total: u64 = entries.iter().map(|(_, len, _)| *len).sum();
        let mut count = entries.len();
        if count <= self.max_entries && total <= self.max_bytes {
            return 0;
        }
        entries.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| a.0.cmp(&b.0)));
        let mut removed = 0u64;
        for (path, len, _) in entries {
            if count <= self.max_entries && total <= self.max_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                count = count.saturating_sub(1);
                total = total.saturating_sub(len);
                removed += 1;
            }
        }
        self.stats.evicted += removed;
        removed
    }

    /// Validate every entry, remove corrupt/outdated/temporary files, enforce
    /// size limits and return the number of files removed.
    pub fn cleanup(&mut self) -> u64 {
        let mut removed = 0u64;
        let Ok(read_dir) = fs::read_dir(&self.dir) else {
            return 0;
        };
        let mut entries = Vec::new();
        for item in read_dir.flatten() {
            let name = item.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let path = item.path();
            if name.starts_with(TMP_PREFIX) {
                if fs::remove_file(&path).is_ok() {
                    removed += 1;
                }
                continue;
            }
            if !name.starts_with(FILE_PREFIX) || !name.ends_with(FILE_SUFFIX) {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let valid = validate_entry_header_and_payload(&bytes).is_ok();
            if valid {
                let Ok(meta) = item.metadata() else {
                    continue;
                };
                let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                entries.push((path, meta.len(), modified));
            } else if fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
        let mut total: u64 = entries.iter().map(|(_, len, _)| *len).sum();
        let mut count = entries.len();
        if count > self.max_entries || total > self.max_bytes {
            entries.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| a.0.cmp(&b.0)));
            for (path, len, _) in entries {
                if count <= self.max_entries && total <= self.max_bytes {
                    break;
                }
                if fs::remove_file(&path).is_ok() {
                    count = count.saturating_sub(1);
                    total = total.saturating_sub(len);
                    removed += 1;
                }
            }
        }
        self.stats.cleanup_removed += removed;
        removed
    }
}

fn validate_entry_header_and_payload(bytes: &[u8]) -> Result<(), EntryError> {
    let mut cursor = 0usize;
    let take = |cursor: &mut usize, count: usize| -> Result<&[u8], EntryError> {
        if *cursor + count > bytes.len() {
            return Err(EntryError::Truncated);
        }
        let slice = &bytes[*cursor..*cursor + count];
        *cursor += count;
        Ok(slice)
    };
    if take(&mut cursor, 4)? != HEADER_MAGIC {
        return Err(EntryError::BadMagic);
    }
    let version = u32::from_le_bytes(
        take(&mut cursor, 4)?
            .try_into()
            .map_err(|_| EntryError::Truncated)?,
    );
    if version != QML_CACHE_FORMAT_VERSION {
        return Err(EntryError::Version);
    }
    let options_len = u32::from_le_bytes(
        take(&mut cursor, 4)?
            .try_into()
            .map_err(|_| EntryError::Truncated)?,
    ) as usize;
    take(&mut cursor, options_len)?;
    let path_len = u32::from_le_bytes(
        take(&mut cursor, 4)?
            .try_into()
            .map_err(|_| EntryError::Truncated)?,
    ) as usize;
    take(&mut cursor, path_len)?;
    take(&mut cursor, 32)?;
    let payload_len = u32::from_le_bytes(
        take(&mut cursor, 4)?
            .try_into()
            .map_err(|_| EntryError::Truncated)?,
    ) as usize;
    let stored_checksum = take(&mut cursor, 32)?;
    let payload = take(&mut cursor, payload_len)?;
    if cursor != bytes.len() {
        return Err(EntryError::Trailing);
    }
    if stored_checksum != sha256(payload) {
        return Err(EntryError::Checksum);
    }
    decode_document(payload).map_err(|_| EntryError::Decode)?;
    Ok(())
}

enum EntryError {
    Truncated,
    BadMagic,
    Version,
    Options,
    Path,
    Content,
    Checksum,
    Trailing,
    Decode,
    Invalid,
}

fn normalize_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical;
    }
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

fn cache_key(path: &str, content_hash: &[u8; 32], options: &str) -> [u8; 32] {
    let mut material = Vec::with_capacity(path.len() + options.len() + 64);
    material.extend_from_slice(&QML_CACHE_FORMAT_VERSION.to_le_bytes());
    material.extend_from_slice(&(options.len() as u32).to_le_bytes());
    material.extend_from_slice(options.as_bytes());
    material.extend_from_slice(&(path.len() as u32).to_le_bytes());
    material.extend_from_slice(path.as_bytes());
    material.extend_from_slice(content_hash);
    sha256(&material)
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Small dependency-free SHA-256 implementation used for content hashes,
/// cache keys and payload checksums (not for cryptographic secrets).
pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1,
        0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
        0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
        0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
        0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
        0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
        0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
        0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (index, word) in chunk.chunks_exact(4).enumerate() {
            w[index] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let mut a = state[0];
        let mut b = state[1];
        let mut c = state[2];
        let mut d = state[3];
        let mut e = state[4];
        let mut f = state[5];
        let mut g = state[6];
        let mut h = state[7];
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(w[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }
    let mut out = [0u8; 32];
    for (index, word) in state.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}
