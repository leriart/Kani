use qml_runtime::{Engine, ObjectId, QmlValue, KEY_BACKSPACE, KEY_RETURN, KEY_TAB};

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

fn number(engine: &Engine, object: ObjectId, property: &str) -> f64 {
    engine
        .get_property(object, property)
        .unwrap_or_else(|_| panic!("property {property} missing"))
        .as_f64()
        .unwrap_or_else(|| panic!("property {property} not numeric"))
}

fn string(engine: &Engine, object: ObjectId, property: &str) -> String {
    engine
        .get_property(object, property)
        .unwrap_or_else(|_| panic!("property {property} missing"))
        .to_js_string()
}

fn boolean(engine: &Engine, object: ObjectId, property: &str) -> bool {
    engine
        .get_property(object, property)
        .unwrap_or_else(|_| panic!("property {property} missing"))
        .is_truthy()
}

fn map_xy(value: QmlValue) -> (f64, f64) {
    let QmlValue::Map(map) = value else {
        panic!("expected map, got {value:?}");
    };
    (
        map.get("x").and_then(QmlValue::as_f64).unwrap(),
        map.get("y").and_then(QmlValue::as_f64).unwrap(),
    )
}

#[test]
fn states_apply_property_changes_and_restore_on_exit() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 100
                height: 50
                property int changes: 0
                states: [
                    State {
                        name: "expanded"
                        PropertyChanges { target: root; width: 200; height: 80 }
                    },
                    State {
                        name: "tiny"
                        PropertyChanges { target: root; name: "height"; value: 10; restoreEntry: false }
                    }
                ]
                onStateChanged: changes += 1
            }
            "#,
        )
        .unwrap();
    assert_eq!(number(&engine, root, "width"), 100.0);
    assert_eq!(number(&engine, root, "height"), 50.0);

    engine.set_property(root, "state", "expanded").unwrap();
    engine.flush();
    assert_eq!(string(&engine, root, "state"), "expanded");
    assert_eq!(number(&engine, root, "width"), 200.0);
    assert_eq!(number(&engine, root, "height"), 80.0);
    assert_eq!(number(&engine, root, "changes"), 1.0);

    // Switching between states restores properties that the new state does
    // not override and keeps base values for shared properties.
    engine.set_property(root, "state", "tiny").unwrap();
    engine.flush();
    assert_eq!(number(&engine, root, "width"), 100.0);
    assert_eq!(number(&engine, root, "height"), 10.0);

    // restoreEntry: false keeps the value when returning to the base state.
    engine.set_property(root, "state", "").unwrap();
    engine.flush();
    assert_eq!(number(&engine, root, "height"), 10.0);
    assert_eq!(number(&engine, root, "width"), 100.0);

    // Re-entering expanded captures the current (non-restored) height as the
    // new base value and restores to it on exit.
    engine.set_property(root, "state", "expanded").unwrap();
    engine.flush();
    assert_eq!(number(&engine, root, "width"), 200.0);
    engine.set_property(root, "state", "").unwrap();
    engine.flush();
    assert_eq!(number(&engine, root, "width"), 100.0);
    assert_eq!(number(&engine, root, "height"), 10.0);
}

#[test]
fn state_when_conditions_activate_and_deactivate_states() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 100
                height: 100
                property bool open: false
                property int activeChanges: 0
                states: [
                    State {
                        name: "open"
                        when: root.open
                        PropertyChanges { target: root; opacity: 0.25; width: 180 }
                    }
                ]
                onStateChanged: root.activeChanges += 1
            }
            "#,
        )
        .unwrap();
    assert_eq!(string(&engine, root, "state"), "");
    assert_eq!(number(&engine, root, "opacity"), 1.0);

    engine.set_property(root, "open", true).unwrap();
    engine.flush();
    assert_eq!(string(&engine, root, "state"), "open");
    assert_eq!(number(&engine, root, "opacity"), 0.25);
    assert_eq!(number(&engine, root, "width"), 180.0);
    assert_eq!(number(&engine, root, "activeChanges"), 1.0);

    engine.set_property(root, "open", false).unwrap();
    engine.flush();
    assert_eq!(string(&engine, root, "state"), "");
    assert_eq!(number(&engine, root, "opacity"), 1.0);
    assert_eq!(number(&engine, root, "width"), 100.0);
}

