use std::path::PathBuf;

use kani_conformance::corpus::{locate_kabuto_root, kani_root};
use kani_conformance::smoke::{
    diagnostic_messages, load_lenient_file, load_lenient_str, summarize,
};
use kani_conformance::CorpusRoot;
use qml_runtime::QmlValue;

fn kabuto_file(relative: &str) -> Option<PathBuf> {
    match locate_kabuto_root() {
        CorpusRoot::Found(root) => {
            let path = root.join(relative);
            path.is_file().then_some(path)
        }
        CorpusRoot::Missing(path) => {
            eprintln!(
                "skipping {relative}: kabuto-shell not found at {} (set QML_SYNTAX_KABUTO_ROOT to enable)",
                path.display()
            );
            None
        }
    }
}

#[test]
fn smoke_loads_real_kani_good_fixture_leniently() {
    let path = kani_root().join("tests/fixtures/Good.qml");
    if !path.is_file() {
        eprintln!("skipping: {} not found", path.display());
        return;
    }
    let (engine, root) = load_lenient_file(&path).expect("Good.qml loads leniently");
    let summary = summarize(&engine, root);
    assert_eq!(summary.root_type, "Item");
    assert_eq!(summary.object_count, 1);
    assert_eq!(summary.errors, 0, "{:?}", diagnostic_messages(&engine));
}

#[test]
fn smoke_loads_real_kani_animation_bindings_and_ticks() {
    let path = kani_root().join("tests/fixtures/animationframe.qml");
    if !path.is_file() {
        eprintln!("skipping: {} not found", path.display());
        return;
    }
    let (mut engine, root) = load_lenient_file(&path).expect("animationframe.qml loads leniently");
    let summary = summarize(&engine, root);
    assert_eq!(summary.root_type, "ShellRoot");
    assert!(summary.diagnostics > 0, "missing Quickshell services are expected");
    assert_eq!(
        engine.get_property(root, "frames").unwrap(),
        QmlValue::Number(0.0)
    );
    engine.tick(100.0);
    let value = engine
        .get_property(root, "value")
        .expect("value binding")
        .as_f64()
        .expect("numeric value");
    assert!(value > 0.0, "NumberAnimation should advance, got {value}");
    assert!(engine.object_ids().iter().any(|id| {
        engine.type_name(*id) == Some("NumberAnimation")
    }));
}

#[test]
fn smoke_loads_real_kabuto_shell_layout_functions_and_bindings() {
    let Some(path) = kabuto_file("theme/ShellLayout.qml") else {
        return;
    };
    let (mut engine, root) = load_lenient_file(&path).expect("ShellLayout.qml loads leniently");
    let summary = summarize(&engine, root);
    assert_eq!(summary.root_type, "Item");
    assert!(summary.diagnostics > 0, "Quickshell.Io is outside the headless subset");
    assert!(summary.object_count >= 1);

    assert_eq!(
        engine.get_property(root, "barPosition").unwrap(),
        QmlValue::String("top".to_string())
    );
    assert_eq!(
        engine.get_property(root, "effectiveBarPosition").unwrap(),
        QmlValue::String("top".to_string())
    );
    engine.set_property(root, "barPosition", "bottom").unwrap();
    engine.flush();
    assert_eq!(
        engine.get_property(root, "effectiveBarPosition").unwrap(),
        QmlValue::String("bottom".to_string())
    );
    assert!(engine.binding_info(root, "effectiveBarPosition").is_some());

    assert_eq!(
        engine
            .invoke(root, "validEdge", vec![QmlValue::String("left".to_string())])
            .unwrap(),
        QmlValue::Bool(true)
    );
    assert_eq!(
        engine
            .invoke(root, "validEdge", vec![QmlValue::String("middle".to_string())])
            .unwrap(),
        QmlValue::Bool(false)
    );
    assert_eq!(
        engine
            .invoke(
                root,
                "normalizeScreenName",
                vec![QmlValue::String("  DP-1  ".to_string())],
            )
            .unwrap(),
        QmlValue::String("dp-1".to_string())
    );
}

#[test]
fn smoke_loads_real_kabuto_spectrum_feed_leniently() {
    let Some(path) = kabuto_file("theme/SpectrumFeed.qml") else {
        return;
    };
    let (engine, root) = load_lenient_file(&path).expect("SpectrumFeed.qml loads leniently");
    let summary = summarize(&engine, root);
    assert_eq!(summary.root_type, "Item");
    assert_eq!(engine.get_property(root, "clients").unwrap(), QmlValue::Number(0.0));
    assert_eq!(
        engine.get_property(root, "retryDelay").unwrap(),
        QmlValue::Number(1000.0)
    );
    let diagnostics = diagnostic_messages(&engine);
    assert!(
        diagnostics.iter().any(|message| message.contains("Quickshell")),
        "expected lenient diagnostics about missing Quickshell types: {diagnostics:?}"
    );
    assert!(engine
        .object_ids()
        .iter()
        .any(|id| engine.type_name(*id) == Some("Timer")));
}

#[test]
fn smoke_lenient_source_tolerates_unknown_types_but_records_diagnostics() {
    let (engine, root) = load_lenient_str(
        r#"
        import Quickshell.Services.Notifications
        Item {
            property int computed: width > 0 ? 1 : 2
            ServiceThing { property string label: "x" }
        }
        "#,
    )
    .expect("lenient load never rejects unknown types");
    let summary = summarize(&engine, root);
    assert_eq!(summary.root_type, "Item");
    assert!(summary.object_count >= 2);
    assert!(summary.diagnostics > 0);
    assert!(diagnostic_messages(&engine)
        .iter()
        .any(|message| message.contains("ServiceThing")));
    assert_eq!(
        engine.get_property(root, "computed").unwrap(),
        QmlValue::Number(2.0)
    );
}
