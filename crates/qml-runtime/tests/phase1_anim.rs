use qml_runtime::{Engine, ObjectId, QmlValue};

fn find_type(engine: &Engine, type_name: &str) -> ObjectId {
    engine
        .object_ids()
        .into_iter()
        .find(|id| engine.type_name(*id) == Some(type_name))
        .unwrap_or_else(|| panic!("object of type {type_name} not found"))
}

fn number(engine: &Engine, object: ObjectId, property: &str) -> f64 {
    engine
        .get_property(object, property)
        .unwrap_or_else(|_| panic!("property {property} missing"))
        .as_f64()
        .unwrap_or_else(|| panic!("property {property} is not numeric"))
}

#[test]
fn rotation_animation_on_rotation_and_in_group() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 10
                height: 10
                RotationAnimation on rotation {
                    from: 0
                    to: 360
                    duration: 1000
                }
            }
            "#,
        )
        .unwrap();
    assert_eq!(number(&engine, root, "rotation"), 0.0);
    engine.tick(500.0);
    assert!((number(&engine, root, "rotation") - 180.0).abs() < 0.001);
    engine.tick(500.0);
    assert!((number(&engine, root, "rotation") - 360.0).abs() < 0.001);

    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 10
                height: 10
                property real value: 0
                SequentialAnimation {
                    running: true
                    RotationAnimation {
                        target: root
                        from: 0
                        to: 180
                        duration: 200
                    }
                    RotationAnimation {
                        target: root
                        property: "value"
                        from: 0
                        to: 10
                        duration: 200
                    }
                }
            }
            "#,
        )
        .unwrap();
    engine.tick(100.0);
    assert!((number(&engine, root, "rotation") - 90.0).abs() < 0.001);
    assert_eq!(number(&engine, root, "value"), 0.0);
    engine.tick(100.0);
    assert!((number(&engine, root, "rotation") - 180.0).abs() < 0.001);
    assert_eq!(number(&engine, root, "value"), 0.0);
    engine.tick(100.0);
    assert!((number(&engine, root, "value") - 5.0).abs() < 0.001);
    engine.tick(100.0);
    assert!((number(&engine, root, "value") - 10.0).abs() < 0.001);
}

#[test]
fn pause_animation_sequential_timings_and_standalone_finished() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 10
                height: 10
                property real a: 0
                property real b: 0
                SequentialAnimation {
                    running: true
                    NumberAnimation { target: root; property: "a"; from: 0; to: 10; duration: 100 }
                    PauseAnimation { duration: 200 }
                    NumberAnimation { target: root; property: "b"; from: 0; to: 10; duration: 100 }
                }
            }
            "#,
        )
        .unwrap();
    engine.tick(100.0);
    assert_eq!(number(&engine, root, "a"), 10.0);
    assert_eq!(number(&engine, root, "b"), 0.0);
    engine.tick(150.0);
    assert_eq!(number(&engine, root, "b"), 0.0);
    engine.tick(50.0);
    assert_eq!(number(&engine, root, "b"), 0.0);
    engine.tick(50.0);
    assert!((number(&engine, root, "b") - 5.0).abs() < 0.001);
    engine.tick(50.0);
    assert_eq!(number(&engine, root, "b"), 10.0);

    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 10
                height: 10
                property bool done: false
                PauseAnimation {
                    running: true
                    duration: 100
                    onFinished: root.done = true
                }
            }
            "#,
        )
        .unwrap();
    let pause = find_type(&engine, "PauseAnimation");
    engine.tick(50.0);
    assert_eq!(engine.get_property(root, "done").unwrap(), QmlValue::Bool(false));
    engine.tick(50.0);
    assert_eq!(engine.get_property(root, "done").unwrap(), QmlValue::Bool(true));
    assert_eq!(engine.get_property(pause, "running").unwrap(), QmlValue::Bool(false));
}

#[test]
fn script_action_executes_in_sequential_animation() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 10
                height: 10
                property int hits: 0
                property string last: ""
                property real value: 0
                function bump() { hits += 1; }
                NumberAnimation { id: targetAnim; target: root; property: "value"; duration: 1 }
                SequentialAnimation {
                    running: true
                    ScriptAction { script: targetAnim.duration = 250 }
                    ScriptAction { script: root.hits += 1 }
                    PauseAnimation { duration: 100 }
                    ScriptAction { script: { root.hits += 10; root.last = "block"; } }
                    ScriptAction { script: root.bump() }
                    ScriptAction { script: root.bump }
                }
            }
            "#,
        )
        .unwrap();
    let target_anim = engine
        .object_ids()
        .into_iter()
        .find(|id| engine.type_name(*id) == Some("NumberAnimation"))
        .unwrap();
    assert_eq!(number(&engine, target_anim, "duration"), 250.0);
    assert_eq!(number(&engine, root, "hits"), 1.0);
    engine.tick(50.0);
    let target_anim = engine
        .object_ids()
        .into_iter()
        .find(|id| engine.type_name(*id) == Some("NumberAnimation"))
        .unwrap();
    assert_eq!(number(&engine, target_anim, "duration"), 250.0);
    assert_eq!(number(&engine, root, "hits"), 1.0);
    engine.tick(50.0);
    assert_eq!(number(&engine, root, "hits"), 13.0);
    assert_eq!(
        engine.get_property(root, "last").unwrap(),
        QmlValue::String("block".into())
    );
    assert!(engine.diagnostics().is_empty(), "{:?}", engine.diagnostics());
}