#[test]
fn transitions_animate_property_changes_and_track_running() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 100
                height: 40
                property string color: "red"
                states: [
                    State {
                        name: "big"
                        PropertyChanges { target: root; width: 200; opacity: 0.5; color: "blue" }
                    }
                ]
                transitions: [
                    Transition {
                        id: widthTransition
                        from: "*"
                        to: "big"
                        NumberAnimation { properties: "width"; duration: 100; easing.type: Easing.Linear }
                        ColorAnimation { property: "color"; duration: 200 }
                    }
                ]
            }
            "#,
        )
        .unwrap();
    let transition = find_id(&engine, "widthTransition");
    engine.set_property(root, "state", "big").unwrap();
    engine.flush();
    assert!(boolean(&engine, transition, "running"));
    // width is animated; opacity has no matching transition animation.
    assert_eq!(number(&engine, root, "width"), 100.0);
    assert_eq!(number(&engine, root, "opacity"), 0.5);

    engine.tick(50.0);
    assert!((number(&engine, root, "width") - 150.0).abs() < 0.001);
    engine.tick(50.0);
    assert!((number(&engine, root, "width") - 200.0).abs() < 0.001);
    let midway_color = string(&engine, root, "color");
    assert_ne!(midway_color, "red");
    assert_ne!(midway_color, "blue");
    // The color animation still runs to 200ms.
    assert!(boolean(&engine, transition, "running"));
    engine.tick(100.0);
    assert!(!boolean(&engine, transition, "running"));
    assert_eq!(string(&engine, root, "color"), "blue");

    // Leaving the state restores immediately when no transition matches.
    engine.set_property(root, "state", "").unwrap();
    engine.flush();
    assert_eq!(number(&engine, root, "width"), 100.0);
    assert_eq!(string(&engine, root, "color"), "red");
    assert_eq!(number(&engine, root, "opacity"), 1.0);
}

#[test]
fn default_transition_animation_duration_and_disabled_transition() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 0
                states: [
                    State { name: "on"; PropertyChanges { target: root; width: 100 } }
                ]
                transitions: [
                    Transition {
                        id: defaultDuration
                        to: "on"
                        NumberAnimation { property: "width" }
                    },
                    Transition {
                        id: disabled
                        from: "on"
                        to: ""
                        enabled: false
                        NumberAnimation { property: "width"; duration: 500 }
                    }
                ]
            }
            "#,
        )
        .unwrap();
    let transition = find_id(&engine, "defaultDuration");
    engine.set_property(root, "state", "on").unwrap();
    engine.flush();
    assert!(boolean(&engine, transition, "running"));
    engine.tick(125.0);
    assert!((number(&engine, root, "width") - 50.0).abs() < 0.001);
    engine.tick(125.0);
    assert_eq!(number(&engine, root, "width"), 100.0);
    assert!(!boolean(&engine, transition, "running"));

    engine.set_property(root, "state", "").unwrap();
    engine.flush();
    assert_eq!(number(&engine, root, "width"), 0.0);
}

