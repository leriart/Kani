use kani_conformance::corpus::{CorpusRoot, kani_root, locate_kabuto_root};
use kani_conformance::soak::SMALL_ENGINE_SOURCE;
use kani_conformance::startup::{check_file_determinism, check_str_determinism};
use kani_runtime::{Runtime, RuntimeConfig, Screen};
use qml_runtime::QmlValue;

#[test]
fn in_memory_parse_and_load_are_deterministic_by_iteration_count() {
    let report = check_str_determinism(SMALL_ENGINE_SOURCE, 80).unwrap();
    assert_eq!(report.iterations, 80);
    assert!(report.parse_stable, "{report:?}");
    assert!(report.load_stable, "{report:?}");
    assert_eq!(report.sample.root_type, "Item");
    assert_eq!(report.sample.object_count, 3);
    assert_eq!(report.sample.errors, 0);
    assert_eq!(report.sample.diagnostics, 0);
}

#[test]
fn real_kani_and_kabuto_files_parse_and_load_deterministically() {
    let kani = kani_root();
    let mut checked = 0usize;
    for relative in [
        "tests/fixtures/Good.qml",
        "tests/fixtures/animationframe.qml",
    ] {
        let path = kani.join(relative);
        if !path.is_file() {
            continue;
        }
        let report = check_file_determinism(&path, 15).unwrap();
        assert!(report.parse_stable, "{relative}: {report:?}");
        assert!(report.load_stable, "{relative}: {report:?}");
        checked += 1;
    }
    if let CorpusRoot::Found(root) = locate_kabuto_root() {
        for relative in ["theme/ShellLayout.qml", "theme/SpectrumFeed.qml"] {
            let path = root.join(relative);
            if !path.is_file() {
                continue;
            }
            let report = check_file_determinism(&path, 5).unwrap();
            assert!(report.parse_stable, "{relative}: {report:?}");
            assert!(report.load_stable, "{relative}: {report:?}");
            assert!(report.sample.object_count > 0);
            checked += 1;
        }
    }
    if checked == 0 {
        eprintln!("skipping real corpus determinism: no fixtures present");
    } else {
        assert!(checked >= 1);
    }
}

#[test]
fn async_loader_flag_loads_synchronously_without_leaking() {
    // `Loader.asynchronous` is registered as metadata in kani-runtime and the
    // headless qml-runtime Loader build is synchronous (there is no
    // time-slicing API on this branch). Verify the flag is accepted and the
    // item is ready after load/flush, with bounded reload cycles.
    let source = r#"
        import QtQuick
        Item {
            id: root
            property int ready
            Loader {
                id: loader
                asynchronous: true
                active: true
                sourceComponent: Component {
                    Item {
                        property int marker: 5
                        Component.onCompleted: root.ready += 1
                    }
                }
            }
            function itemMarker() { return loader.item.marker }
        }
    "#;
    let config = RuntimeConfig::isolated().with_screens(vec![Screen::new(
        "DP-1", 1920, 1080, 1.0, true,
    )]);
    let mut runtime = Runtime::with_config(config);
    let base_objects = runtime.engine().object_ids().len();
    let mut loaded_baseline = None;
    for iteration in 0..40 {
        let root = runtime.load_str(source).unwrap();
        runtime.engine_mut().flush();
        assert_eq!(
            runtime.engine().get_property(root, "ready").unwrap(),
            QmlValue::Number(1.0),
            "iteration {iteration}"
        );
        assert_eq!(
            runtime
                .engine_mut()
                .invoke(root, "itemMarker", Vec::new())
                .unwrap(),
            QmlValue::Number(5.0),
            "iteration {iteration}"
        );
        let loader = runtime
            .engine()
            .object_ids()
            .into_iter()
            .find(|id| {
                runtime
                    .engine()
                    .object(*id)
                    .and_then(|object| object.id_name.as_deref())
                    == Some("loader")
            })
            .expect("loader id");
        assert_eq!(
            runtime
                .engine()
                .get_property(loader, "asynchronous")
                .unwrap(),
            QmlValue::Bool(true)
        );
        let count = runtime.engine().object_ids().len();
        match loaded_baseline {
            None => loaded_baseline = Some(count),
            Some(expected) => assert_eq!(count, expected, "iteration {iteration}"),
        }
        assert!(runtime.engine_mut().destroy_object(root));
        assert_eq!(runtime.engine().object_ids().len(), base_objects);
    }
}
