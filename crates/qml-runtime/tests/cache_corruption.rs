// SPDX-License-Identifier: AGPL-3.0-only
//! Deterministic AST cache corruption/recovery tests.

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
            "qml-cache-fuzz-{}-{}-{}",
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

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            (self.next() % bound as u64) as usize
        }
    }

    fn byte(&mut self) -> u8 {
        (self.next() >> 24) as u8
    }
}

const SOURCE: &str = r#"
import QtQuick
import Quickshell
QtObject {
    id: root
    property int value: 73
    property string label: "cached-😀"
    property int doubled: value * 2
    property list<string> names: ["a", "b"]
    signal changed(int value)
    function bump(step: int): int { value = value + step; changed(value); return value; }
    enum Mode { Idle = 0, Busy = 1 }
    component Badge: Rectangle { width: 2 }
    Item { property var nested: { a: [1, 2, 3] } }
}
"#;

fn cache_engine(dir: &Path) -> Engine {
    Engine::with_config(EngineConfig {
        strict: true,
        qml_cache: QmlCacheConfig::at(dir),
        ..EngineConfig::default()
    })
}

fn write_source(dir: &Path) -> PathBuf {
    let source_dir = dir.join("src");
    fs::create_dir_all(&source_dir).unwrap();
    let path = source_dir.join("main.qml");
    fs::write(&path, SOURCE).unwrap();
    path
}

fn only_cache_file(dir: &Path) -> PathBuf {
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
    assert_eq!(files.len(), 1, "expected one cache entry, got {files:?}");
    files.pop().unwrap()
}

fn assert_loaded(engine: &mut Engine, file: &Path, iteration: usize) {
    let root = engine.load_file(file).unwrap_or_else(|error| {
        panic!("iteration {iteration}: cache corruption must fall back to source: {error}")
    });
    assert_eq!(
        engine.get_property(root, "doubled").unwrap(),
        QmlValue::Number(146.0),
        "iteration {iteration}"
    );
    assert_eq!(
        engine.get_property(root, "label").unwrap(),
        QmlValue::String("cached-😀".into()),
        "iteration {iteration}"
    );
    let stats = engine.qml_cache_stats().expect("cache stats enabled");
    assert_eq!(stats.corruptions, 1, "iteration {iteration}: {stats:?}");
    assert_eq!(stats.hits, 0, "iteration {iteration}: {stats:?}");
    assert_eq!(stats.misses, 1, "iteration {iteration}: {stats:?}");
    assert_eq!(stats.parses, 1, "iteration {iteration}: {stats:?}");
    assert_eq!(stats.writes, 1, "iteration {iteration}: {stats:?}");
}

fn assert_cache_hit_after_repair(cache_dir: &Path, file: &Path, iteration: usize) {
    let mut hit = cache_engine(cache_dir);
    let root = hit.load_file(file).unwrap_or_else(|error| {
        panic!("iteration {iteration}: repaired cache must load: {error}")
    });
    assert_eq!(
        hit.get_property(root, "doubled").unwrap(),
        QmlValue::Number(146.0),
        "iteration {iteration}"
    );
    let stats = hit.qml_cache_stats().unwrap();
    assert_eq!(stats.hits, 1, "iteration {iteration}: {stats:?}");
    assert_eq!(stats.corruptions, 0, "iteration {iteration}: {stats:?}");
    assert_eq!(stats.parses, 0, "iteration {iteration}: {stats:?}");
}

