use kani_runtime::{Runtime, RuntimeConfig};
use qml_runtime::{ObjectId, QmlValue};

fn find_id(runtime: &Runtime, id_name: &str) -> ObjectId {
    runtime
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            runtime
                .engine()
                .object(*id)
                .and_then(|obj| obj.id_name.as_deref())
                == Some(id_name)
        })
        .unwrap_or_else(|| panic!("id {id_name} not found"))
}

fn number(runtime: &Runtime, object: ObjectId, property: &str) -> f64 {
    runtime
        .engine()
        .get_property(object, property)
        .unwrap_or_else(|_| panic!("property {property} missing"))
        .as_f64()
        .unwrap_or_else(|| panic!("property {property} not numeric"))
}

fn string(runtime: &Runtime, object: ObjectId, property: &str) -> String {
    runtime
        .engine()
        .get_property(object, property)
        .unwrap_or_else(|_| panic!("property {property} missing"))
        .to_js_string()
}

fn boolean(runtime: &Runtime, object: ObjectId, property: &str) -> bool {
    runtime
        .engine()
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
fn window_item_properties_and_attached_layout_keys_resolution() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            PanelWindow {
                id: root
                width: 400
                height: 300
                implicitWidth: 320
                implicitHeight: 200
                visible: true
                enabled: true
                opacity: 0.8
                z: 3
                clip: true
                property int lastKey: 0
                property bool keysBefore: Keys.BeforeItem === 1
                property bool keysAfter: Keys.AfterItem === 2
                property bool layoutFill: child.Layout.fillWidth
                property real layoutPreferred: child.Layout.preferredWidth
                property bool keysEnabledValue: child.Keys.enabled
                property int keysPriorityValue: child.Keys.priority
                Rectangle {
                    id: child
                    x: 12
                    y: 8
                    width: 40
                    height: 20
                    color: "red"
                    focus: true
                    Layout.fillWidth: true
                    Layout.preferredWidth: 120
                    Keys.enabled: true
                    Keys.priority: Keys.AfterItem
                    Keys.onPressed: (event) => {
                        root.lastKey = event.key;
                        event.accepted = true;
                    }
                }
            }
            "#,
        )
        .unwrap();
    let child = find_id(&runtime, "child");
    assert_eq!(number(&runtime, root, "width"), 400.0);
    assert_eq!(number(&runtime, root, "height"), 300.0);
    assert_eq!(number(&runtime, root, "implicitWidth"), 320.0);
    assert_eq!(number(&runtime, root, "implicitHeight"), 200.0);
    assert!(boolean(&runtime, root, "visible"));
    assert!(boolean(&runtime, root, "enabled"));
    assert_eq!(number(&runtime, root, "opacity"), 0.8);
    assert_eq!(number(&runtime, root, "z"), 3.0);
    assert!(boolean(&runtime, root, "clip"));
    assert!(boolean(&runtime, root, "layoutFill"));
    assert_eq!(number(&runtime, root, "layoutPreferred"), 120.0);
    assert!(boolean(&runtime, root, "keysEnabledValue"));
    assert_eq!(number(&runtime, root, "keysPriorityValue"), 2.0);
    assert!(boolean(&runtime, root, "keysBefore"));
    assert!(boolean(&runtime, root, "keysAfter"));
    let keys_group = runtime
        .engine()
        .group_object(child, "Keys")
        .expect("Keys attached object");
    assert_eq!(
        runtime.engine().get_property(keys_group, "priority").unwrap(),
        QmlValue::Number(2.0)
    );
    let layout_group = runtime
        .engine()
        .group_object(child, "Layout")
        .expect("Layout attached object");
    assert!(runtime
        .engine()
        .get_property(layout_group, "fillWidth")
        .unwrap()
        .is_truthy());

    assert!(runtime
        .engine_mut()
        .dispatch_key(16777220, "\r", 0));
    assert_eq!(number(&runtime, root, "lastKey"), 16777220.0);
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
}