#[test]
fn frame_animation_triggers_with_frame_time_and_elapsed() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 10
                height: 10
                property int triggers: 0
                property real angle: 0
                FrameAnimation {
                    running: true
                    onTriggered: {
                        root.triggers += 1;
                        root.angle += frameTime * 90;
                    }
                }
            }
            "#,
        )
        .unwrap();
    let frame = find_type(&engine, "FrameAnimation");
    assert_eq!(number(&engine, root, "triggers"), 0.0);
    engine.tick(100.0);
    assert_eq!(number(&engine, root, "triggers"), 1.0);
    assert!((number(&engine, root, "angle") - 9.0).abs() < 0.001);
    assert!((number(&engine, frame, "frameTime") - 0.1).abs() < 0.001);
    assert!((number(&engine, frame, "elapsedTime") - 0.1).abs() < 0.001);
    engine.tick(50.0);
    assert_eq!(number(&engine, root, "triggers"), 2.0);
    assert!((number(&engine, root, "angle") - 13.5).abs() < 0.001);
    assert!((number(&engine, frame, "frameTime") - 0.05).abs() < 0.001);
    assert!((number(&engine, frame, "elapsedTime") - 0.15).abs() < 0.001);

    engine.set_property(frame, "paused", true).unwrap();
    engine.tick(100.0);
    assert_eq!(number(&engine, root, "triggers"), 2.0);
    engine.set_property(frame, "running", false).unwrap();
    engine.set_property(frame, "paused", false).unwrap();
    engine.tick(100.0);
    assert_eq!(number(&engine, root, "triggers"), 2.0);
}

#[test]
fn opacity_and_rotation_animators_animate_properties() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 10
                height: 10
                OpacityAnimator {
                    target: root
                    from: 0
                    to: 1
                    duration: 100
                    running: true
                }
                RotationAnimator on rotation {
                    from: 0
                    to: 90
                    duration: 100
                    running: true
                }
            }
            "#,
        )
        .unwrap();
    assert_eq!(number(&engine, root, "opacity"), 1.0);
    assert_eq!(number(&engine, root, "rotation"), 0.0);
    engine.tick(50.0);
    assert!((number(&engine, root, "opacity") - 0.5).abs() < 0.001);
    assert!((number(&engine, root, "rotation") - 45.0).abs() < 0.001);
    engine.tick(50.0);
    assert!((number(&engine, root, "opacity") - 1.0).abs() < 0.001);
    assert!((number(&engine, root, "rotation") - 90.0).abs() < 0.001);
}

#[test]
fn behavior_animates_through_sequential_animation_group() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 10
                height: 10
                property real value: 0
                Behavior on value {
                    SequentialAnimation {
                        PauseAnimation { duration: 100 }
                        NumberAnimation { duration: 100; easing.type: Easing.OutQuad }
                    }
                }
            }
            "#,
        )
        .unwrap();
    engine.set_property(root, "value", 100).unwrap();
    engine.flush();
    assert_eq!(number(&engine, root, "value"), 0.0);
    engine.tick(50.0);
    assert_eq!(number(&engine, root, "value"), 0.0);
    engine.tick(50.0);
    assert_eq!(number(&engine, root, "value"), 0.0);
    engine.tick(50.0);
    assert!((number(&engine, root, "value") - 75.0).abs() < 0.001);
    engine.tick(50.0);
    assert_eq!(number(&engine, root, "value"), 100.0);
}

#[test]
fn kabuto_style_infinite_rotation_animation_and_group_on_opacity() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 10
                height: 10
                property bool active: true
                RotationAnimation on rotation {
                    from: 0
                    to: 360
                    duration: 2000
                    loops: Animation.Infinite
                    running: true
                }
                SequentialAnimation on opacity {
                    running: root.active
                    loops: Animation.Infinite
                    NumberAnimation { to: 0.35; duration: 100 }
                    NumberAnimation { to: 1.0; duration: 100 }
                }
            }
            "#,
        )
        .unwrap();
    engine.tick(1000.0);
    assert!((number(&engine, root, "rotation") - 180.0).abs() < 0.001);
    assert!((number(&engine, root, "opacity") - 1.0).abs() < 0.001);
    engine.tick(1000.0);
    assert!((number(&engine, root, "rotation") - 360.0).abs() < 0.001);
    engine.tick(100.0);
    assert!((number(&engine, root, "opacity") - 0.35).abs() < 0.001);
    engine.tick(100.0);
    assert!((number(&engine, root, "opacity") - 1.0).abs() < 0.001);
}
