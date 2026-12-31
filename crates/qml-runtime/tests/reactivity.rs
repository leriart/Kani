use qml_runtime::{Engine, QmlValue, Severity};

#[test]
fn bindings_evaluate_and_propagate_changes() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            import QtQuick
            QtObject {
                id: root
                property int a: 2
                property int b: a * 3
                property int c: b + a
                property bool big: c > 10
                readonly property string label: big ? "big" : "small"
            }
            "#,
        )
        .unwrap();

    assert_eq!(engine.get_property(root, "b").unwrap(), QmlValue::Number(6.0));
    assert_eq!(engine.get_property(root, "c").unwrap(), QmlValue::Number(8.0));
    assert_eq!(engine.get_property(root, "big").unwrap(), QmlValue::Bool(false));
    assert_eq!(
        engine.get_property(root, "label").unwrap(),
        QmlValue::String("small".to_string())
    );

    // Reverse dependency graph is populated and deduplicated.
    let deps_b = engine.dependencies_of(root, "b");
    assert_eq!(deps_b, vec![(root, "a".to_string())]);
    let deps_c = engine.dependencies_of(root, "c");
    assert_eq!(
        deps_c,
        vec![(root, "b".to_string()), (root, "a".to_string())]
    );

    // Setting a property marks dependents dirty; values update on flush.
    engine.set_property(root, "a", 5).unwrap();
    assert_eq!(engine.get_property(root, "b").unwrap(), QmlValue::Number(6.0));
    engine.flush();
    assert_eq!(engine.get_property(root, "b").unwrap(), QmlValue::Number(15.0));
    assert_eq!(engine.get_property(root, "c").unwrap(), QmlValue::Number(20.0));
    assert_eq!(engine.get_property(root, "big").unwrap(), QmlValue::Bool(true));
    assert_eq!(
        engine.get_property(root, "label").unwrap(),
        QmlValue::String("big".to_string())
    );
    assert!(engine.diagnostics().is_empty(), "{:?}", engine.diagnostics());
}

#[test]
fn duplicate_reads_are_deduplicated_in_dependency_list() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                property int a: 3
                property int sum: a + a + a
            }
            "#,
        )
        .unwrap();
    assert_eq!(engine.dependencies_of(root, "sum"), vec![(root, "a".to_string())]);
    engine.set_property(root, "a", 4).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "sum").unwrap(), QmlValue::Number(12.0));
}

#[test]
fn forward_dependency_order_converges() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                property int a: b + 1
                property int b: c * 2
                property int c: 2
            }
            "#,
        )
        .unwrap();
    assert_eq!(engine.get_property(root, "a").unwrap(), QmlValue::Number(5.0));
    assert_eq!(engine.get_property(root, "b").unwrap(), QmlValue::Number(4.0));

    engine.set_property(root, "c", 5).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "b").unwrap(), QmlValue::Number(10.0));
    assert_eq!(engine.get_property(root, "a").unwrap(), QmlValue::Number(11.0));
}

#[test]
fn assigning_property_breaks_binding() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                property int a: 2
                property int b: a * 3
                property int c: b + a
            }
            "#,
        )
        .unwrap();
    assert_eq!(engine.get_property(root, "b").unwrap(), QmlValue::Number(6.0));
    engine.set_property(root, "b", 100).unwrap();
    engine.flush();
    assert!(engine.binding_info(root, "b").is_none());
    assert_eq!(engine.get_property(root, "c").unwrap(), QmlValue::Number(102.0));

    engine.set_property(root, "a", 1).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "b").unwrap(), QmlValue::Number(100.0));
    assert_eq!(engine.get_property(root, "c").unwrap(), QmlValue::Number(101.0));
}

#[test]
fn detects_mutual_and_self_cycles_without_hanging() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                property int a: b
                property int b: a
                property int selfRef: selfRef + 1
            }
            "#,
        )
        .unwrap();

    let cycles: Vec<_> = engine
        .diagnostics()
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .filter(|diagnostic| diagnostic.message.contains("cycle"))
        .collect();
    assert_eq!(cycles.len(), 2, "{:?}", engine.diagnostics());
    assert!(engine.binding_error(root, "b").is_some());
    assert!(engine.binding_error(root, "selfRef").is_some());

    // Engine remains usable after handling the errors.
    engine
        .set_property(root, "selfRef", 9)
        .unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "selfRef").unwrap(), QmlValue::Number(9.0));
}

#[test]
fn block_binding_supports_locals_and_return() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                property int width: 7
                readonly property int doubled: {
                    const base = width + 1;
                    return base * 2;
                }
            }
            "#,
        )
        .unwrap();
    assert_eq!(engine.get_property(root, "doubled").unwrap(), QmlValue::Number(16.0));
    engine.set_property(root, "width", 10).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "doubled").unwrap(), QmlValue::Number(22.0));
}

#[test]
fn handlers_on_property_changes_and_component_completed() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                property int count: 0
                property int doubled: 0
                property bool ready: false
                onCountChanged: root.doubled = root.count * 2
                Component.onCompleted: {
                    root.count = 5;
                    root.ready = true;
                }
            }
            "#,
        )
        .unwrap();

    assert_eq!(engine.get_property(root, "count").unwrap(), QmlValue::Number(5.0));
    assert_eq!(engine.get_property(root, "doubled").unwrap(), QmlValue::Number(10.0));
    assert_eq!(engine.get_property(root, "ready").unwrap(), QmlValue::Bool(true));

    engine.set_property(root, "count", 8).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "doubled").unwrap(), QmlValue::Number(16.0));
}

#[test]
fn declarative_binding_element_tracks_value_and_when() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                property int source: 2
                property int target: 0
                property int gated: 0
                property bool enabled: true
                Binding {
                    target: root
                    property: "target"
                    value: root.source * 5
                }
                Binding {
                    target: root
                    property: "gated"
                    value: root.source * 10
                    when: root.enabled
                }
            }
            "#,
        )
        .unwrap();

    assert_eq!(engine.get_property(root, "target").unwrap(), QmlValue::Number(10.0));
    assert_eq!(engine.get_property(root, "gated").unwrap(), QmlValue::Number(20.0));

    engine.set_property(root, "source", 3).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "target").unwrap(), QmlValue::Number(15.0));
    assert_eq!(engine.get_property(root, "gated").unwrap(), QmlValue::Number(30.0));

    engine.set_property(root, "enabled", false).unwrap();
    engine.flush();
    engine.set_property(root, "source", 4).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "target").unwrap(), QmlValue::Number(20.0));
    assert_eq!(engine.get_property(root, "gated").unwrap(), QmlValue::Number(30.0));

    engine.set_property(root, "enabled", true).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "gated").unwrap(), QmlValue::Number(40.0));
}

#[test]
fn declared_signals_and_handler_parameters() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                signal pinged(int value)
                property int last: 0
                onPinged: root.last = value * 2
                function fire(v) {
                    pinged(v);
                }
            }
            "#,
        )
        .unwrap();

    engine.invoke(root, "fire", vec![QmlValue::Number(6.0)]).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "last").unwrap(), QmlValue::Number(12.0));

    engine
        .emit_signal(root, "pinged", vec![QmlValue::Number(10.0)])
        .unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "last").unwrap(), QmlValue::Number(20.0));
}
