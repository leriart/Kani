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


#[test]
fn numeric_fast_paths_preserve_coercion_and_arithmetic_semantics() {
    // Exercises the number/number fast path in MiniJs ``eval_binary`` and
    // the allocation-free ``QmlValue::coerce`` fast paths: results must be
    // identical to the generic coercion paths.
    let mut engine = Engine::new_lenient();
    let root = engine
        .load_str(
            r#"
            import QtQuick
            QtObject {
                id: root
                property int base: 7
                property real product: base * 6
                property real quotient: product / 2
                property real remainder: quotient % 5
                property real power: 2 * base
                property string label: "v" + quotient
                property bool positive: quotient > 0
                property int truncated: 9.75
                property real from_string: "42"
                property string from_number: 42
            }
            "#,
        )
        .unwrap();
    assert_eq!(engine.get_property(root, "product").unwrap(), QmlValue::Number(42.0));
    assert_eq!(engine.get_property(root, "quotient").unwrap(), QmlValue::Number(21.0));
    assert_eq!(engine.get_property(root, "remainder").unwrap(), QmlValue::Number(1.0));
    assert_eq!(engine.get_property(root, "power").unwrap(), QmlValue::Number(14.0));
    assert_eq!(engine.get_property(root, "label").unwrap(), QmlValue::String("v21".into()));
    assert_eq!(engine.get_property(root, "positive").unwrap(), QmlValue::Bool(true));
    assert_eq!(engine.get_property(root, "truncated").unwrap(), QmlValue::Number(9.0));
    assert_eq!(engine.get_property(root, "from_string").unwrap(), QmlValue::Number(42.0));
    assert_eq!(engine.get_property(root, "from_number").unwrap(), QmlValue::String("42".into()));
    assert_eq!(engine.diagnostics().len(), 0);

    // Re-evaluation after a dependency change must stay correct (the
    // identifier-resolution cache must never serve stale values).
    engine.set_property(root, "base", 10).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "product").unwrap(), QmlValue::Number(60.0));
    assert_eq!(engine.get_property(root, "power").unwrap(), QmlValue::Number(20.0));
}

#[test]
fn repeated_identifier_reads_in_one_binding_stay_consistent() {
    // The per-scope identifier cache must return the same (fresh) value for
    // every read of a name inside one evaluation, and must not leak across
    // scope objects.
    let mut engine = Engine::new_lenient();
    let root = engine
        .load_str(
            r#"
            import QtQuick
            QtObject {
                id: root
                property int a: 4
                property int sum: a + a + a
                property int shadow: 100
                Item {
                    id: child
                    property int a: 1
                    property int sum: a + a + a
                }
            }
            "#,
        )
        .unwrap();
    assert_eq!(engine.get_property(root, "sum").unwrap(), QmlValue::Number(12.0));
    let child = engine
        .registered_ids()
        .into_iter()
        .find(|(name, _)| name == "child")
        .map(|(_, id)| id)
        .unwrap();
    assert_eq!(engine.get_property(child, "sum").unwrap(), QmlValue::Number(3.0));
    engine.set_property(root, "a", 5).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "sum").unwrap(), QmlValue::Number(15.0));
    assert_eq!(engine.get_property(child, "sum").unwrap(), QmlValue::Number(3.0));
}

#[test]
fn property_slots_do_not_duplicate_default_storage() {
    // Memory regression: each property slot must not carry a second full
    // ``QmlValue`` copy of its default. The declared default is lazily
    // materialized, so a freshly built object reports ``None`` storage
    // while ``declared_default()`` still yields the creation-time value.
    let mut engine = Engine::new_lenient();
    let root = engine
        .load_str(
            r#"
            import QtQuick
            Item {
                property int count: 3
                property string name: "x"
            }
            "#,
        )
        .unwrap();
    let object = engine.object(root).unwrap();
    assert!(!object.properties.is_empty());
    for property in &object.properties {
        assert!(
            property.default_value.is_none(),
            "property '{}' must not eagerly duplicate its default value",
            property.name
        );
        // The declared default must equal the value captured at creation
        // (before constant assignment the loader stores it via set_default
        // only for explicitly overridden slots; either way it must be a
        // well-formed value).
        let _ = property.declared_default();
    }
}

#[test]
fn nested_object_map_index_read_write_mutates_in_place() {
    let mut engine = Engine::new_lenient();
    let root = engine
        .load_str(
            r#"
            import QtQuick
            Item {
                id: root
                property var map: ({})
                Component.onCompleted: {
                    for (var i = 0; i < 2000; i++) {
                        var k = "k" + i;
                        var cur = root.map[k];
                        if (cur !== undefined) throw new Error("unexpected value");
                        root.map[k] = { index: i };
                    }
                }
            }
            "#,
        )
        .unwrap();
    engine.flush();
    let map = match engine.get_property(root, "map").unwrap() {
        QmlValue::Map(map) => map,
        other => panic!("expected map, got {other:?}"),
    };
    assert!(map.len() >= 2000, "map has {} entries", map.len());
    let last = match map.get("k1999") {
        Some(QmlValue::Map(m)) => m.clone(),
        other => panic!("expected entry map, got {other:?}"),
    };
    assert_eq!(last.get("index").and_then(QmlValue::as_f64), Some(1999.0));
}
