// SPDX-License-Identifier: AGPL-3.0-only
use kani_runtime::{InputModifiers, PointerButton, Runtime, RuntimeConfig};
use qml_runtime::ObjectId;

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

fn boolean(runtime: &Runtime, object: ObjectId, property: &str) -> bool {
    runtime
        .engine()
        .get_property(object, property)
        .unwrap_or_else(|_| panic!("property {property} missing"))
        .is_truthy()
}

fn string(runtime: &Runtime, object: ObjectId, property: &str) -> String {
    runtime
        .engine()
        .get_property(object, property)
        .unwrap_or_else(|_| panic!("property {property} missing"))
        .to_js_string()
}

fn click(runtime: &mut Runtime, x: f64, y: f64) {
    let _ = runtime
        .engine_mut()
        .tap(x, y, PointerButton::Left, InputModifiers::NONE);
}

fn no_diagnostics(runtime: &Runtime) {
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
}

#[test]
fn hit_testing_z_clip_visibility_disabled_anchors_and_transforms() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime
        .load_str(
            r##"
            import QtQuick
            Rectangle {
                id: root
                width: 360; height: 240
                property int under: 0; property int over: 0
                property int hidden: 0; property int disabled: 0; property int clipped: 0
                property int rotated: 0; property int anchored: 0
                MouseArea { id: underArea; x: 0; y: 0; width: 120; height: 120; onClicked: root.under++ }
                MouseArea { id: overArea; x: 60; y: 60; width: 100; height: 100; onClicked: root.over++ }
                MouseArea { id: hiddenArea; x: 0; y: 0; width: 300; height: 200; visible: false; onClicked: root.hidden++ }
                MouseArea { id: disabledArea; enabled: false; x: 0; y: 0; width: 120; height: 120; onClicked: root.disabled++ }
                Item {
                    x: 240; y: 0; width: 40; height: 40; clip: true
                    MouseArea { id: clippedArea; x: 20; y: 0; width: 60; height: 40; onClicked: root.clipped++ }
                }
                MouseArea {
                    id: rotatedArea
                    x: 200; y: 100; width: 40; height: 80
                    rotation: 90; transformOrigin: Item.Center
                    onClicked: root.rotated++
                }
                Rectangle {
                    id: anchoredParent
                    x: 20; y: 140; width: 80; height: 50
                    MouseArea { id: anchoredArea; anchors.fill: parent; onClicked: root.anchored++ }
                }
            }
            "##,
        )
        .unwrap();
    no_diagnostics(&runtime);
    let root = runtime.root().unwrap();
    let _under = find_id(&runtime, "underArea");
    let _over = find_id(&runtime, "overArea");
    let _hidden = find_id(&runtime, "hiddenArea");
    let _disabled = find_id(&runtime, "disabledArea");
    let _clipped = find_id(&runtime, "clippedArea");
    let _rotated = find_id(&runtime, "rotatedArea");
    let _anchored = find_id(&runtime, "anchoredArea");

    // Overlapping: topmost wins.
    click(&mut runtime, 80.0, 80.0);
    assert_eq!(number(&runtime, root, "over"), 1.0);
    assert_eq!(number(&runtime, root, "under"), 0.0);
    // Outside over, inside under.
    click(&mut runtime, 20.0, 20.0);
    assert_eq!(number(&runtime, root, "under"), 1.0);

    // Hidden and disabled MouseAreas are skipped (disabled parent blocks all).
    click(&mut runtime, 5.0, 5.0);
    assert_eq!(number(&runtime, root, "hidden"), 0.0);
    assert_eq!(number(&runtime, root, "disabled"), 0.0);

    // Clipped child can be hit only inside its clipping parent.
    click(&mut runtime, 265.0, 20.0);
    assert_eq!(number(&runtime, root, "clipped"), 1.0);
    click(&mut runtime, 310.0, 20.0);
    assert_eq!(number(&runtime, root, "clipped"), 1.0); // x=310 is outside root width 360? still inside root; clipped area local x=70, parent clip local x=70>40, should not hit
    // Wait: click at 310 hits root only; clipped must stay 1.
    assert_eq!(number(&runtime, root, "clipped"), 1.0);

    // Rotated 40x80 around center (220,140) spans world x 180..260, y 120..160.
    click(&mut runtime, 190.0, 140.0);
    assert_eq!(number(&runtime, root, "rotated"), 1.0);
    click(&mut runtime, 205.0, 105.0);
    assert_eq!(number(&runtime, root, "rotated"), 1.0);

    // Anchors.fill geometry is resolved before hit testing.
    click(&mut runtime, 60.0, 165.0);
    assert_eq!(number(&runtime, root, "anchored"), 1.0);
    click(&mut runtime, 60.0, 200.0);
    assert_eq!(number(&runtime, root, "anchored"), 1.0); // y=200 is outside anchoredParent (140..190)
}

