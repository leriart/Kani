use std::cell::RefCell;
use std::rc::Rc;

use qml_runtime::{Engine, QmlValue};
use qml_syntax::PropertyKind;

#[test]
fn native_singleton_methods_keep_dependency_tracking() {
    let mut engine = Engine::new_lenient();
    let counter = engine.create_object("NativeCounter", None);
    engine
        .add_native_property(counter, "value", PropertyKind::Int, QmlValue::Number(0.0), false)
        .unwrap();
    engine.install_singleton("Counter", counter);
    let calls = Rc::new(RefCell::new(0usize));
    let calls_for_method = calls.clone();
    engine.register_native_method(counter, "bump", move |engine, object, args| {
        *calls_for_method.borrow_mut() += 1;
        let current = engine
            .get_property(object, "value")
            .ok()
            .and_then(|value| value.as_f64())
            .unwrap_or(0.0);
        let delta = args.first().and_then(QmlValue::as_f64).unwrap_or(1.0);
        let next = current + delta;
        engine
            .set_property(object, "value", QmlValue::Number(next))
            .map_err(|error| qml_runtime::JsError::new(error.to_string()))?;
        Ok(QmlValue::Number(next))
    });

    let root = engine
        .load_str(
            r#"
            import QtQuick
            QtObject {
                id: root
                property int doubled: Counter.value * 2
                property int last: 0
                function bump(by) { last = Counter.bump(by); }
            }
            "#,
        )
        .unwrap();
    assert_eq!(engine.get_property(root, "doubled").unwrap(), QmlValue::Number(0.0));
    engine
        .invoke(root, "bump", vec![QmlValue::Number(3.0)])
        .unwrap();
    engine.flush();
    assert_eq!(*calls.borrow(), 1);
    assert_eq!(engine.get_property(counter, "value").unwrap(), QmlValue::Number(3.0));
    assert_eq!(engine.get_property(root, "last").unwrap(), QmlValue::Number(3.0));
    assert_eq!(engine.get_property(root, "doubled").unwrap(), QmlValue::Number(6.0));
    let deps = engine.dependencies_of(root, "doubled");
    assert!(deps.contains(&(counter, "value".to_string())), "{deps:?}");
}

#[test]
fn native_global_values_and_functions_are_callable_from_js() {
    let mut engine = Engine::new_lenient();
    let mut map = std::collections::BTreeMap::new();
    map.insert("Ready".to_string(), QmlValue::Number(7.0));
    engine.install_global_value("NativeEnum", QmlValue::Map(map));
    engine.install_native_function("twice", |_engine, args| {
        let value = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0);
        Ok(QmlValue::Number(value * 2.0))
    });
    let root = engine
        .load_str(
            r#"
            import QtQuick
            QtObject {
                property int state: NativeEnum.Ready
                property int doubled: twice(21)
            }
            "#,
        )
        .unwrap();
    assert_eq!(engine.get_property(root, "state").unwrap(), QmlValue::Number(7.0));
    assert_eq!(engine.get_property(root, "doubled").unwrap(), QmlValue::Number(42.0));
}

#[test]
fn native_factories_and_property_listeners_run_on_loaded_objects() {
    let mut engine = Engine::new_lenient();
    let created = Rc::new(RefCell::new(0usize));
    let created_for_factory = created.clone();
    engine.register_native_factory("Tracked", move |engine, object| {
        *created_for_factory.borrow_mut() += 1;
        engine.register_native_property_listener(
            object,
            "value",
            |engine, object, _name, value| {
                let number = value.as_f64().unwrap_or(0.0);
                let _ = engine.set_property(
                    object,
                    "mirror",
                    QmlValue::Number(number * 10.0),
                );
            },
        );
        engine.add_native_property(
            object,
            "mirror",
            PropertyKind::Int,
            QmlValue::Number(0.0),
            false,
        );
        engine.register_native_method(object, "label", |_engine, _object, _args| {
            Ok(QmlValue::String("tracked:ok".into()))
        });
    });
    let root = engine
        .load_str(
            r#"
            import QtQuick
            QtObject {
                property QtObject thing: Tracked { property int value: 7 }
                function thingMirror() { return thing.mirror; }
                function thingLabel() { return thing.label(); }
            }
            "#,
        )
        .unwrap();
    engine.flush();
    assert_eq!(*created.borrow(), 1);
    assert_eq!(
        engine.invoke(root, "thingMirror", vec![]).unwrap(),
        QmlValue::Number(70.0)
    );
    assert_eq!(
        engine.invoke(root, "thingLabel", vec![]).unwrap(),
        QmlValue::String("tracked:ok".into())
    );
}

#[test]
fn mini_js_handles_kabuto_style_patterns() {
    let mut engine = Engine::new_lenient();
    let root = engine
        .load_str(
            r##"
            import QtQuick
            QtObject {
                property bool hex: /^#[0-9a-f]{6}$/.test("#a1b2c3")
                property string stripped: "file:///tmp/x".replace(/^file:\/\//, "")
                property var sorted: [3, 1, 2].slice().sort(function(a, b) { return a - b; })
                property var mapped: {
                    const out = [];
                    [1, 2, 3].forEach(function(v) { out.push(v * 2); });
                    return out;
                }
                property int keys: {
                    let n = 0;
                    for (const k in { a: 1, b: 2 }) n += 1;
                    return n;
                }
                function pick(x) {
                    switch (x) {
                    case 1: return "one";
                    case 2: return "two";
                    default: return "other";
                    }
                }
                property string one: pick(1)
                property string three: pick(3)
                property bool deleted: {
                    const m = { a: 1 };
                    delete m.a;
                    return true;
                }
            }
            "##,
        )
        .unwrap();
    assert_eq!(engine.get_property(root, "hex").unwrap(), QmlValue::Bool(true));
    assert_eq!(
        engine.get_property(root, "stripped").unwrap(),
        QmlValue::String("/tmp/x".into())
    );
    assert_eq!(
        engine.get_property(root, "sorted").unwrap(),
        QmlValue::Array(vec![
            QmlValue::Number(1.0),
            QmlValue::Number(2.0),
            QmlValue::Number(3.0)
        ])
    );
    assert_eq!(
        engine.get_property(root, "mapped").unwrap(),
        QmlValue::Array(vec![
            QmlValue::Number(2.0),
            QmlValue::Number(4.0),
            QmlValue::Number(6.0)
        ])
    );
    assert_eq!(engine.get_property(root, "keys").unwrap(), QmlValue::Number(2.0));
    assert_eq!(
        engine.get_property(root, "one").unwrap(),
        QmlValue::String("one".into())
    );
    assert_eq!(
        engine.get_property(root, "three").unwrap(),
        QmlValue::String("other".into())
    );
    assert_eq!(engine.get_property(root, "deleted").unwrap(), QmlValue::Bool(true));
}
