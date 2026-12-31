use qml_runtime::{Engine, LoadError, QmlValue, Severity};

#[test]
fn strict_load_reports_clear_errors_and_rolls_back() {
    let mut engine = Engine::new();

    let error = engine
        .load_str("import QtQuick\nRectangle { property int x: 1 }")
        .unwrap_err();
    assert!(matches!(error, LoadError::UnknownType { .. }));
    assert_eq!(error.line(), Some(2));
    assert!(error.to_string().contains("Rectangle") || error.to_string().contains("unknown QML type"));

    let error = engine
        .load_str("QtObject { nope: 1 }")
        .unwrap_err();
    assert!(matches!(
        error,
        LoadError::UnknownProperty { ref property, .. } if property == "nope"
    ));
    assert!(error.message().contains("nope"));

    let error = engine
        .load_str("QtObject { id: root\n id: root }")
        .unwrap_err();
    assert!(matches!(error, LoadError::DuplicateId { ref id, .. } if id == "root"));

    let error = engine
        .load_str("QtObject { property int a: 1\n property int a: 2 }")
        .unwrap_err();
    assert!(matches!(error, LoadError::DuplicateProperty { ref property, .. } if property == "a"));

    let error = engine
        .load_str("QtObject { property int a: 1")
        .unwrap_err();
    assert!(matches!(error, LoadError::Syntax { .. }));
    assert_eq!(error.line(), Some(1));

    // Failed loads leave the engine rooted elsewhere and fully usable.
    assert!(engine.root().is_none());
    assert!(engine.object_ids().is_empty());
    let root = engine
        .load_str("QtObject { property int ok: 4 }")
        .unwrap();
    assert_eq!(engine.get_property(root, "ok").unwrap(), QmlValue::Number(4.0));
}

#[test]
fn lenient_load_maps_unknown_types_and_properties_to_generic_objects() {
    let mut engine = Engine::new_lenient();
    let root = engine
        .load_str(
            r#"
            import Quickshell
            Item {
                id: root
                property int base: 3
                FileView {
                    id: watcher
                    path: "/tmp/example.json"
                    watchChanges: true
                    onFileChanged: root.base += 1
                }
                property int derived: watcher.watchChanges ? root.base : 0
            }
            "#,
        )
        .unwrap();

    assert_eq!(engine.get_property(root, "derived").unwrap(), QmlValue::Number(3.0));
    let watcher = {
        let mut found = None;
        for id in engine.object_ids() {
            if engine.type_name(id) == Some("FileView") {
                found = Some(id);
            }
        }
        found.expect("FileView child instantiated as generic object")
    };
    assert_eq!(
        engine.get_property(watcher, "path").unwrap(),
        QmlValue::String("/tmp/example.json".to_string())
    );
    assert_eq!(engine.get_property(watcher, "watchChanges").unwrap(), QmlValue::Bool(true));
    assert!(engine
        .diagnostics()
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Warning
            && diagnostic.message.contains("unknown QML type 'FileView'")));

    engine.emit_signal(watcher, "fileChanged", vec![]).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "base").unwrap(), QmlValue::Number(4.0));
    assert_eq!(engine.get_property(root, "derived").unwrap(), QmlValue::Number(4.0));
}

#[test]
fn ids_functions_and_type_coercion() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                property int base: 4
                property real factor: 1.5
                property int scaled: root.base * root.factor
                property string text: "v=" + scaled
                property list<int> values: [1, 2, 3]
                property bool truthy: values.length === 3
                QtObject {
                    id: child
                    property int childValue: root.base + 1
                }
                function clamp(v) {
                    if (v < 0) return 0;
                    if (v > 10) return 10;
                    return v;
                }
                function describe(v) {
                    const clamped = clamp(v);
                    return root.text + ":" + clamped;
                }
            }
            "#,
        )
        .unwrap();

    assert_eq!(engine.get_property(root, "scaled").unwrap(), QmlValue::Number(6.0));
    assert_eq!(
        engine.get_property(root, "text").unwrap(),
        QmlValue::String("v=6".to_string())
    );
    assert_eq!(engine.get_property(root, "truthy").unwrap(), QmlValue::Bool(true));
    let child = engine
        .object_ids()
        .into_iter()
        .find(|id| *id != root)
        .unwrap();
    assert_eq!(engine.parent(child), Some(root));
    assert_eq!(engine.get_property(child, "childValue").unwrap(), QmlValue::Number(5.0));

    engine.set_property(root, "base", 10).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "scaled").unwrap(), QmlValue::Number(15.0));
    assert_eq!(
        engine.get_property(root, "text").unwrap(),
        QmlValue::String("v=15".to_string())
    );
    assert_eq!(engine.get_property(child, "childValue").unwrap(), QmlValue::Number(11.0));

    let described = engine
        .invoke(root, "describe", vec![QmlValue::Number(20.0)])
        .unwrap();
    assert_eq!(
        described,
        QmlValue::String("v=15:10".to_string())
    );
    assert_eq!(
        engine.invoke(root, "clamp", vec![QmlValue::Number(-3.0)]).unwrap(),
        QmlValue::Number(0.0)
    );
}

#[test]
fn minijs_covers_common_operators_and_builtins() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                property string s: "  AbC  "
                property string trimmed: s.trim().toLowerCase()
                property bool has: trimmed.indexOf("bc") === 1
                property int arithmetic: (2 + 3) * 4 - 10 / 2
                property int rounded: Math.round(2.6)
                property int parsed: Number("12") + parseInt("3")
                property string joined: ["a", "b", "c"].join("-")
                property int ceiling: Math.max(1, 7, 3)
            }
            "#,
        )
        .unwrap();
    assert_eq!(
        engine.get_property(root, "trimmed").unwrap(),
        QmlValue::String("abc".to_string())
    );
    assert_eq!(engine.get_property(root, "has").unwrap(), QmlValue::Bool(true));
    assert_eq!(engine.get_property(root, "arithmetic").unwrap(), QmlValue::Number(15.0));
    assert_eq!(engine.get_property(root, "rounded").unwrap(), QmlValue::Number(3.0));
    assert_eq!(engine.get_property(root, "parsed").unwrap(), QmlValue::Number(15.0));
    assert_eq!(
        engine.get_property(root, "joined").unwrap(),
        QmlValue::String("a-b-c".to_string())
    );
    assert_eq!(engine.get_property(root, "ceiling").unwrap(), QmlValue::Number(7.0));
}