#[test]
fn mouse_area_click_double_hover_wheel_drag_and_propagation() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime
        .load_str(
            r##"
            import QtQuick
            Rectangle {
                id: root
                width: 420; height: 320
                property int pressed: 0; property int released: 0
                property int clicked: 0; property int dbl: 0
                property int entered: 0; property int exited: 0; property int moved: 0
                property int wheelX: 0; property int wheelY: 0
                property real clickX: -1; property real clickY: -1
                property int rightClicked: 0
                property int dragStarted: 0; property int dragUpdated: 0; property int dragFinished: 0
                property int lowerClicked: 0
                MouseArea {
                    id: area
                    z: 1
                    x: 20; y: 20; width: 120; height: 120
                    hoverEnabled: true
                    acceptedButtons: Qt.LeftButton | Qt.RightButton
                    propagateComposedEvents: true
                    onPressed: (mouse) => root.pressed++
                    onReleased: (mouse) => root.released++
                    onClicked: (mouse) => {
                        root.clicked++;
                        root.clickX = mouse.x;
                        root.clickY = mouse.y;
                        mouse.accepted = false;
                    }
                    onDoubleClicked: root.dbl++
                    onEntered: root.entered++
                    onExited: root.exited++
                    onPositionChanged: root.moved++
                    onWheel: (wheel) => {
                        root.wheelX = wheel.angleDelta.x;
                        root.wheelY = wheel.angleDelta.y;
                    }
                    onDragStarted: root.dragStarted++
                    onDragUpdated: root.dragUpdated++
                    onDragFinished: root.dragFinished++
                    drag.target: box
                    drag.axis: Drag.XAxis
                    drag.threshold: 5
                }
                MouseArea {
                    id: lower
                    x: 20; y: 20; width: 120; height: 120
                    onClicked: root.lowerClicked++
                }
                Rectangle { id: box; x: 260; y: 20; width: 50; height: 50; color: "red" }
            }
            "##,
        )
        .unwrap();
    no_diagnostics(&runtime);
    let root = runtime.root().unwrap();
    let area = find_id(&runtime, "area");
    let drag_box = find_id(&runtime, "box");

    // Hover enter, move, leave.
    assert!(runtime.engine_mut().hover(30.0, 30.0));
    assert!(boolean(&runtime, area, "containsMouse"));
    assert_eq!(number(&runtime, root, "entered"), 1.0);
    runtime.engine_mut().hover(40.0, 35.0);
    assert!(number(&runtime, root, "moved") >= 1.0);
    runtime.engine_mut().hover(300.0, 300.0);
    assert!(!boolean(&runtime, area, "containsMouse"));
    assert_eq!(number(&runtime, root, "exited"), 1.0);

    // Click with coordinate mapping.
    click(&mut runtime, 50.0, 60.0);
    assert_eq!(number(&runtime, root, "pressed"), 1.0);
    assert_eq!(number(&runtime, root, "released"), 1.0);
    assert_eq!(number(&runtime, root, "clicked"), 1.0);
    assert_eq!(number(&runtime, root, "clickX"), 30.0);
    assert_eq!(number(&runtime, root, "clickY"), 40.0);
    // propagateComposedEvents forwards clicked to the MouseArea below.
    assert_eq!(number(&runtime, root, "lowerClicked"), 1.0);
    assert!(!boolean(&runtime, area, "pressed"));
    assert!(!boolean(&runtime, area, "containsPress"));

    // Double click within time/distance.
    runtime.engine_mut().tick(100.0);
    click(&mut runtime, 51.0, 60.0);
    assert_eq!(number(&runtime, root, "dbl"), 1.0);

    // Right button accepted.
    runtime
        .engine_mut()
        .tap(50.0, 60.0, PointerButton::Right, InputModifiers::NONE);
    assert_eq!(number(&runtime, root, "clicked"), 3.0);

    // Wheel reaches MouseArea with delta values.
    assert!(runtime
        .engine_mut()
        .wheel(50.0, 60.0, 12.0, -240.0, InputModifiers::NONE));
    assert_eq!(number(&runtime, root, "wheelX"), 12.0);
    assert_eq!(number(&runtime, root, "wheelY"), -240.0);

    // Drag threshold + horizontal axis lock moves the target item.
    assert!(runtime.engine_mut().mouse_press_in(
        None,
        50.0,
        60.0,
        PointerButton::Left,
        InputModifiers::NONE
    ));
    assert!(runtime.engine_mut().mouse_move_in(
        None,
        52.0,
        62.0,
        1,
        InputModifiers::NONE
    ));
    assert_eq!(number(&runtime, drag_box, "x"), 260.0);
    assert_eq!(number(&runtime, root, "dragStarted"), 0.0);
    assert!(runtime.engine_mut().mouse_move_in(
        None,
        80.0,
        90.0,
        1,
        InputModifiers::NONE
    ));
    assert!(number(&runtime, root, "dragStarted") >= 1.0);
    assert!(number(&runtime, root, "dragUpdated") >= 1.0);
    assert_eq!(number(&runtime, drag_box, "x"), 290.0);
    assert_eq!(number(&runtime, drag_box, "y"), 20.0);
    assert!(runtime.engine_mut().mouse_release_in(
        None,
        80.0,
        90.0,
        PointerButton::Left,
        InputModifiers::NONE
    ));
    assert_eq!(number(&runtime, root, "dragFinished"), 1.0);
}