#[test]
fn cache_truncation_version_checksum_and_random_bytes_recover() {
    let tmp = TempDir::new("corruptions");
    let file = write_source(tmp.path());
    let cache_dir = tmp.path().join("cache");
    let mut seed_engine = cache_engine(&cache_dir);
    seed_engine.load_file(&file).unwrap();
    let entry = only_cache_file(&cache_dir);
    let valid = fs::read(&entry).unwrap();
    assert!(valid.len() > 64, "entry unexpectedly small: {}", valid.len());

    // Structural corruptions followed by deterministic random mutations and
    // truncations. Each case must fall back to parsing, repair the entry and
    // hit on the next engine.
    let mut cases: Vec<(String, Vec<u8>)> = Vec::new();
    cases.push(("empty".into(), Vec::new()));
    cases.push(("garbage".into(), b"not a cache entry".to_vec()));
    cases.push(("magic".into(), {
        let mut bytes = valid.clone();
        bytes[0] ^= 0xFF;
        bytes
    }));
    cases.push(("version_plus_one".into(), {
        let mut bytes = valid.clone();
        let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        bytes[4..8].copy_from_slice(&(version + 1).to_le_bytes());
        bytes
    }));
    cases.push(("version_max".into(), {
        let mut bytes = valid.clone();
        bytes[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        bytes
    }));
    for offset in [8usize, 12, 16, 32, 64, 128, valid.len() - 1] {
        if offset < valid.len() {
            let mut bytes = valid.clone();
            bytes[offset] ^= 0xA5;
            cases.push((format!("flip_{offset}"), bytes));
        }
    }
    cases.push(("trailing".into(), {
        let mut bytes = valid.clone();
        bytes.extend_from_slice(b"trailing");
        bytes
    }));
    cases.push(("huge_options_len".into(), {
        let mut bytes = valid.clone();
        bytes[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        bytes
    }));
    cases.push(("huge_payload_len".into(), {
        let mut bytes = valid.clone();
        // The payload length field is 32 bytes before the checksum and payload;
        // locate it via the documented header layout for this entry size.
        let options_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let path_len_offset = 12 + options_len;
        let path_len = u32::from_le_bytes(
            bytes[path_len_offset..path_len_offset + 4]
                .try_into()
                .unwrap(),
        ) as usize;
        let payload_len_offset = path_len_offset + 4 + path_len + 32;
        bytes[payload_len_offset..payload_len_offset + 4]
            .copy_from_slice(&u32::MAX.to_le_bytes());
        bytes
    }));
    for (index, length) in [
        0usize,
        1,
        2,
        3,
        4,
        7,
        8,
        12,
        valid.len() / 8,
        valid.len() / 4,
        valid.len() / 2,
        valid.len() - 32,
    ]
    .into_iter()
    .enumerate()
    {
        if length <= valid.len() {
            cases.push((format!("truncate_{index}_{length}"), valid[..length].to_vec()));
        }
    }

    let mut rng = Rng::new(0xc0ff_ee00_1234_5678);
    for index in 0..40 {
        let len = rng.below(valid.len().max(1));
        let mut bytes = valid[..len].to_vec();
        let flips = 1 + rng.below(4);
        for _ in 0..flips {
            if bytes.is_empty() {
                bytes.push(rng.byte());
            } else {
                let idx = rng.below(bytes.len());
                bytes[idx] = rng.byte();
            }
        }
        cases.push((format!("random_mutated_{index}"), bytes));
    }
    for index in 0..20 {
        let len = rng.below(300);
        let bytes: Vec<u8> = (0..len).map(|_| rng.byte()).collect();
        cases.push((format!("random_bytes_{index}"), bytes));
    }

    for (iteration, (label, bytes)) in cases.iter().enumerate() {
        fs::write(&entry, bytes).unwrap();
        let mut engine = cache_engine(&cache_dir);
        assert_loaded(&mut engine, &file, iteration);
        // Ensure the entry file was rewritten and is hit by a fresh engine.
        let repaired = fs::read(&entry).unwrap();
        assert!(repaired.starts_with(b"KQMC"), "{label}: entry not repaired");
        assert_cache_hit_after_repair(&cache_dir, &file, iteration);
        // Keep the canonical valid bytes for the next structural case.
        fs::write(&entry, &valid).unwrap();
    }
}

#[test]
fn cache_unusable_directory_falls_back_without_panicking() {
    let tmp = TempDir::new("unusable");
    let file = write_source(tmp.path());
    // Point the cache directory at an existing regular file: create_dir_all and
    // entry reads fail, but loading the QML source must still work cleanly.
    let blocker = tmp.path().join("cache-is-a-file");
    fs::write(&blocker, b"blocked").unwrap();

    let mut engine = cache_engine(&blocker);
    let root = engine.load_file(&file).unwrap();
    assert_eq!(
        engine.get_property(root, "doubled").unwrap(),
        QmlValue::Number(146.0)
    );
    let stats = engine.qml_cache_stats().unwrap();
    assert_eq!(stats.hits, 0);
    assert_eq!(stats.misses, 1);
    assert_eq!(stats.writes, 0);
    assert!(stats.write_errors >= 1, "{stats:?}");
    assert_eq!(engine.cleanup_qml_cache(), 0);
}

#[test]
fn cleanup_handles_random_cache_dir_entries_without_panicking() {
    let tmp = TempDir::new("cleanup-fuzz");
    let file = write_source(tmp.path());
    let cache_dir = tmp.path().join("cache");
    fs::create_dir_all(&cache_dir).unwrap();
    let mut rng = Rng::new(0xfeed_face_dead_beef);
    for index in 0..60 {
        let name = if index % 3 == 0 {
            format!("qml-fuzz-{index}.qmlc")
        } else if index % 3 == 1 {
            format!(".tmp-qml-fuzz-{index}.qmlc")
        } else {
            format!("other-{index}.txt")
        };
        let len = rng.below(180);
        let bytes: Vec<u8> = (0..len).map(|_| rng.byte()).collect();
        fs::write(cache_dir.join(name), bytes).unwrap();
    }
    let mut engine = cache_engine(&cache_dir);
    engine.load_file(&file).unwrap();
    let removed = engine.cleanup_qml_cache();
    assert!(removed >= 20, "removed {removed}");
    // The valid entry survives cleanup and still hits.
    let mut again = cache_engine(&cache_dir);
    again.load_file(&file).unwrap();
    assert_eq!(again.qml_cache_stats().unwrap().hits, 1);
}