#[test]
fn runtime_geometry_helpers_and_grab_result() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            PanelWindow {
                id: root
                x: 100
                y: 50
                width: 300
                height: 200
                Rectangle {
                    id: child
                    x: 10
                    y: 20
                    width: 30
                    height: 40
                }
                Rectangle { id: other; x: 200; y: 100; width: 10; height: 10 }
                property bool inside: child.contains(5, 10)
                property bool outside: child.contains(60, 10)
                property var toRoot: child.mapToItem(root, 5, 10)
                property var fromRoot: root.mapFromItem(child, 5, 10)
                property var toScene: child.mapToItem(null, 5, 10)
                property var hit: root.childAt(15, 25)
                property var miss: root.childAt(250, 150)
                property var grab: root.grabToImage()
                property bool grabReady: grab.ready
                property string grabUrl: grab.url
                function backToChild(x, y) { return root.mapToItem(child, x, y); }
            }
            "#,
        )
        .unwrap();
    let child = find_id(&runtime, "child");
    assert!(boolean(&runtime, root, "inside"));
    assert!(!boolean(&runtime, root, "outside"));
    let (tx, ty) = map_xy(runtime.engine().get_property(root, "toRoot").unwrap());
    assert!((tx - 15.0).abs() < 0.001);
    assert!((ty - 30.0).abs() < 0.001);
    let (fx, fy) = map_xy(runtime.engine().get_property(root, "fromRoot").unwrap());
    assert!((fx - 15.0).abs() < 0.001);
    assert!((fy - 30.0).abs() < 0.001);
    let (sx, sy) = map_xy(runtime.engine().get_property(root, "toScene").unwrap());
    assert!((sx - 115.0).abs() < 0.001);
    assert!((sy - 80.0).abs() < 0.001);
    let (bx, by) = map_xy(
        runtime
            .engine_mut()
            .invoke(root, "backToChild", vec![QmlValue::Number(15.0), QmlValue::Number(30.0)])
            .unwrap(),
    );
    assert!((bx - 5.0).abs() < 0.001);
    assert!((by - 10.0).abs() < 0.001);
    assert_eq!(
        runtime.engine().get_property(root, "hit").unwrap(),
        QmlValue::Object(child)
    );
    assert_eq!(
        runtime.engine().get_property(root, "miss").unwrap(),
        QmlValue::Null
    );
    assert!(boolean(&runtime, root, "grabReady"));
    assert!(!string(&runtime, root, "grabUrl").is_empty());
}

#[test]
fn text_input_integrator_validator_mask_and_runtime_clipboard() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            Item {
                id: root
                width: 300
                height: 120
                property int accepted: 0
                property int finished: 0
                property int edited: 0
                IntValidator { id: intValidator; bottom: 1; top: 99 }
                TextInput {
                    id: field
                    focus: true
                    width: 180
                    height: 28
                    validator: intValidator
                    maxLength: 4
                    onAccepted: root.accepted += 1
                    onEditingFinished: root.finished += 1
                    onTextEdited: root.edited += 1
                }
                TextInput {
                    id: masked
                    width: 180
                    height: 28
                    inputMask: "99-99"
                }
            }
            "#,
        )
        .unwrap();
    let field = find_id(&runtime, "field");
    let masked = find_id(&runtime, "masked");
    assert!(!boolean(&runtime, field, "acceptableInput"));

    runtime.engine_mut().dispatch_key(53, "5", 0);
    assert_eq!(string(&runtime, field, "text"), "5");
    assert!(boolean(&runtime, field, "acceptableInput"));
    runtime.engine_mut().dispatch_key(65, "a", 0);
    assert_eq!(string(&runtime, field, "text"), "5");
    runtime.engine_mut().dispatch_key(57, "9", 0);
    assert_eq!(string(&runtime, field, "text"), "59");
    runtime.engine_mut().dispatch_key(57, "9", 0);
    assert_eq!(string(&runtime, field, "text"), "59");
    assert_eq!(number(&runtime, root, "edited"), 2.0);

    // Ctrl+A, Ctrl+C copy to the shared runtime clipboard; Ctrl+X clears.
    runtime.engine_mut().dispatch_key(65, "", 0x0400_0000);
    assert_eq!(string(&runtime, field, "selectedText"), "59");
    runtime.engine_mut().dispatch_key(67, "", 0x0400_0000);
    assert_eq!(runtime.clipboard_text(), "59");
    runtime.engine_mut().dispatch_key(88, "", 0x0400_0000);
    assert_eq!(string(&runtime, field, "text"), "");
    assert_eq!(runtime.clipboard_text(), "59");

    // Runtime-set clipboard is pasted into the focused TextInput.
    runtime.set_clipboard_text("7");
    runtime.engine_mut().dispatch_key(86, "", 0x0400_0000);
    assert_eq!(string(&runtime, field, "text"), "7");
    assert!(boolean(&runtime, field, "acceptableInput"));
    runtime.engine_mut().dispatch_key(16777220, "\r", 0);
    assert_eq!(number(&runtime, root, "accepted"), 1.0);
    assert_eq!(number(&runtime, root, "finished"), 1.0);

    // Input mask accepts matching characters and rejects invalid ones.
    runtime
        .engine_mut()
        .force_active_focus(masked, None);
    runtime.engine_mut().flush();
    for (key, text) in [(49, "1"), (50, "2"), (51, "3"), (52, "4")] {
        runtime.engine_mut().dispatch_key(key, text, 0);
    }
    assert_eq!(string(&runtime, masked, "text"), "12-34");
    assert!(boolean(&runtime, masked, "acceptableInput"));
    runtime.engine_mut().dispatch_key(65, "x", 0);
    assert_eq!(string(&runtime, masked, "text"), "12-34");
}

