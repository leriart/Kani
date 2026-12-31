use qml_runtime::{Engine, ObjectId, QmlValue};

fn find_id(engine: &Engine, id_name: &str) -> ObjectId {
    engine
        .object_ids()
        .into_iter()
        .find(|id| {
            engine
                .object(*id)
                .and_then(|obj| obj.id_name.as_deref())
                == Some(id_name)
        })
        .unwrap_or_else(|| panic!("id {id_name} not found"))
}

#[test]
fn property_alias_is_bidirectional_and_reactive() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                property alias label: inner.text
                property alias count: inner.count
                property alias nested: holder.n
                property QtObject holder: QtObject { property int n: 4 }
                property int mirrored: count * 2
                property int viaAlias: count + 1
                property int seen: 0
                onCountChanged: root.seen = root.count
                function assignCount(v) { count = v; }

                QtObject {
                    id: inner
                    property string text: "a"
                    property int count: 1
                }
            }
            "#,
        )
        .unwrap();
    let inner = find_id(&engine, "inner");

    assert_eq!(engine.get_property(root, "label").unwrap(), QmlValue::String("a".into()));
    assert_eq!(engine.get_property(root, "count").unwrap(), QmlValue::Number(1.0));
    assert_eq!(engine.get_property(root, "mirrored").unwrap(), QmlValue::Number(2.0));
    assert_eq!(engine.get_property(root, "nested").unwrap(), QmlValue::Number(4.0));

    // Target -> alias propagation.
    engine.set_property(inner, "count", 5).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "count").unwrap(), QmlValue::Number(5.0));
    assert_eq!(engine.get_property(root, "mirrored").unwrap(), QmlValue::Number(10.0));
    assert_eq!(engine.get_property(root, "viaAlias").unwrap(), QmlValue::Number(6.0));
    assert_eq!(engine.get_property(root, "seen").unwrap(), QmlValue::Number(5.0));

    // Alias -> target propagation.
    engine.set_property(root, "count", 8).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(inner, "count").unwrap(), QmlValue::Number(8.0));
    assert_eq!(engine.get_property(root, "mirrored").unwrap(), QmlValue::Number(16.0));
    assert_eq!(engine.get_property(root, "seen").unwrap(), QmlValue::Number(8.0));

    // Alias to an intermediate grouped-less object path and string writes.
    engine.set_property(root, "nested", 9).unwrap();
    assert_eq!(engine.get_property(root, "nested").unwrap(), QmlValue::Number(9.0));
    engine.set_property(root, "label", "z").unwrap();
    assert_eq!(engine.get_property(inner, "text").unwrap(), QmlValue::String("z".into()));

    // Alias writes from JavaScript handlers also propagate to the target.
    engine.invoke(root, "assignCount", vec![QmlValue::Number(12.0)]).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(inner, "count").unwrap(), QmlValue::Number(12.0));
    assert_eq!(engine.get_property(root, "mirrored").unwrap(), QmlValue::Number(24.0));
}

#[test]
fn behavior_animates_number_and_color_with_easing() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r##"
            Item {
                id: root
                property real value: 0
                property color tint: "#000000"
                Behavior on value {
                    NumberAnimation {
                        duration: 100
                        easing.type: Easing.OutQuad
                        easing.amplitude: 1.2
                        easing.period: 0.5
                        easing.overshoot: 2.0
                    }
                }
                Behavior on tint {
                    ColorAnimation { duration: 100 }
                }
            }
            "##,
        )
        .unwrap();
    assert_eq!(engine.get_property(root, "value").unwrap(), QmlValue::Number(0.0));

    engine.set_property(root, "value", 100).unwrap();
    engine.flush();
    // Behavior keeps the old value until time advances.
    assert_eq!(engine.get_property(root, "value").unwrap(), QmlValue::Number(0.0));
    engine.tick(50.0);
    let midpoint = engine.get_property(root, "value").unwrap().as_f64().unwrap();
    // OutQuad at 0.5 is 0.75.
    assert!((midpoint - 75.0).abs() < 0.001, "got {midpoint}");
    engine.tick(50.0);
    assert_eq!(engine.get_property(root, "value").unwrap(), QmlValue::Number(100.0));

    engine.set_property(root, "tint", "#ffffff").unwrap();
    engine.tick(50.0);
    assert_eq!(
        engine.get_property(root, "tint").unwrap(),
        QmlValue::String("#808080".into())
    );
    engine.tick(50.0);
    assert_eq!(
        engine.get_property(root, "tint").unwrap(),
        QmlValue::String("#ffffff".into())
    );
}