#[test]
fn focus_keys_handlers_event_object_and_focus_navigation() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 300
                height: 200
                property int pressedKey: 0
                property string pressedText: ""
                property bool sawAcceptedFalse: false
                property int releases: 0
                property int returns: 0
                property int spaces: 0
                Item {
                    id: first
                    focus: true
                    activeFocusOnTab: true
                    width: 50
                    height: 50
                    Keys.onPressed: (event) => {
                        root.pressedKey = event.key;
                        root.pressedText = event.text;
                        root.sawAcceptedFalse = !event.accepted;
                        if (event.key !== 16777217) {
                            event.accepted = true;
                        }
                    }
                    Keys.onReleased: (event) => {
                        root.releases += 1;
                        event.accepted = true;
                    }
                }
                Item {
                    id: second
                    activeFocusOnTab: true
                    width: 50
                    height: 50
                    Keys.onReturnPressed: {
                        root.returns += 1;
                        event.accepted = true;
                    }
                    Keys.onSpacePressed: (event) => {
                        root.spaces += 1;
                        event.accepted = true;
                    }
                }
                Item {
                    id: third
                    activeFocusOnTab: true
                    width: 50
                    height: 50
                }
                function nextFromFirst() { return first.nextItemInFocusChain(); }
            }
            "#,
        )
        .unwrap();
    let first = find_id(&engine, "first");
    let second = find_id(&engine, "second");
    let third = find_id(&engine, "third");

    assert!(boolean(&engine, first, "focus"));
    assert!(boolean(&engine, first, "activeFocus"));
    assert_eq!(
        engine.get_property(root, "activeFocusItem").unwrap(),
        QmlValue::Object(first)
    );

    assert!(engine.dispatch_key(KEY_RETURN, "x", 0));
    assert_eq!(number(&engine, root, "pressedKey"), KEY_RETURN as f64);
    assert_eq!(string(&engine, root, "pressedText"), "x");
    assert!(boolean(&engine, root, "sawAcceptedFalse"));
    engine.dispatch_key_release(KEY_RETURN, "x", 0);
    assert_eq!(number(&engine, root, "releases"), 1.0);

    // forceActiveFocus transfers active focus and activeFocusItem.
    engine.invoke(second, "forceActiveFocus", vec![]).unwrap();
    engine.flush();
    assert!(boolean(&engine, second, "activeFocus"));
    assert!(!boolean(&engine, first, "activeFocus"));
    assert_eq!(
        engine.get_property(root, "activeFocusItem").unwrap(),
        QmlValue::Object(second)
    );
    engine.dispatch_key(KEY_RETURN, "", 0);
    assert_eq!(number(&engine, root, "returns"), 1.0);

    // nextItemInFocusChain and Tab navigation follow activeFocusOnTab items.
    let next = engine.invoke(root, "nextFromFirst", vec![]).unwrap();
    assert_eq!(next, QmlValue::Object(second));
    engine.force_active_focus(first, None);
    engine.flush();
    engine.dispatch_key(KEY_TAB, "\t", 0);
    assert!(boolean(&engine, second, "activeFocus"));
    engine.dispatch_key(KEY_TAB, "\t", 0);
    assert!(boolean(&engine, third, "activeFocus"));
    engine.set_property(third, "activeFocusOnTab", false).unwrap();
    engine.force_active_focus(first, None);
    engine.flush();
    engine.dispatch_key(KEY_TAB, "\t", 0);
    assert!(boolean(&engine, second, "activeFocus"));
}

#[test]
fn keys_forward_to_and_priority() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 100
                height: 100
                property int forwarded: 0
                property int after: 0
                focus: true
                Keys.forwardTo: target
                Keys.priority: Keys.AfterItem
                Keys.onPressed: (event) => {
                    root.after += 1;
                    event.accepted = true;
                }
                Item {
                    id: target
                    Keys.enabled: true
                    Keys.priority: Keys.BeforeItem
                    Keys.onSpacePressed: (event) => {
                        root.forwarded += 1;
                        event.accepted = true;
                    }
                }
            }
            "#,
        )
        .unwrap();
    assert_eq!(number(&engine, root, "after"), 0.0);
    // The focused item has no matching before handlers; forwardTo receives it.
    engine.dispatch_key(32, " ", 0);
    assert_eq!(number(&engine, root, "forwarded"), 1.0);
    assert_eq!(number(&engine, root, "after"), 0.0);
}

