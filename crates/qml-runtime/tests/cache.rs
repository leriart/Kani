// SPDX-License-Identifier: AGPL-3.0-only
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use qml_runtime::{Engine, EngineConfig, QmlCacheConfig, QmlValue};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let base = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!(
            "qml-cache-test-{}-{}-{}",
            std::process::id(),
            tag,
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cache_engine(dir: &Path, strict: bool) -> Engine {
    Engine::with_config(EngineConfig {
        strict,
        qml_cache: QmlCacheConfig::at(dir),
        ..EngineConfig::default()
    })
}

fn write_qml(dir: &Path, name: &str, value: i32) -> PathBuf {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(
        &path,
        format!(
            r#"
            import QtQuick
            QtObject {{
                id: root
                property int value: {value}
                property int doubled: value * 2
            }}
            "#
        ),
    )
    .unwrap();
    path
}

fn cache_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("qml-") && name.ends_with(".qmlc"))
        })
        .collect();
    files.sort();
    files
}

#[test]
fn cache_default_is_off() {
    let engine = Engine::new();
    assert!(engine.qml_cache_stats().is_none());
    assert!(engine.qml_cache_dir().is_none());
}

#[test]
fn cached_load_hits_and_avoids_reparsing() {
    let tmp = TempDir::new("hit");
    let source_dir = tmp.path().join("src");
    fs::create_dir_all(&source_dir).unwrap();
    let file = write_qml(&source_dir, "main.qml", 21);

    let cache_dir = tmp.path().join("cache");
    let mut first = cache_engine(&cache_dir, true);
    let root = first.load_file(&file).unwrap();
    assert_eq!(first.get_property(root, "doubled").unwrap(), QmlValue::Number(42.0));
    let stats = first.qml_cache_stats().unwrap();
    assert_eq!(stats.hits, 0);
    assert_eq!(stats.misses, 1);
    assert_eq!(stats.writes, 1);
    assert_eq!(stats.parses, 1);
    assert!(stats.bytes_written > 0);
    assert_eq!(cache_files(&cache_dir).len(), 1);

    // A fresh process/engine loads the same file repeatedly from cache. The
    // first engine parsed once; cached engines must not parse at all.
    let mut cached = cache_engine(&cache_dir, true);
    for _ in 0..25 {
        let root = cached.load_file(&file).unwrap();
        assert_eq!(cached.get_property(root, "doubled").unwrap(), QmlValue::Number(42.0));
    }
    let stats = cached.qml_cache_stats().unwrap();
    assert_eq!(stats.hits, 25);
    assert_eq!(stats.misses, 0);
    assert_eq!(stats.writes, 0);
    assert_eq!(stats.parses, 0);
    assert!(stats.bytes_read > 0);
    assert_eq!(cache_files(&cache_dir).len(), 1);
}

#[test]
fn corrupt_cache_entry_recovers_by_reparsing() {
    let tmp = TempDir::new("corrupt");
    let source_dir = tmp.path().join("src");
    let file = write_qml(&source_dir, "main.qml", 5);
    let cache_dir = tmp.path().join("cache");
    let mut engine = cache_engine(&cache_dir, true);
    engine.load_file(&file).unwrap();
    let entry = cache_files(&cache_dir).pop().unwrap();
    let mut bytes = fs::read(&entry).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0x5A;
    fs::write(&entry, &bytes).unwrap();

    let mut recovered = cache_engine(&cache_dir, true);
    let root = recovered.load_file(&file).unwrap();
    assert_eq!(recovered.get_property(root, "value").unwrap(), QmlValue::Number(5.0));
    let stats = recovered.qml_cache_stats().unwrap();
    assert_eq!(stats.corruptions, 1);
    assert_eq!(stats.misses, 1);
    assert_eq!(stats.parses, 1);
    assert_eq!(stats.writes, 1);

    // The corrupted entry was replaced and can be hit again.
    let mut again = cache_engine(&cache_dir, true);
    again.load_file(&file).unwrap();
    assert_eq!(again.qml_cache_stats().unwrap().hits, 1);
}

#[test]
fn version_mismatch_cache_entry_is_rejected_and_rewritten() {
    let tmp = TempDir::new("version");
    let source_dir = tmp.path().join("src");
    let file = write_qml(&source_dir, "main.qml", 9);
    let cache_dir = tmp.path().join("cache");
    let mut engine = cache_engine(&cache_dir, true);
    engine.load_file(&file).unwrap();
    let entry = cache_files(&cache_dir).pop().unwrap();
    let mut bytes = fs::read(&entry).unwrap();
    // Format version sits right after the 4-byte magic in the header.
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    bytes[4..8].copy_from_slice(&(version + 1).to_le_bytes());
    fs::write(&entry, &bytes).unwrap();

    let mut recovered = cache_engine(&cache_dir, true);
    let root = recovered.load_file(&file).unwrap();
    assert_eq!(recovered.get_property(root, "value").unwrap(), QmlValue::Number(9.0));
    let stats = recovered.qml_cache_stats().unwrap();
    assert_eq!(stats.corruptions, 1);
    assert_eq!(stats.misses, 1);
    assert_eq!(stats.parses, 1);
    assert_eq!(stats.writes, 1);
    let repaired = fs::read(&entry).unwrap();
    assert_eq!(
        u32::from_le_bytes(repaired[4..8].try_into().unwrap()),
        qml_runtime::QML_CACHE_FORMAT_VERSION
    );
}