#[test]
fn easing_overshoot_and_amplitude_affect_curve() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                property real value: 0
                Behavior on value {
                    NumberAnimation {
                        duration: 100
                        easing.type: Easing.OutBack
                        easing.overshoot: 3.0
                    }
                }
            }
            "#,
        )
        .unwrap();
    engine.set_property(root, "value", 100).unwrap();
    engine.tick(50.0);
    let value = engine.get_property(root, "value").unwrap().as_f64().unwrap();
    assert!(value > 100.0, "OutBack should overshoot, got {value}");
    engine.tick(50.0);
    assert_eq!(engine.get_property(root, "value").unwrap(), QmlValue::Number(100.0));
}

#[test]
fn sequential_and_parallel_animation_groups_run() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                property real a: 0
                property real b: 0
                property real c: 0
                property real d: 0

                SequentialAnimation {
                    running: true
                    NumberAnimation { target: root; property: "a"; from: 0; to: 10; duration: 100 }
                    NumberAnimation { target: root; property: "b"; from: 0; to: 20; duration: 100 }
                }
                ParallelAnimation {
                    running: true
                    NumberAnimation { target: root; property: "c"; from: 0; to: 10; duration: 100 }
                    NumberAnimation { target: root; property: "d"; from: 0; to: 20; duration: 100 }
                }
            }
            "#,
        )
        .unwrap();

    engine.tick(50.0);
    assert_eq!(engine.get_property(root, "a").unwrap(), QmlValue::Number(5.0));
    assert_eq!(engine.get_property(root, "b").unwrap(), QmlValue::Number(0.0));
    assert_eq!(engine.get_property(root, "c").unwrap(), QmlValue::Number(5.0));
    assert_eq!(engine.get_property(root, "d").unwrap(), QmlValue::Number(10.0));

    engine.tick(50.0);
    assert_eq!(engine.get_property(root, "a").unwrap(), QmlValue::Number(10.0));
    assert_eq!(engine.get_property(root, "b").unwrap(), QmlValue::Number(0.0));
    assert_eq!(engine.get_property(root, "c").unwrap(), QmlValue::Number(10.0));
    assert_eq!(engine.get_property(root, "d").unwrap(), QmlValue::Number(20.0));

    engine.tick(50.0);
    assert_eq!(engine.get_property(root, "b").unwrap(), QmlValue::Number(10.0));
    engine.tick(50.0);
    assert_eq!(engine.get_property(root, "b").unwrap(), QmlValue::Number(20.0));
}

#[test]
fn component_on_destruction_runs_when_object_is_destroyed() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                property int gone: 0
                QtObject {
                    id: child
                    Component.onDestruction: root.gone += 1
                }
            }
            "#,
        )
        .unwrap();
    let child = find_id(&engine, "child");
    assert!(engine.destroy_object(child));
    engine.flush();
    assert_eq!(engine.get_property(root, "gone").unwrap(), QmlValue::Number(1.0));

    // `object.destroy()` from JavaScript defers removal to the next flush and
    // still runs Component.onDestruction.
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                property int gone: 0
                QtObject {
                    id: child
                    Component.onDestruction: root.gone += 1
                }
                function kill() { child.destroy(); }
            }
            "#,
        )
        .unwrap();
    let child = find_id(&engine, "child");
    engine.invoke(root, "kill", vec![]).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(root, "gone").unwrap(), QmlValue::Number(1.0));
    assert!(!engine.object_ids().contains(&child));
}

#[test]
fn anchors_fill_and_center_in_track_parent_geometry() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 200
                height: 100
                property bool leftFlag: anchors.left
                Item {
                    id: filled
                    anchors.fill: parent
                    anchors.margins: 10
                }
                Item {
                    id: centered
                    width: 40
                    height: 20
                    anchors.centerIn: parent
                }
            }
            "#,
        )
        .unwrap();
    let filled = find_id(&engine, "filled");
    let centered = find_id(&engine, "centered");

    assert_eq!(engine.get_property(root, "leftFlag").unwrap(), QmlValue::Bool(false));
    assert_eq!(engine.get_property(filled, "width").unwrap(), QmlValue::Number(180.0));
    assert_eq!(engine.get_property(filled, "height").unwrap(), QmlValue::Number(80.0));
    assert_eq!(engine.get_property(filled, "x").unwrap(), QmlValue::Number(10.0));
    assert_eq!(engine.get_property(filled, "y").unwrap(), QmlValue::Number(10.0));
    assert_eq!(engine.get_property(centered, "x").unwrap(), QmlValue::Number(80.0));
    assert_eq!(engine.get_property(centered, "y").unwrap(), QmlValue::Number(40.0));

    engine.set_property(root, "width", 300).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(filled, "width").unwrap(), QmlValue::Number(280.0));
    assert_eq!(engine.get_property(centered, "x").unwrap(), QmlValue::Number(130.0));
}