#[test]
fn pointer_handlers_tap_point_drag_hover_wheel() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime
        .load_str(
            r##"
            import QtQuick
            Rectangle {
                id: root
                width: 360; height: 240
                property int pressed: 0; property int tapped: 0; property int longPressed: 0
                property int pointPressed: 0; property int pointMoves: 0
                property int hovered: 0; property int wheeled: 0
                property int dragStarted: 0; property int dragFinished: 0
                property int dragMoves: 0
                Item {
                    id: gestureArea
                    x: 10; y: 10; width: 120; height: 120
                    TapHandler {
                        id: tap
                        onPressed: root.pressed++
                        onTapped: root.tapped++
                        onLongPressed: root.longPressed++
                    }
                    PointHandler {
                        id: point
                        onPressed: root.pointPressed++
                        onPointChanged: root.pointMoves++
                    }
                    HoverHandler {
                        id: hover
                        onHoveredChanged: { if (hovered) root.hovered++ }
                    }
                    WheelHandler {
                        id: wheel
                        onWheel: root.wheeled++
                    }
                }
                Item {
                    id: dragItem
                    x: 200; y: 10; width: 80; height: 80
                    property real startX: 200
                    DragHandler {
                        id: drag
                        dragThreshold: 5
                        onDragStarted: root.dragStarted++
                        onDragFinished: root.dragFinished++
                        onDragUpdated: root.dragMoves++
                    }
                }
            }
            "##,
        )
        .unwrap();
    no_diagnostics(&runtime);
    let root = runtime.root().unwrap();
    let gesture = find_id(&runtime, "gestureArea");
    let drag_item = find_id(&runtime, "dragItem");

    assert!(runtime.engine_mut().hover(30.0, 30.0));
    assert!(number(&runtime, root, "hovered") >= 1.0);

    // Tap.
    assert!(runtime.engine_mut().tap(40.0, 50.0, PointerButton::Left, InputModifiers::NONE));
    assert_eq!(number(&runtime, root, "pressed"), 1.0);
    assert_eq!(number(&runtime, root, "tapped"), 1.0);
    assert_eq!(number(&runtime, root, "pointPressed"), 1.0);
    assert!(number(&runtime, root, "pointMoves") >= 1.0);
    assert!(!boolean(&runtime, find_id(&runtime, "tap"), "pressed"));
    assert!(!boolean(&runtime, find_id(&runtime, "point"), "active"));

    // Long press.
    assert!(runtime.engine_mut().mouse_press(
        40.0,
        50.0,
        PointerButton::Left,
        InputModifiers::NONE
    ));
    runtime.engine_mut().tick(600.0);
    assert!(runtime.engine_mut().mouse_release(
        40.0,
        50.0,
        PointerButton::Left,
        InputModifiers::NONE
    ));
    assert_eq!(number(&runtime, root, "longPressed"), 1.0);
    assert_eq!(number(&runtime, root, "tapped"), 1.0);

    // WheelHandler.
    assert!(runtime
        .engine_mut()
        .wheel(30.0, 30.0, 0.0, 120.0, InputModifiers::NONE));
    assert_eq!(number(&runtime, root, "wheeled"), 1.0);

    // DragHandler moves its parent item.
    assert!(runtime.engine_mut().mouse_press(
        220.0,
        30.0,
        PointerButton::Left,
        InputModifiers::NONE
    ));
    assert!(runtime.engine_mut().mouse_move(
        240.0,
        30.0,
        1,
        InputModifiers::NONE
    ));
    assert!(number(&runtime, root, "dragStarted") >= 1.0);
    assert!(number(&runtime, root, "dragMoves") >= 1.0);
    assert!((number(&runtime, drag_item, "x") - 220.0).abs() < 0.01);
    assert!(runtime.engine_mut().mouse_release(
        240.0,
        30.0,
        PointerButton::Left,
        InputModifiers::NONE
    ));
    assert_eq!(number(&runtime, root, "dragFinished"), 1.0);
    let _ = gesture;
}

