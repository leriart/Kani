#![cfg(feature = "quickjs")]

use qml_runtime::{Engine, EngineConfig, QmlValue, QuickJs};

fn quick_engine() -> Engine {
    Engine::with_js_engine(EngineConfig::default(), Box::new(QuickJs::new()))
}

#[test]
fn quickjs_evaluates_modern_js_and_routes_properties_through_host() {
    let mut engine = quick_engine();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                property int base: 4
                property int computed: ((x) => x * 2)(base) + 1
                property string label: `value=${computed}`
                property int captured: 0
                function makeAdder(step) {
                    return (value) => value + step;
                }
                property int viaClosure: (function(step) {
                    const adder = makeAdder(step);
                    return adder(base);
                })(3)
            }
            "#,
        )
        .unwrap();

    assert_eq!(engine.get_property(root, "computed").unwrap(), QmlValue::Number(9.0));
    assert_eq!(
        engine.get_property(root, "label").unwrap(),
        QmlValue::String("value=9".to_string())
    );
    assert_eq!(engine.get_property(root, "viaClosure").unwrap(), QmlValue::Number(7.0));

    // Dependency tracking still works for values read through the QuickJS
    // with-proxy bridge.
    let deps = engine.dependencies_of(root, "computed");
    assert!(deps.contains(&(root, "base".to_string())), "{deps:?}");

    engine.set_property(root, "base", 10).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "computed").unwrap(), QmlValue::Number(21.0));
    assert_eq!(
        engine.get_property(root, "label").unwrap(),
        QmlValue::String("value=21".to_string())
    );

    // QML functions, signal emission and property writes from JS handlers.
    let mut engine2 = quick_engine();
    let root2 = engine2
        .load_str(
            r#"
            QtObject {
                id: root
                property int last: 0
                signal pinged(int value)
                onPinged: root.last = value * 2
                function fire(v) { pinged(v); return v + 1; }
                property int computed: fire(5)
            }
            "#,
        )
        .unwrap();
    assert_eq!(engine2.get_property(root2, "computed").unwrap(), QmlValue::Number(6.0));
    engine2.flush();
    assert_eq!(engine2.get_property(root2, "last").unwrap(), QmlValue::Number(10.0));
    assert_eq!(
        engine2.invoke(root2, "fire", vec![QmlValue::Number(7.0)]).unwrap(),
        QmlValue::Number(8.0)
    );
}
