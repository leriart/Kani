// SPDX-License-Identifier: AGPL-3.0-only
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use qml_runtime::{Engine, EngineConfig, ObjectId, QmlValue};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let base = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!(
            "qml-async-test-{}-{}-{}",
            std::process::id(),
            tag,
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &PathBuf {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn async_engine(budget: usize) -> Engine {
    Engine::with_config(EngineConfig {
        async_budget: budget,
        ..EngineConfig::default()
    })
}

fn find_id(engine: &Engine, name: &str) -> ObjectId {
    engine
        .object_ids()
        .into_iter()
        .find(|id| {
            engine
                .object(*id)
                .and_then(|obj| obj.id_name.as_deref())
                == Some(name)
        })
        .unwrap_or_else(|| panic!("id {name} not found"))
}

fn status(engine: &Engine, loader: ObjectId) -> f64 {
    engine
        .get_property(loader, "status")
        .unwrap()
        .as_f64()
        .unwrap()
}

fn progress(engine: &Engine, loader: ObjectId) -> f64 {
    engine
        .get_property(loader, "progress")
        .unwrap()
        .as_f64()
        .unwrap()
}

fn item(engine: &Engine, loader: ObjectId) -> Option<ObjectId> {
    engine.get_property(loader, "item").unwrap().as_object()
}

fn large_component_qml(loader_extra: &str) -> String {
    format!(
        r#"
        import QtQuick
        QtObject {{
            id: root
            property bool enabled: true
            Loader {{
                id: loader
                active: root.enabled
                asynchronous: true
                {loader_extra}
                sourceComponent: Component {{
                    Item {{
                        property int rootValue: 1
                        Item {{ property int idx: 0 }}
                        Item {{ property int idx: 1 }}
                        Item {{ property int idx: 2 }}
                        Item {{ property int idx: 3 }}
                        Item {{ property int idx: 4 }}
                        Item {{ property int idx: 5 }}
                    }}
                }}
            }}
            function reloadLoader() {{ loader.reload(); }}
        }}
        "#
    )
}

#[test]
fn asynchronous_loader_advances_across_flushes_and_ticks() {
    let mut engine = async_engine(1);
    let root = engine
        .load_str(
            r#"
            import QtQuick
            QtObject {
                id: root
                Loader {
                    id: loader
                    asynchronous: true
                    sourceComponent: Component {
                        Item {
                            property int rootValue: 1
                            Item { property int idx: 0 }
                            Item { property int idx: 1 }
                            Item { property int idx: 2 }
                            Item { property int idx: 3 }
                            Item { property int idx: 4 }
                        }
                    }
                }
            }
            "#,
        )
        .unwrap();
    let _ = root;
    let loader = find_id(&engine, "loader");

    // One unit (compile) was processed by load_str's flush.
    assert_eq!(status(&engine, loader), 2.0);
    assert!(item(&engine, loader).is_none());
    let first_progress = progress(&engine, loader);
    assert!(first_progress > 0.0 && first_progress < 1.0, "{first_progress}");

    // One more unit creates the root Item, still Loading with no finished item.
    engine.flush();
    assert_eq!(status(&engine, loader), 2.0);
    assert!(item(&engine, loader).is_none());
    let second_progress = progress(&engine, loader);
    assert!(second_progress > first_progress, "{second_progress} <= {first_progress}");

    // A tick also advances the budget and reports intermediate progress.
    engine.tick(16.0);
    assert_eq!(status(&engine, loader), 2.0);
    let third_progress = progress(&engine, loader);
    assert!(third_progress > second_progress, "{third_progress} <= {second_progress}");

    let mut saw_loading = true;
    for _ in 0..100 {
        if status(&engine, loader) == 1.0 {
            break;
        }
        engine.flush();
        if status(&engine, loader) == 2.0 {
            saw_loading = true;
        }
    }
    assert!(saw_loading);
    assert_eq!(status(&engine, loader), 1.0);
    assert_eq!(progress(&engine, loader), 1.0);
    let created = item(&engine, loader).expect("loader item ready");
    assert_eq!(engine.get_property(created, "rootValue").unwrap(), QmlValue::Number(1.0));
    let children = engine.children(created);
    assert_eq!(children.len(), 5);
    for (index, child) in children.iter().enumerate() {
        assert_eq!(
            engine.get_property(*child, "idx").unwrap(),
            QmlValue::Number(index as f64)
        );
    }
}

#[test]
fn many_asynchronous_loaders_complete_gradually() {
    let mut engine = async_engine(2);
    let mut source = String::from("import QtQuick\nQtObject {\n");
    for _ in 0..10 {
        source.push_str(
            r#"Loader {
                asynchronous: true
                sourceComponent: Component { QtObject { property int ready: 1 } }
            }
            "#,
        );
    }
    source.push_str("}\n");
    engine.load_str(&source).unwrap();
    let mut loader_ids: Vec<ObjectId> = engine
        .object_ids()
        .into_iter()
        .filter(|id| engine.type_name(*id) == Some("Loader"))
        .collect();
    loader_ids.sort();
    assert_eq!(loader_ids.len(), 10);

    let count_status = |engine: &Engine, wanted: f64| {
        loader_ids
            .iter()
            .filter(|id| status(engine, **id) == wanted)
            .count()
    };
    let ready_initial = count_status(&engine, 1.0);
    assert!(ready_initial >= 1, "at least one loader should finish in initial flush");
    assert!(ready_initial < 10, "not all loaders should finish synchronously: {ready_initial}");
    let loading_initial = count_status(&engine, 2.0);
    assert!(loading_initial > 0);

    let mut previous_ready = ready_initial;
    let mut observed_intermediate = ready_initial < 10;
    for _ in 0..100 {
        let ready = count_status(&engine, 1.0);
        if ready == 10 {
            break;
        }
        engine.flush();
        let ready_now = count_status(&engine, 1.0);
        assert!(ready_now >= previous_ready);
        if ready_now > 0 && ready_now < 10 {
            observed_intermediate = true;
        }
        previous_ready = ready_now;
    }
    assert!(observed_intermediate);
    assert_eq!(count_status(&engine, 1.0), 10);
    assert_eq!(count_status(&engine, 2.0), 0);
    for loader in loader_ids {
        assert!(item(&engine, loader).is_some());
    }
}

#[test]
fn asynchronous_loader_reports_missing_source_error() {
    let mut engine = async_engine(8);
    engine
        .load_str(
            r#"
            import QtQuick
            QtObject {
                Loader {
                    id: loader
                    asynchronous: true
                    source: "definitely-missing-file.qml"
                }
            }
            "#,
        )
        .unwrap();
    let loader = find_id(&engine, "loader");
    assert_eq!(status(&engine, loader), 3.0);
    assert!(item(&engine, loader).is_none());
    assert_eq!(progress(&engine, loader), 0.0);
    assert!(!engine.diagnostics().is_empty());
}

#[test]
fn asynchronous_loader_reports_syntax_error_from_file() {
    let tmp = TempDir::new("syntax");
    let bad = tmp.path().join("bad.qml");
    fs::write(&bad, "QtObject { property int x: ").unwrap();
    let mut engine = async_engine(8);
    let source = format!(
        r#"
        import QtQuick
        QtObject {{
            Loader {{
                id: loader
                asynchronous: true
                source: "{}"
            }}
        }}
        "#,
        bad.display()
    );
    engine.load_str(&source).unwrap();
    let loader = find_id(&engine, "loader");
    assert_eq!(status(&engine, loader), 3.0);
    assert!(item(&engine, loader).is_none());
    assert_eq!(progress(&engine, loader), 0.0);
    let diagnostics = engine.diagnostics();
    assert!(
        diagnostics.iter().any(|d| d.message.contains("Loader failed to load")),
        "{diagnostics:?}"
    );
}

#[test]
fn asynchronous_loader_reports_instantiation_error_and_cleans_partial_tree() {
    let mut engine = async_engine(1);
    let root = engine
        .load_str(
            r#"
            import QtQuick
            QtObject {
                Loader {
                    id: loader
                    asynchronous: true
                    sourceComponent: Component {
                        Item {
                            property int ok: 1
                            Item { property int child: 1 }
                            NoSuchTypeForAsync {}
                        }
                    }
                }
            }
            "#,
        )
        .unwrap();
    let loader = find_id(&engine, "loader");
    for _ in 0..20 {
        if status(&engine, loader) == 3.0 {
            break;
        }
        engine.flush();
    }
    assert_eq!(status(&engine, loader), 3.0);
    assert!(item(&engine, loader).is_none());
    assert_eq!(progress(&engine, loader), 0.0);
    assert!(engine
        .diagnostics()
        .iter()
        .any(|d| d.message.contains("NoSuchTypeForAsync")));
    // No partially built Item nodes leaked under the loader.
    let stray_items = engine
        .object_ids()
        .into_iter()
        .filter(|id| engine.type_name(*id) == Some("Item"))
        .count();
    assert_eq!(stray_items, 0);
    assert!(engine.object_ids().contains(&root));
    assert!(engine.object_ids().contains(&loader));
    assert!(engine.object_ids().iter().all(|id| !engine
        .object(*id)
        .map(|obj| obj.destroyed)
        .unwrap_or(false)));
}

#[test]
fn asynchronous_loader_cancel_unload_and_reload_destroy_partial_tree() {
    let mut engine = async_engine(1);
    let source = large_component_qml("");
    let root = engine.load_str(&source).unwrap();
    let loader = find_id(&engine, "loader");
    // load_str consumed the compile unit only; the tree is not built yet.
    assert_eq!(status(&engine, loader), 2.0);
    let baseline_objects = engine.object_ids().len();
    // Build root + several children, still Loading.
    for _ in 0..4 {
        engine.flush();
    }
    assert_eq!(status(&engine, loader), 2.0);
    assert!(item(&engine, loader).is_none());
    assert!(engine.object_ids().len() > baseline_objects);

    // Unload cancels the job and destroys partial objects.
    engine.set_property(root, "enabled", false).unwrap();
    engine.flush();
    assert_eq!(status(&engine, loader), 0.0);
    assert!(item(&engine, loader).is_none());
    assert_eq!(progress(&engine, loader), 0.0);
    assert_eq!(engine.object_ids().len(), baseline_objects);

    // Re-activate: a fresh job loads incrementally to completion.
    engine.set_property(root, "enabled", true).unwrap();
    engine.flush();
    assert_eq!(status(&engine, loader), 2.0);
    for _ in 0..100 {
        if status(&engine, loader) == 1.0 {
            break;
        }
        engine.flush();
    }
    assert_eq!(status(&engine, loader), 1.0);
    let first_item = item(&engine, loader).expect("ready after reactivation");
    assert_eq!(engine.children(first_item).len(), 6);

    // Reload restarts the job (async again) and replaces the item at the end.
    engine.invoke(root, "reloadLoader", vec![]).unwrap();
    engine.flush();
    assert_eq!(status(&engine, loader), 2.0);
    assert!(item(&engine, loader).is_none());
    for _ in 0..100 {
        if status(&engine, loader) == 1.0 {
            break;
        }
        engine.flush();
    }
    assert_eq!(status(&engine, loader), 1.0);
    let second_item = item(&engine, loader).expect("ready after reload");
    assert_ne!(second_item, first_item);
    assert!(!engine.object_ids().contains(&first_item));
}

#[test]
fn lazy_loader_active_async_loading_flag_and_sync_default_unchanged() {
    let mut engine = async_engine(1);
    let root = engine
        .load_str(
            r#"
            import QtQuick
            QtObject {
                LazyLoader {
                    id: lazy
                    active: true
                    activeAsync: true
                    sourceComponent: Component {
                        QtObject {
                            property int a: 1
                            property int b: 2
                        }
                    }
                }
                LazyLoader {
                    id: syncLazy
                    active: true
                    sourceComponent: Component { QtObject { property int v: 9 } }
                }
            }
            "#,
        )
        .unwrap();
    let _ = root;
    let lazy = find_id(&engine, "lazy");
    let sync_lazy = find_id(&engine, "syncLazy");
    // Default LazyLoader without activeAsync/asynchronous stays synchronous.
    assert_eq!(status(&engine, sync_lazy), 1.0);
    assert!(item(&engine, sync_lazy).is_some());
    assert_eq!(
        engine.get_property(sync_lazy, "loading").unwrap(),
        QmlValue::Bool(false)
    );
    assert_eq!(
        engine.get_property(lazy, "loading").unwrap(),
        QmlValue::Bool(true)
    );
    assert_eq!(status(&engine, lazy), 2.0);
    for _ in 0..50 {
        if status(&engine, lazy) == 1.0 {
            break;
        }
        engine.flush();
    }
    assert_eq!(status(&engine, lazy), 1.0);
    assert_eq!(
        engine.get_property(lazy, "loading").unwrap(),
        QmlValue::Bool(false)
    );
    let created = item(&engine, lazy).expect("lazy item ready");
    assert_eq!(engine.get_property(created, "b").unwrap(), QmlValue::Number(2.0));
}


#[test]
fn asynchronous_loader_loads_file_source_incrementally() {
    let tmp = TempDir::new("file-source");
    let file = tmp.path().join("Widget.qml");
    fs::write(
        &file,
        r#"
        import QtQuick
        Item {
            property int value: 42
            Item { property int childValue: 1 }
            Item { property int childValue: 2 }
        }
        "#,
    )
    .unwrap();
    let mut engine = async_engine(1);
    let source = format!(
        r#"
        import QtQuick
        QtObject {{
            Loader {{
                id: loader
                asynchronous: true
                source: "{}"
            }}
        }}
        "#,
        file.display()
    );
    engine.load_str(&source).unwrap();
    let loader = find_id(&engine, "loader");
    assert_eq!(status(&engine, loader), 2.0);
    assert!(item(&engine, loader).is_none());
    let mut saw_partial = progress(&engine, loader) < 1.0;
    for _ in 0..100 {
        if status(&engine, loader) == 1.0 {
            break;
        }
        engine.flush();
        if status(&engine, loader) == 2.0 {
            saw_partial = true;
        }
    }
    assert!(saw_partial);
    assert_eq!(status(&engine, loader), 1.0);
    let created = item(&engine, loader).expect("file loader item ready");
    assert_eq!(engine.get_property(created, "value").unwrap(), QmlValue::Number(42.0));
    assert_eq!(engine.children(created).len(), 2);
}

#[test]
fn async_budget_zero_pauses_loading_until_raised() {
    let mut engine = Engine::with_config(EngineConfig {
        async_budget: 0,
        ..EngineConfig::default()
    });
    engine
        .load_str(
            r#"
            import QtQuick
            QtObject {
                Loader {
                    id: loader
                    asynchronous: true
                    sourceComponent: Component { QtObject { property int v: 1 } }
                }
            }
            "#,
        )
        .unwrap();
    let loader = find_id(&engine, "loader");
    assert_eq!(status(&engine, loader), 2.0);
    assert_eq!(progress(&engine, loader), 0.0);
    for _ in 0..10 {
        engine.flush();
        engine.tick(16.0);
    }
    assert_eq!(status(&engine, loader), 2.0);
    assert!(item(&engine, loader).is_none());
    engine.set_async_budget(2);
    engine.flush();
    assert_eq!(status(&engine, loader), 1.0);
    assert!(item(&engine, loader).is_some());
}