#[test]
fn runtime_state_transition_color_and_keys_focus_scope() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            Rectangle {
                id: root
                width: 300
                height: 200
                property int finished: 0
                property int escaped: 0
                property int digit: 0
                property bool sawShift: false
                state: "base"
                states: [
                    State {
                        name: "big"
                        PropertyChanges { target: box; width: 160; color: "blue" }
                    }
                ]
                transitions: [
                    Transition {
                        id: tr
                        from: "base"
                        to: "big"
                        onFinished: root.finished += 1
                        NumberAnimation { properties: "width"; duration: 100 }
                        ColorAnimation { target: box; property: "color"; duration: 100 }
                    }
                ]
                Rectangle {
                    id: box
                    x: 10
                    y: 10
                    width: 80
                    height: 40
                    color: "red"
                }
                FocusScope {
                    id: scope
                    width: 100
                    height: 100
                    activeFocusOnTab: true
                    Rectangle {
                        id: inner
                        focus: true
                        width: 20
                        height: 20
                        Keys.onEscapePressed: (event) => {
                            root.escaped += 1;
                            event.accepted = true;
                        }
                        Keys.onDigit5Pressed: (event) => {
                            root.digit += 1;
                            root.sawShift = (event.modifiers & Qt.ShiftModifier) !== 0;
                            event.accepted = true;
                        }
                    }
                }
            }
            "#,
        )
        .unwrap();
    let box_item = find_id(&runtime, "box");
    let inner = find_id(&runtime, "inner");
    let scope = find_id(&runtime, "scope");
    let tr = find_id(&runtime, "tr");
    assert_eq!(number(&runtime, root, "width"), 300.0);
    assert_eq!(number(&runtime, box_item, "width"), 80.0);
    assert_eq!(string(&runtime, box_item, "color"), "red");

    runtime.engine_mut().set_property(root, "state", "big").unwrap();
    runtime.engine_mut().flush();
    assert!(boolean(&runtime, tr, "running"));
    runtime.engine_mut().tick(50.0);
    assert!((number(&runtime, box_item, "width") - 120.0).abs() < 0.001);
    let midway = string(&runtime, box_item, "color");
    assert_ne!(midway, "red");
    assert_ne!(midway, "blue");
    runtime.engine_mut().tick(50.0);
    assert_eq!(number(&runtime, box_item, "width"), 160.0);
    assert_eq!(string(&runtime, box_item, "color"), "blue");
    assert!(!boolean(&runtime, tr, "running"));
    assert_eq!(number(&runtime, root, "finished"), 1.0);

    runtime.engine_mut().set_property(root, "state", "base").unwrap();
    runtime.engine_mut().flush();
    assert_eq!(number(&runtime, box_item, "width"), 80.0);
    assert_eq!(string(&runtime, box_item, "color"), "red");

    // FocusScope activates its focused child and exposes activeFocusItem.
    assert!(boolean(&runtime, inner, "activeFocus"));
    assert!(boolean(&runtime, scope, "activeFocus"));
    assert_eq!(
        runtime.engine().get_property(scope, "activeFocusItem").unwrap(),
        QmlValue::Object(inner)
    );
    assert_eq!(
        runtime.engine().get_property(root, "activeFocusItem").unwrap(),
        QmlValue::Object(inner)
    );
    runtime.engine_mut().dispatch_key(16777216, "", 0);
    assert_eq!(number(&runtime, root, "escaped"), 1.0);
    runtime
        .engine_mut()
        .dispatch_key(53, "5", 0x0200_0000);
    assert_eq!(number(&runtime, root, "digit"), 1.0);
    assert!(boolean(&runtime, root, "sawShift"));
}