#[test]
fn text_input_editing_selection_clipboard_methods_and_echo() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 300
                height: 100
                property int edited: 0
                property int accepted: 0
                property int finished: 0
                property string lastEdited: ""
                TextInput {
                    id: field
                    focus: true
                    width: 200
                    height: 30
                    maxLength: 10
                    onTextEdited: (value) => {
                        root.edited += 1;
                        root.lastEdited = value;
                    }
                    onAccepted: root.accepted += 1
                    onEditingFinished: root.finished += 1
                }
                Item { id: other; focus: false; width: 10; height: 10 }
                function selectRange(start, end) { field.select(start, end); }
                function insertAt(pos, text) { field.insert(pos, text); }
                function removeRange(start, end) { field.remove(start, end); }
                function cursorRect(pos) { return field.positionToRectangle(pos); }
            }
            "#,
        )
        .unwrap();
    let field = find_id(&engine, "field");
    assert!(boolean(&engine, field, "activeFocus"));
    assert_eq!(string(&engine, field, "text"), "");

    engine.dispatch_key(65, "a", 0);
    engine.dispatch_key(66, "b", 0);
    engine.dispatch_key(67, "c", 0);
    assert_eq!(string(&engine, field, "text"), "abc");
    assert_eq!(number(&engine, field, "cursorPosition"), 3.0);
    assert_eq!(number(&engine, root, "edited"), 3.0);
    assert_eq!(string(&engine, root, "lastEdited"), "abc");

    engine.dispatch_key(KEY_BACKSPACE, "", 0);
    assert_eq!(string(&engine, field, "text"), "ab");
    assert_eq!(number(&engine, field, "cursorPosition"), 2.0);

    // Ctrl+A selects all, Ctrl+C copies, Right collapses selection.
    engine.dispatch_key(65, "", 0x0400_0000);
    assert_eq!(number(&engine, field, "selectionStart"), 0.0);
    assert_eq!(number(&engine, field, "selectionEnd"), 2.0);
    assert_eq!(string(&engine, field, "selectedText"), "ab");
    engine.dispatch_key(67, "", 0x0400_0000);
    assert_eq!(engine.clipboard_text(), "ab");
    engine.dispatch_key(0x0100_0014, "", 0);
    assert_eq!(number(&engine, field, "cursorPosition"), 2.0);
    assert_eq!(string(&engine, field, "selectedText"), "");

    // Move to start, paste, then cut the selection.
    engine.dispatch_key(0x0100_0010, "", 0);
    engine.dispatch_key(86, "", 0x0400_0000);
    assert_eq!(string(&engine, field, "text"), "abab");
    engine.invoke(root, "selectRange", vec![QmlValue::Number(0.0), QmlValue::Number(2.0)])
        .unwrap();
    assert_eq!(string(&engine, field, "selectedText"), "ab");
    engine.invoke(field, "cut", vec![]).unwrap();
    assert_eq!(string(&engine, field, "text"), "ab");
    assert_eq!(engine.clipboard_text(), "ab");

    engine.invoke(root, "insertAt", vec![QmlValue::Number(0.0), QmlValue::String("X".into())])
        .unwrap();
    assert_eq!(string(&engine, field, "text"), "Xab");
    engine.invoke(root, "removeRange", vec![QmlValue::Number(1.0), QmlValue::Number(2.0)])
        .unwrap();
    assert_eq!(string(&engine, field, "text"), "Xb");
    engine.invoke(field, "selectAll", vec![]).unwrap();
    assert_eq!(string(&engine, field, "selectedText"), "Xb");
    engine.invoke(field, "deselect", vec![]).unwrap();
    assert_eq!(string(&engine, field, "selectedText"), "");

    let rect = engine
        .invoke(root, "cursorRect", vec![QmlValue::Number(2.0)])
        .unwrap();
    let (rx, _ry) = map_xy(rect);
    let rect0 = engine
        .invoke(root, "cursorRect", vec![QmlValue::Number(0.0)])
        .unwrap();
    let (rx0, _) = map_xy(rect0);
    assert!(rx > rx0);

    // Echo modes and displayText.
    engine.set_property(field, "echoMode", 1).unwrap();
    engine.flush();
    assert_eq!(string(&engine, field, "text"), "Xb");
    assert_eq!(string(&engine, field, "displayText"), "**");
    engine.set_property(field, "passwordCharacter", "#").unwrap();
    engine.flush();
    assert_eq!(string(&engine, field, "displayText"), "##");
    engine.set_property(field, "echoMode", 2).unwrap();
    engine.flush();
    assert_eq!(string(&engine, field, "displayText"), "");
    engine.set_property(field, "echoMode", 3).unwrap();
    engine.flush();
    assert_eq!(string(&engine, field, "displayText"), "Xb");
    engine.invoke(field, "forceActiveFocus", vec![]).unwrap();
    engine.set_active_focus_item(Some(find_id(&engine, "other")));
    engine.flush();
    assert_eq!(string(&engine, field, "displayText"), "##");
    assert_eq!(number(&engine, root, "finished"), 1.0);

    // Return emits accepted and editingFinished while focused.
    engine.set_property(field, "echoMode", 0).unwrap();
    engine.invoke(field, "forceActiveFocus", vec![]).unwrap();
    engine.dispatch_key(KEY_RETURN, "\r", 0);
    assert_eq!(number(&engine, root, "accepted"), 1.0);
    assert_eq!(number(&engine, root, "finished"), 2.0);

    // readOnly and maxLength.
    engine.set_property(field, "readOnly", true).unwrap();
    engine.dispatch_key(65, "z", 0);
    assert_eq!(string(&engine, field, "text"), "Xb");
    engine.set_property(field, "readOnly", false).unwrap();
    engine.invoke(field, "selectAll", vec![]).unwrap();
    engine.dispatch_key(65, "1234567890", 0);
    assert_eq!(string(&engine, field, "text").chars().count(), 10);
}