#[test]
fn file_changes_invalidate_cache_entries() {
    let tmp = TempDir::new("change");
    let source_dir = tmp.path().join("src");
    let cache_dir = tmp.path().join("cache");
    let file = write_qml(&source_dir, "main.qml", 1);
    let mut engine = cache_engine(&cache_dir, true);
    let first = engine.load_file(&file).unwrap();
    assert_eq!(engine.get_property(first, "value").unwrap(), QmlValue::Number(1.0));

    write_qml(&source_dir, "main.qml", 7);
    let second = engine.load_file(&file).unwrap();
    assert_eq!(engine.get_property(second, "value").unwrap(), QmlValue::Number(7.0));
    let stats = engine.qml_cache_stats().unwrap();
    assert_eq!(stats.misses, 2);
    assert_eq!(stats.parses, 2);
    assert_eq!(stats.hits, 0);
    assert_eq!(stats.writes, 2);
    // Changed content creates a second content-addressed entry; old entries
    // are bounded/evicted once limits are reached.
    assert_eq!(cache_files(&cache_dir).len(), 2);
}

#[test]
fn cache_eviction_bounds_entries_and_bytes() {
    let tmp = TempDir::new("evict");
    let source_dir = tmp.path().join("src");
    fs::create_dir_all(&source_dir).unwrap();
    let cache_dir = tmp.path().join("cache");
    let mut engine = Engine::with_config(EngineConfig {
        qml_cache: QmlCacheConfig::at(&cache_dir).with_limits(1024 * 1024, 2),
        ..EngineConfig::default()
    });
    for index in 0..6 {
        let file = write_qml(&source_dir, &format!("file{index}.qml"), index);
        engine.load_file(&file).unwrap();
    }
    let stats = engine.qml_cache_stats().unwrap();
    assert_eq!(stats.writes, 6);
    assert!(stats.evicted >= 4, "evicted {}", stats.evicted);
    assert!(cache_files(&cache_dir).len() <= 2);

    // Byte budget: a tiny max_bytes evicts everything, including the new entry.
    let byte_dir = tmp.path().join("cache-bytes");
    let mut byte_engine = Engine::with_config(EngineConfig {
        qml_cache: QmlCacheConfig::at(&byte_dir).with_limits(16, 100),
        ..EngineConfig::default()
    });
    let file = write_qml(&source_dir, "small.qml", 1);
    byte_engine.load_file(&file).unwrap();
    let stats = byte_engine.qml_cache_stats().unwrap();
    assert!(stats.evicted >= 1);
    assert!(cache_files(&byte_dir).is_empty());
}

#[test]
fn cleanup_removes_corrupt_stale_and_temporary_files() {
    let tmp = TempDir::new("cleanup");
    let source_dir = tmp.path().join("src");
    let file = write_qml(&source_dir, "main.qml", 3);
    let cache_dir = tmp.path().join("cache");
    fs::create_dir_all(&cache_dir).unwrap();
    fs::write(cache_dir.join("qml-corrupt.qmlc"), b"not a cache entry").unwrap();
    fs::write(cache_dir.join(".tmp-qml-leftover.qmlc"), b"partial").unwrap();
    let mut stale = Vec::new();
    stale.extend_from_slice(b"KQMC");
    stale.extend_from_slice(&999u32.to_le_bytes());
    stale.extend_from_slice(&0u32.to_le_bytes());
    stale.extend_from_slice(&0u32.to_le_bytes());
    stale.extend_from_slice(&[0u8; 32]);
    stale.extend_from_slice(&0u32.to_le_bytes());
    stale.extend_from_slice(&[0u8; 32]);
    fs::write(cache_dir.join("qml-version.qmlc"), stale).unwrap();
    // Also a valid entry that cleanup should keep.
    let mut engine = cache_engine(&cache_dir, true);
    engine.load_file(&file).unwrap();
    // Two synthetic qml-* files plus the freshly written valid entry (the
    // temporary file is not matched by cache_files).
    assert_eq!(cache_files(&cache_dir).len(), 3);
    let removed = engine.cleanup_qml_cache();
    assert!(removed >= 3, "cleanup removed {removed}");
    assert_eq!(cache_files(&cache_dir).len(), 1);
    assert!(engine.qml_cache_stats().unwrap().cleanup_removed >= 3);
    // The kept entry still hits.
    let mut again = cache_engine(&cache_dir, true);
    again.load_file(&file).unwrap();
    assert_eq!(again.qml_cache_stats().unwrap().hits, 1);
}

#[test]
fn set_qml_cache_can_enable_and_disable_at_runtime() {
    let tmp = TempDir::new("runtime-toggle");
    let source_dir = tmp.path().join("src");
    let file = write_qml(&source_dir, "main.qml", 11);
    let cache_dir = tmp.path().join("cache");
    let mut engine = Engine::new();
    assert!(!engine.set_qml_cache(QmlCacheConfig::default()));
    assert!(engine.set_qml_cache(QmlCacheConfig::at(&cache_dir)));
    engine.load_file(&file).unwrap();
    assert_eq!(engine.qml_cache_stats().unwrap().writes, 1);
    let mut cached = Engine::new();
    cached.set_qml_cache(QmlCacheConfig::at(&cache_dir));
    cached.load_file(&file).unwrap();
    assert_eq!(cached.qml_cache_stats().unwrap().hits, 1);
}
