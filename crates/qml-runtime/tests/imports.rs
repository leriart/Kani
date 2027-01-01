use std::path::PathBuf;

use qml_runtime::{Engine, QmlValue};

fn fixture(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/imports")
        .join(path)
}

#[test]
fn resolves_directory_script_root_and_singleton_imports() {
    let mut engine = Engine::new();
    let root = engine.load_file(fixture("main.qml")).unwrap();

    assert_eq!(engine.get_property(root, "fromUtil").unwrap(), QmlValue::Number(7.0));
    assert_eq!(engine.get_property(root, "sum").unwrap(), QmlValue::Number(7.0));
    assert_eq!(engine.get_property(root, "thingValue").unwrap(), QmlValue::Number(42.0));
    // The singleton is shared between every import site and used as an identifier.
    assert_eq!(engine.get_property(root, "bumped").unwrap(), QmlValue::Number(1.0));
    assert_eq!(engine.get_property(root, "shared").unwrap(), QmlValue::Number(42.0));
    assert_eq!(engine.get_property(root, "other").unwrap(), QmlValue::Number(42.0));
    assert!(engine.diagnostics().is_empty(), "{:?}", engine.diagnostics());
}

#[test]
fn resolves_qualified_directory_component_imports() {
    let mut engine = Engine::new();
    let root = engine.load_file(fixture("qualified.qml")).unwrap();
    assert_eq!(engine.get_property(root, "thingValue").unwrap(), QmlValue::Number(42.0));
}

#[test]
fn load_str_uses_explicit_shell_root_for_root_imports() {
    let mut engine = Engine::new();
    engine.set_shell_root(fixture(""));
    let root = engine
        .load_str(
            r#"
            import "root:lib"
            import "root:/scripts/util.js" as Util
            QtObject {
                property int answer: Util.answer()
                Thing { id: thing }
                property int value: thing.value
            }
            "#,
        )
        .unwrap();
    assert_eq!(engine.get_property(root, "answer").unwrap(), QmlValue::Number(7.0));
    assert_eq!(engine.get_property(root, "value").unwrap(), QmlValue::Number(42.0));
}

#[test]
fn pragma_library_modules_share_state_across_importers() {
    let mut engine = Engine::new();
    engine.set_shell_root(fixture(""));
    let root = engine.load_file(fixture("library_shared.qml")).unwrap();
    assert_eq!(engine.get_property(root, "total").unwrap(), QmlValue::Number(6.0));
    assert!(engine.diagnostics().is_empty(), "{:?}", engine.diagnostics());
}