#[test]
fn timer_pause_restart_and_no_duplicate_triggered_on_start() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                property int ticks: 0
                Timer {
                    id: timer
                    interval: 100
                    repeat: true
                    triggeredOnStart: true
                    running: true
                    onTriggered: root.ticks += 1
                }
            }
            "#,
        )
        .unwrap();
    let timer = find_id(&engine, "timer");
    engine.flush();
    assert_eq!(number(&engine, root, "ticks"), 1.0);

    engine.tick(99.0);
    assert_eq!(number(&engine, root, "ticks"), 1.0);
    engine.tick(1.0);
    assert_eq!(number(&engine, root, "ticks"), 2.0);

    // Paused timers do not advance or trigger.
    engine.set_property(timer, "paused", true).unwrap();
    engine.tick(500.0);
    assert_eq!(number(&engine, root, "ticks"), 2.0);
    engine.set_property(timer, "paused", false).unwrap();
    engine.tick(99.0);
    assert_eq!(number(&engine, root, "ticks"), 2.0);
    engine.tick(1.0);
    assert_eq!(number(&engine, root, "ticks"), 3.0);

    engine.invoke(timer, "stop", vec![]).unwrap();
    engine.tick(500.0);
    assert_eq!(number(&engine, root, "ticks"), 3.0);

    engine.invoke(timer, "restart", vec![]).unwrap();
    engine.flush();
    assert_eq!(number(&engine, root, "ticks"), 4.0);
    engine.tick(100.0);
    assert_eq!(number(&engine, root, "ticks"), 5.0);
}

#[test]
fn contains_mapping_child_at_and_grab_to_image() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                x: 100
                y: 50
                width: 300
                height: 200
                clip: true
                Item {
                    id: child
                    x: 10
                    y: 20
                    width: 30
                    height: 40
                    scale: 2
                    property string color: "red"
                }
                Item { id: background; x: 0; y: 0; width: 5; height: 5 }
                property bool inside: child.contains(5, 6)
                property bool outside: child.contains(35, 6)
                property var toRoot: child.mapToItem(root, 5, 6)
                property var fromRoot: root.mapFromItem(child, 5, 6)
                property var toScene: child.mapToItem(null, 5, 6)
                property var hit: root.childAt(15, 25)
                property var miss: root.childAt(250, 150)
                property var grab: child.grabToImage()
                property bool grabReady: grab.ready
                property string grabUrl: grab.url
            }
            "#,
        )
        .unwrap();
    let child = find_id(&engine, "child");
    assert!(boolean(&engine, root, "inside"));
    assert!(!boolean(&engine, root, "outside"));
    let (tx, ty) = map_xy(engine.get_property(root, "toRoot").unwrap());
    assert!((tx - 20.0).abs() < 0.001);
    assert!((ty - 32.0).abs() < 0.001);
    let (fx, fy) = map_xy(engine.get_property(root, "fromRoot").unwrap());
    assert!((fx - 20.0).abs() < 0.001);
    assert!((fy - 32.0).abs() < 0.001);
    let (sx, sy) = map_xy(engine.get_property(root, "toScene").unwrap());
    assert!((sx - 120.0).abs() < 0.001);
    assert!((sy - 82.0).abs() < 0.001);
    assert_eq!(
        engine.get_property(root, "hit").unwrap(),
        QmlValue::Object(child)
    );
    assert_eq!(engine.get_property(root, "miss").unwrap(), QmlValue::Null);
    assert!(boolean(&engine, root, "grabReady"));
    assert!(!string(&engine, root, "grabUrl").is_empty());
    assert!(boolean(&engine, root, "clip"));
}