#[test]
fn shortcut_activation_respects_sequence_modifiers_and_enabled() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime
        .load_str(
            r##"
            import QtQuick
            Rectangle {
                id: root
                width: 200; height: 200
                property int ctrlQ: 0; property int altF4: 0; property int metaK: 0
                property int disabled: 0; property int ctrlShiftZ: 0
                Shortcut { sequence: "Ctrl+Q"; onActivated: root.ctrlQ++ }
                Shortcut { sequence: "Alt+F4"; onActivated: root.altF4++ }
                Shortcut { sequence: "Meta+K"; onActivated: root.metaK++ }
                Shortcut { sequence: "Ctrl+Shift+Z"; onActivated: root.ctrlShiftZ++ }
                Shortcut { sequence: "Ctrl+E"; enabled: false; onActivated: root.disabled++ }
            }
            "##,
        )
        .unwrap();
    no_diagnostics(&runtime);
    let root = runtime.root().unwrap();
    assert!(runtime
        .engine_mut()
        .key_press_with_modifiers('Q' as u32, "q", InputModifiers::CTRL));
    assert_eq!(number(&runtime, root, "ctrlQ"), 1.0);
    assert!(runtime
        .engine_mut()
        .key_press_with_modifiers(0x0100_0033, "", InputModifiers::ALT));
    assert_eq!(number(&runtime, root, "altF4"), 1.0);
    assert!(runtime
        .engine_mut()
        .key_press_with_modifiers('K' as u32, "k", InputModifiers::META));
    assert_eq!(number(&runtime, root, "metaK"), 1.0);
    assert!(runtime.engine_mut().key_press_with_modifiers(
        'Z' as u32,
        "Z",
        InputModifiers::CTRL | InputModifiers::SHIFT
    ));
    assert_eq!(number(&runtime, root, "ctrlShiftZ"), 1.0);
    assert!(!runtime
        .engine_mut()
        .key_press_with_modifiers('E' as u32, "e", InputModifiers::CTRL));
    assert_eq!(number(&runtime, root, "disabled"), 0.0);
    // Wrong modifiers do not trigger.
    assert!(!runtime
        .engine_mut()
        .key_press_with_modifiers('Q' as u32, "q", InputModifiers::NONE));
    assert_eq!(number(&runtime, root, "ctrlQ"), 1.0);
}

