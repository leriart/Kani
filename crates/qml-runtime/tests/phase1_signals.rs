use qml_runtime::{Engine, ObjectId, QmlValue};

fn find_id(engine: &Engine, name: &str) -> ObjectId {
    engine
        .object_ids()
        .into_iter()
        .find(|id| engine.object(*id).and_then(|obj| obj.id_name.as_deref()) == Some(name))
        .unwrap_or_else(|| panic!("id {name} not found"))
}

#[test]
fn signal_connect_invokes_qml_function_and_inline_callback() {
    let mut engine = Engine::new_lenient();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                property int seen: 0
                property int extra: 0
                signal ping(int value)
                function handle(v) { root.seen = v; }
                Component.onCompleted: {
                    root.ping.connect(root.handle);
                    root.ping.connect(function(v) { root.extra = v * 2; });
                    root.ping(4);
                }
            }
            "#,
        )
        .unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "seen").unwrap(), QmlValue::Number(4.0));
    assert_eq!(engine.get_property(root, "extra").unwrap(), QmlValue::Number(8.0));
    assert!(
        engine.diagnostics().iter().all(|d| d.severity != qml_runtime::Severity::Error),
        "{:?}",
        engine.diagnostics()
    );
}

#[test]
fn signal_disconnect_and_implicit_property_changed_signal() {
    let mut engine = Engine::new_lenient();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                property int hits: 0
                property int opacityHits: 0
                signal changedCount()
                onChangedCount: root.hits += 1
                function mark() { root.hits += 100; }
                function extra() { root.hits += 10; }
                Component.onCompleted: {
                    root.changedCount.connect(root.mark);
                    root.changedCount.connect(root.extra);
                    root.opacityChanged.connect(function() { root.opacityHits += 1; });
                    root.changedCount();
                    root.changedCount.disconnect(root.extra);
                    root.changedCount();
                    root.opacity = 0.5;
                }
            }
            "#,
        )
        .unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "hits").unwrap(), QmlValue::Number(212.0));
    assert_eq!(engine.get_property(root, "opacityHits").unwrap(), QmlValue::Number(1.0));

    let _ = find_id(&engine, "root");
    engine.set_property(root, "opacity", 0.25).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "opacityHits").unwrap(), QmlValue::Number(2.0));
}

#[test]
fn qt_call_later_runs_on_engine_flush_in_fifo_order() {
    let mut engine = Engine::new_lenient();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                property string log: ""
                Component.onCompleted: {
                    Qt.callLater(function() { root.log = root.log + "a"; });
                    Qt.callLater(function() { root.log = root.log + "b"; });
                }
            }
            "#,
        )
        .unwrap();
    engine.flush();
    assert_eq!(
        engine.get_property(root, "log").unwrap(),
        QmlValue::String("ab".into())
    );
}
