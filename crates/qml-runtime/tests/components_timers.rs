use qml_runtime::{Engine, ObjectId, QmlValue};

#[test]
fn inline_components_instantiate_with_isolated_scopes_and_reactivity() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                property int base: 5
                component Badge: QtObject {
                    id: badge
                    property int n: 1
                    property int total: badge.n + root.base
                }
                Badge { id: a; n: 2 }
                Badge { id: b; n: root.base }
            }
            "#,
        )
        .unwrap();

    let find_id = |engine: &Engine, id_name: &str| -> ObjectId {
        engine
            .object_ids()
            .into_iter()
            .find(|id| {
                engine
                    .object(*id)
                    .and_then(|obj| obj.id_name.as_deref())
                    == Some(id_name)
            })
            .unwrap()
    };
    let a = find_id(&engine, "a");
    let b = find_id(&engine, "b");

    assert_eq!(engine.get_property(a, "total").unwrap(), QmlValue::Number(7.0));
    assert_eq!(engine.get_property(b, "total").unwrap(), QmlValue::Number(10.0));

    engine.set_property(root, "base", 10).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(a, "total").unwrap(), QmlValue::Number(12.0));
    assert_eq!(engine.get_property(b, "total").unwrap(), QmlValue::Number(20.0));

    // Each instance has its own `badge` id scope.
    let badge_ids: Vec<_> = engine
        .registered_ids()
        .into_iter()
        .filter(|(name, _)| name == "badge")
        .collect();
    assert_eq!(badge_ids.len(), 2);
    assert_ne!(badge_ids[0].1, badge_ids[1].1);
}

#[test]
fn component_create_object_instantiates_template() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                property int base: 3
                Component {
                    id: maker
                    QtObject {
                        property int v: 10
                        property int scaled: v * 3
                        property int shifted: scaled + root.base
                    }
                }
                property var created: maker.createObject(root, { v: 5 })
            }
            "#,
        )
        .unwrap();

    let created = engine
        .get_property(root, "created")
        .unwrap()
        .as_object()
        .expect("createObject returns an object");
    assert_eq!(engine.parent(created), Some(root));
    assert_eq!(engine.get_property(created, "v").unwrap(), QmlValue::Number(5.0));
    assert_eq!(engine.get_property(created, "scaled").unwrap(), QmlValue::Number(15.0));
    assert_eq!(engine.get_property(created, "shifted").unwrap(), QmlValue::Number(18.0));

    engine.set_property(root, "base", 7).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(created, "shifted").unwrap(), QmlValue::Number(22.0));

    assert!(engine.destroy_object(created));
    assert!(engine.get_property(created, "v").is_err());
}

#[test]
fn timers_tick_repeat_and_triggered_on_start() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                property int ticks: 0
                property bool onceFired: false
                property int startTicks: 0
                Timer {
                    id: repeating
                    interval: 100
                    repeat: true
                    running: true
                    onTriggered: root.ticks += 1
                }
                Timer {
                    id: once
                    interval: 50
                    repeat: false
                    onTriggered: root.onceFired = true
                }
                Timer {
                    id: onStart
                    interval: 1000
                    running: true
                    triggeredOnStart: true
                    onTriggered: root.startTicks += 1
                }
                Component.onCompleted: once.start()
            }
            "#,
        )
        .unwrap();

    // triggeredOnStart fires during the initial flush.
    assert_eq!(engine.get_property(root, "startTicks").unwrap(), QmlValue::Number(1.0));
    assert_eq!(engine.get_property(root, "ticks").unwrap(), QmlValue::Number(0.0));
    assert_eq!(engine.get_property(root, "onceFired").unwrap(), QmlValue::Bool(false));

    engine.tick(40.0);
    assert_eq!(engine.get_property(root, "onceFired").unwrap(), QmlValue::Bool(false));
    assert_eq!(engine.get_property(root, "ticks").unwrap(), QmlValue::Number(0.0));

    engine.tick(10.0);
    assert_eq!(engine.get_property(root, "onceFired").unwrap(), QmlValue::Bool(true));
    assert_eq!(engine.get_property(root, "ticks").unwrap(), QmlValue::Number(0.0));

    engine.tick(100.0);
    assert_eq!(engine.get_property(root, "ticks").unwrap(), QmlValue::Number(1.0));

    engine.tick(250.0);
    assert_eq!(engine.get_property(root, "ticks").unwrap(), QmlValue::Number(4.0));

    // Non-repeating timer stopped itself after firing once.
    engine.tick(1000.0);
    assert_eq!(engine.get_property(root, "onceFired").unwrap(), QmlValue::Bool(true));
    assert_eq!(engine.get_property(root, "ticks").unwrap(), QmlValue::Number(14.0));
}

#[test]
fn connections_handle_signals_and_enabled_binding() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                property int source: 1
                property int mirrored: 0
                property int copy: 0
                property int inlineCopy: 0
                property bool connectionsEnabled: true
                Connections {
                    target: root
                    enabled: root.connectionsEnabled
                    function onSourceChanged() {
                        root.mirrored = root.source * 10;
                    }
                }
                Connections {
                    target: root
                    onMirroredChanged: root.copy = root.mirrored + 1
                }
                onSourceChanged: root.inlineCopy = root.source
            }
            "#,
        )
        .unwrap();

    engine.set_property(root, "source", 2).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "mirrored").unwrap(), QmlValue::Number(20.0));
    assert_eq!(engine.get_property(root, "copy").unwrap(), QmlValue::Number(21.0));
    assert_eq!(engine.get_property(root, "inlineCopy").unwrap(), QmlValue::Number(2.0));

    engine.set_property(root, "connectionsEnabled", false).unwrap();
    engine.flush();
    engine.set_property(root, "source", 3).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "inlineCopy").unwrap(), QmlValue::Number(3.0));
    assert_eq!(engine.get_property(root, "mirrored").unwrap(), QmlValue::Number(20.0));
    assert_eq!(engine.get_property(root, "copy").unwrap(), QmlValue::Number(21.0));

    engine.set_property(root, "connectionsEnabled", true).unwrap();
    engine.flush();
    engine.set_property(root, "source", 4).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "mirrored").unwrap(), QmlValue::Number(40.0));
    assert_eq!(engine.get_property(root, "copy").unwrap(), QmlValue::Number(41.0));
}

#[test]
fn basic_number_animation_advances_with_tick() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 0
                height: 10
                NumberAnimation on width {
                    from: 0
                    to: 100
                    duration: 100
                }
                onWidthChanged: root.height = 20
            }
            "#,
        )
        .unwrap();
    assert_eq!(engine.get_property(root, "width").unwrap(), QmlValue::Number(0.0));
    engine.tick(50.0);
    assert_eq!(engine.get_property(root, "width").unwrap(), QmlValue::Number(50.0));
    assert_eq!(engine.get_property(root, "height").unwrap(), QmlValue::Number(20.0));
    engine.tick(50.0);
    assert_eq!(engine.get_property(root, "width").unwrap(), QmlValue::Number(100.0));
}
