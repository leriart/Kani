// SPDX-License-Identifier: AGPL-3.0-only
//! Startup-cache and parallel preload regression tests.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use qml_runtime::{Engine, QmlValue};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let base = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!(
            "qml-startup-test-{}-{}-{}",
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

struct TreeSnapshot {
    objects: Vec<String>,
    root_value: QmlValue,
    bindings: usize,
    diagnostics: usize,
    scopes: usize,
}

fn snapshot(engine: &Engine, root: qml_runtime::ObjectId) -> TreeSnapshot {
    let mut objects: Vec<String> = engine
        .object_ids()
        .into_iter()
        .map(|id| engine.type_name(id).unwrap_or("").to_string())
        .collect();
    objects.sort();
    TreeSnapshot {
        objects,
        root_value: engine.get_property(root, "total").unwrap(),
        bindings: engine.bindings().len(),
        diagnostics: engine.diagnostics().len(),
        scopes: engine.scope_count(),
    }
}

fn write_fixture(dir: &Path, component_count: usize) -> PathBuf {
    let components = dir.join("components");
    fs::create_dir_all(&components).unwrap();
    fs::write(
        components.join("Widget.qml"),
        r#"
        import QtQuick
        Item {
            property int base: 3
            property int doubled: base * 2
        }
        "#,
    )
    .unwrap();
    fs::write(
        components.join("Settings.qml"),
        r#"
        pragma Singleton
        import QtQuick
        QtObject {
            property int value: 9
        }
        "#,
    )
    .unwrap();
    fs::write(
        components.join("util.js"),
        r#"
        .pragma library
        function answer() { return 7; }
        "#,
    )
    .unwrap();
    for index in 0..component_count {
        fs::write(
            components.join(format!("Extra{index:02}.qml")),
            format!(
                "import QtQuick\nQtObject {{ property int index: {index} }}\n"
            ),
        )
        .unwrap();
    }
    let main = dir.join("main.qml");
    fs::write(
        &main,
        r#"
        import QtQuick
        import "components"
        import "components/util.js" as Util
        QtObject {
            id: root
            property int direct: Util.answer()
            property int setting: Settings.value
            Widget { id: first; base: 5 }
            Widget { id: second; base: 6 }
            Widget { id: third; base: 7 }
            property int total: direct + setting + first.doubled + second.doubled + third.doubled
        }
        "#,
    )
    .unwrap();
    main
}

#[test]
fn parallel_preload_is_deterministic_and_reuses_templates() {
    let tmp = TempDir::new("preload");
    let main = write_fixture(tmp.path(), 32);

    let mut first = Engine::new();
    let root = first.load_file(&main).unwrap();
    let first_stats = first.load_stats().clone();
    assert_eq!(first.get_property(root, "total").unwrap(), QmlValue::Number(52.0));
    assert_eq!(first_stats.files_read, 1, "root only; imports came from preload");
    assert_eq!(first_stats.preloaded_documents, 34);
    assert_eq!(first_stats.parsed_documents, 35);
    assert_eq!(first_stats.parse_cache_hits, 5);
    assert_eq!(first_stats.singleton_dir_scans, 1);
    assert_eq!(first_stats.singleton_candidates, 1);
    assert_eq!(first_stats.singleton_instances, 1);
    assert_eq!(first_stats.component_instances, 4, "3 Widgets + Settings singleton");
    assert_eq!(first_stats.script_templates_parsed, 1);
    assert!(first_stats.binding_evaluations > 0);

    // Preloading order must not affect parsed cache contents or load results.
    let mut preloaded = Engine::new();
    let mut paths: Vec<PathBuf> = fs::read_dir(tmp.path().join("components"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("qml"))
        .collect();
    paths.sort();
    paths.reverse();
    let loaded = preloaded.preload_qml_files(&paths);
    assert_eq!(loaded, 34);
    assert_eq!(preloaded.load_stats().preloaded_documents, 34);
    let second_root = preloaded.load_file(&main).unwrap();
    let second_stats = preloaded.load_stats().clone();
    // Root was parsed after preload; the 35 component documents were reused.
    assert_eq!(second_stats.parsed_documents, 35);
    assert_eq!(second_stats.preloaded_documents, 34);

    let third_engine = {
        let mut engine = Engine::new();
        let root = engine.load_file(&main).unwrap();
        let result = snapshot(&engine, root);
        (engine, result)
    };
    let first_snapshot = snapshot(&first, root);
    let second_snapshot = snapshot(&preloaded, second_root);
    assert_eq!(first_snapshot.objects, second_snapshot.objects);
    assert_eq!(first_snapshot.objects, third_engine.1.objects);
    assert_eq!(first_snapshot.root_value, second_snapshot.root_value);
    assert_eq!(first_snapshot.root_value, third_engine.1.root_value);
    assert_eq!(first_snapshot.bindings, second_snapshot.bindings);
    assert_eq!(first_snapshot.bindings, third_engine.1.bindings);
    assert_eq!(first_snapshot.scopes, second_snapshot.scopes);
    assert_eq!(first_snapshot.diagnostics, 0);
    assert_eq!(second_snapshot.diagnostics, 0);
}

#[test]
fn in_memory_templates_invalidate_when_source_changes() {
    let tmp = TempDir::new("invalidate");
    let main = tmp.path().join("main.qml");
    let write = |value: i32| {
        fs::write(
            &main,
            format!(
                "import QtQuick\nQtObject {{ property int value: {value} }}\n"
            ),
        )
        .unwrap();
    };
    let mut engine = Engine::new();
    write(1);
    let first = engine.load_file(&main).unwrap();
    assert_eq!(engine.get_property(first, "value").unwrap(), QmlValue::Number(1.0));
    assert_eq!(engine.load_stats().parsed_documents, 1);
    assert_eq!(engine.load_stats().parse_cache_hits, 0);

    let cached = engine.load_file(&main).unwrap();
    assert_eq!(engine.get_property(cached, "value").unwrap(), QmlValue::Number(1.0));
    assert_eq!(engine.load_stats().parse_cache_hits, 1);

    write(7);
    let changed = engine.load_file(&main).unwrap();
    assert_eq!(engine.get_property(changed, "value").unwrap(), QmlValue::Number(7.0));
    assert_eq!(engine.load_stats().parsed_documents, 2);
    assert_eq!(engine.load_stats().parse_cache_hits, 1);
}

#[test]
fn preload_is_noop_with_persistent_cache_enabled() {
    let tmp = TempDir::new("cache-noop");
    let main = write_fixture(tmp.path(), 2);
    let cache_dir = tmp.path().join("cache");
    let mut engine = Engine::with_config(qml_runtime::EngineConfig {
        strict: false,
        qml_cache: qml_runtime::QmlCacheConfig::at(&cache_dir),
        ..qml_runtime::EngineConfig::default()
    });
    let components: Vec<PathBuf> = fs::read_dir(tmp.path().join("components"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("qml"))
        .collect();
    assert_eq!(engine.preload_qml_files(&components), 0);
    assert_eq!(engine.load_stats().preloaded_documents, 0);

    engine.load_file(&main).unwrap();
    let stats = engine.qml_cache_stats().unwrap();
    assert!(stats.writes > 0);
    assert_eq!(stats.parses, stats.misses);
}