#[test]
fn state_transition_restores_with_animation_and_behaviors_apply() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 100
                states: [
                    State { name: "wide"; PropertyChanges { target: root; width: 200 } }
                ]
                transitions: [
                    Transition {
                        from: "*"
                        to: "*"
                        NumberAnimation { property: "width"; duration: 100 }
                    }
                ]
            }
            "#,
        )
        .unwrap();
    engine.set_property(root, "state", "wide").unwrap();
    engine.flush();
    assert_eq!(number(&engine, root, "width"), 100.0);
    engine.tick(50.0);
    assert!((number(&engine, root, "width") - 150.0).abs() < 0.001);
    engine.tick(50.0);
    assert_eq!(number(&engine, root, "width"), 200.0);
    // Returning to the base state animates back through the wildcard transition.
    engine.set_property(root, "state", "").unwrap();
    engine.flush();
    assert_eq!(number(&engine, root, "width"), 200.0);
    engine.tick(50.0);
    assert!((number(&engine, root, "width") - 150.0).abs() < 0.001);
    engine.tick(50.0);
    assert_eq!(number(&engine, root, "width"), 100.0);

    let mut engine = Engine::new();
    let behavior_root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 0
                states: [
                    State { name: "on"; PropertyChanges { target: root; width: 80 } }
                ]
                Behavior on width {
                    NumberAnimation { duration: 100 }
                }
            }
            "#,
        )
        .unwrap();
    engine.set_property(behavior_root, "state", "on").unwrap();
    engine.flush();
    assert_eq!(number(&engine, behavior_root, "width"), 0.0);
    engine.tick(50.0);
    assert!((number(&engine, behavior_root, "width") - 40.0).abs() < 0.001);
    engine.tick(50.0);
    assert_eq!(number(&engine, behavior_root, "width"), 80.0);
}

#[test]
fn initial_state_is_applied_and_property_changes_are_reactive() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 100
                property real targetWidth: 250
                property bool extraWide: false
                state: "wide"
                states: [
                    State {
                        name: "wide"
                        PropertyChanges {
                            target: root
                            width: root.extraWide ? 400 : root.targetWidth
                        }
                    }
                ]
                transitions: [
                    Transition {
                        to: "wide"
                        NumberAnimation { property: "width"; duration: 100 }
                    }
                ]
            }
            "#,
        )
        .unwrap();
    // Initial state application does not wait for transition ticks.
    assert_eq!(number(&engine, root, "width"), 250.0);

    engine.set_property(root, "targetWidth", 320).unwrap();
    engine.flush();
    assert_eq!(number(&engine, root, "width"), 320.0);
    engine.set_property(root, "extraWide", true).unwrap();
    engine.flush();
    assert_eq!(number(&engine, root, "width"), 400.0);
}

#[test]
fn keys_forward_to_text_input_and_active_focus_item_binding() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 200
                height: 100
                focus: true
                Keys.forwardTo: input
                property string focusText: root.activeFocusItem === input ? "input" : "other"
                TextInput {
                    id: input
                    width: 100
                    height: 20
                }
                function focusInput() { input.forceActiveFocus(); }
            }
            "#,
        )
        .unwrap();
    let input = find_id(&engine, "input");
    engine.dispatch_key(65, "a", 0);
    assert_eq!(string(&engine, input, "text"), "a");
    assert_eq!(string(&engine, root, "focusText"), "other");
    engine.invoke(root, "focusInput", vec![]).unwrap();
    engine.flush();
    assert_eq!(string(&engine, root, "focusText"), "input");
    assert!(boolean(&engine, input, "activeFocus"));
}