#[test]
fn text_input_and_controls_are_interactive() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime
        .load_str(
            r##"
            import QtQuick
            import QtQuick.Controls
            Rectangle {
                id: root
                width: 480; height: 360
                property int btnPressed: 0; property int btnClicks: 0
                property int checkToggles: 0; property int switchToggles: 0
                property int sliderMoves: 0; property int fieldAccepted: 0
                property int comboActivated: -1; property int delegateClicks: 0
                property int entryEdited: 0; property string entryText: ""
                Button {
                    id: button; x: 10; y: 10; width: 100; height: 40; text: "Go"
                    onPressed: root.btnPressed++
                    onClicked: root.btnClicks++
                }
                CheckBox {
                    id: check; x: 10; y: 60; width: 100; height: 30; text: "Check"
                    onToggled: root.checkToggles++
                }
                RadioButton { id: radio1; x: 120; y: 60; width: 100; height: 30; text: "R1"; checked: true }
                RadioButton { id: radio2; x: 230; y: 60; width: 100; height: 30; text: "R2" }
                Switch {
                    id: sw; x: 10; y: 100; width: 100; height: 30; text: "Switch"
                    onToggled: root.switchToggles++
                }
                Slider {
                    id: slider; x: 10; y: 140; width: 100; height: 24
                    from: 0; to: 10; stepSize: 1; value: 5
                    onMoved: root.sliderMoves++
                }
                TextField {
                    id: field; x: 10; y: 180; width: 140; height: 32; text: "hi"
                    onAccepted: root.fieldAccepted++
                }
                ComboBox {
                    id: combo; x: 10; y: 230; width: 140; height: 32
                    model: ["Alpha", "Beta", "Gamma"]
                    onActivated: (index) => root.comboActivated = index
                }
                ItemDelegate {
                    id: delegate; x: 180; y: 10; width: 100; height: 32; text: "Item"
                    onClicked: root.delegateClicks++
                }
                TextInput {
                    id: entry; x: 180; y: 180; width: 140; height: 32
                    onTextEdited: { root.entryEdited++; root.entryText = text; }
                }
            }
            "##,
        )
        .unwrap();
    no_diagnostics(&runtime);
    let root = runtime.root().unwrap();
    let button = find_id(&runtime, "button");
    let check = find_id(&runtime, "check");
    let radio1 = find_id(&runtime, "radio1");
    let radio2 = find_id(&runtime, "radio2");
    let sw = find_id(&runtime, "sw");
    let slider = find_id(&runtime, "slider");
    let field = find_id(&runtime, "field");
    let combo = find_id(&runtime, "combo");
    let _delegate = find_id(&runtime, "delegate");
    let entry = find_id(&runtime, "entry");

    click(&mut runtime, 40.0, 25.0);
    assert_eq!(number(&runtime, root, "btnPressed"), 1.0);
    assert_eq!(number(&runtime, root, "btnClicks"), 1.0);
    // Keyboard activation of the focused button.
    assert!(runtime.engine_mut().key_press_with_modifiers(32, " ", InputModifiers::NONE));
    assert_eq!(number(&runtime, root, "btnClicks"), 2.0);

    click(&mut runtime, 40.0, 70.0);
    assert!(boolean(&runtime, check, "checked"));
    assert_eq!(number(&runtime, root, "checkToggles"), 1.0);

    click(&mut runtime, 260.0, 70.0);
    assert!(boolean(&runtime, radio2, "checked"));
    assert!(!boolean(&runtime, radio1, "checked"));

    click(&mut runtime, 40.0, 110.0);
    assert!(boolean(&runtime, sw, "checked"));
    assert_eq!(number(&runtime, root, "switchToggles"), 1.0);

    click(&mut runtime, 90.0, 150.0); // local x=80 of 100 => value 8
    assert!((number(&runtime, slider, "value") - 8.0).abs() < 0.01);
    assert!(number(&runtime, root, "sliderMoves") >= 1.0);
    assert!(runtime.engine_mut().key_press_with_modifiers(0x0100_0012, "", InputModifiers::NONE));
    assert!((number(&runtime, slider, "value") - 7.0).abs() < 0.01);

    click(&mut runtime, 130.0, 195.0);
    assert!(boolean(&runtime, field, "activeFocus"));
    assert!(runtime.engine_mut().key_press_with_modifiers('!' as u32, "!", InputModifiers::NONE));
    assert_eq!(string(&runtime, field, "text"), "hi!");
    assert!(runtime.engine_mut().key_press_with_modifiers(0x0100_0004, "", InputModifiers::NONE));
    assert_eq!(number(&runtime, root, "fieldAccepted"), 1.0);

    click(&mut runtime, 40.0, 245.0);
    assert_eq!(number(&runtime, combo, "currentIndex"), 1.0);
    assert_eq!(number(&runtime, root, "comboActivated"), 1.0);

    click(&mut runtime, 200.0, 25.0);
    assert_eq!(number(&runtime, root, "delegateClicks"), 1.0);

    click(&mut runtime, 200.0, 195.0);
    assert!(boolean(&runtime, entry, "activeFocus"));
    assert!(runtime.engine_mut().key_press_with_modifiers('a' as u32, "a", InputModifiers::NONE));
    assert_eq!(string(&runtime, entry, "text"), "a");
    assert_eq!(number(&runtime, root, "entryEdited"), 1.0);
    assert_eq!(string(&runtime, root, "entryText"), "a");
    let _ = button;
}
