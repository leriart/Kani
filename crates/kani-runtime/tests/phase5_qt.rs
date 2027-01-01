use std::collections::BTreeMap;
use std::path::PathBuf;

use kani_runtime::{DialogBackend, DialogFontSelection, Runtime, RuntimeConfig};
use qml_runtime::{ObjectId, QmlValue, Severity};

fn find_id(runtime: &Runtime, name: &str) -> ObjectId {
    runtime
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            runtime
                .engine()
                .object(*id)
                .and_then(|obj| obj.id_name.as_deref())
                == Some(name)
        })
        .unwrap_or_else(|| panic!("id {name} not found"))
}


fn number(runtime: &Runtime, object: ObjectId, name: &str) -> f64 {
    runtime
        .engine()
        .get_property(object, name)
        .unwrap_or_else(|e| panic!("property {name}: {e}"))
        .as_f64()
        .unwrap_or_else(|| panic!("property {name} not numeric"))
}

fn boolean(runtime: &Runtime, object: ObjectId, name: &str) -> bool {
    runtime
        .engine()
        .get_property(object, name)
        .unwrap_or_else(|e| panic!("property {name}: {e}"))
        .is_truthy()
}

fn text(runtime: &Runtime, object: ObjectId, name: &str) -> String {
    runtime
        .engine()
        .get_property(object, name)
        .unwrap_or_else(|e| panic!("property {name}: {e}"))
        .to_js_string()
}

fn map(runtime: &Runtime, object: ObjectId, name: &str) -> BTreeMap<String, QmlValue> {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::Map(value) => value,
        other => panic!("expected map for {name}, got {other:?}"),
    }
}

fn invoke(runtime: &mut Runtime, object: ObjectId, method: &str, args: &[QmlValue]) -> QmlValue {
    let value = runtime
        .engine_mut()
        .invoke(object, method, args.to_vec())
        .unwrap_or_else(|e| panic!("invoke {method}: {e}"));
    runtime.engine_mut().flush();
    value
}

fn no_diagnostics(runtime: &Runtime) {
    assert!(
        runtime.diagnostics().is_empty(),
        "{:?}",
        runtime.diagnostics()
    );
}

#[test]
fn controls_surface_properties_signals_methods_and_enums() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime
        .load_str(
            r##"
            import QtQuick
            import QtQuick.Controls
            ApplicationWindow {
                id: root
                width: 420; height: 320
                visible: true
                title: "Controls"
                property int clicked: 0
                property int pressedSignals: 0
                property int toggledSignals: 0
                property int movedSignals: 0
                property int pressedChanges: 0
                property int fieldAccepted: 0
                property int delegateClicked: 0
                property int itemTriggered: 0
                property int menuOpened: 0
                property int menuClosed: 0
                property int popupOpened: 0
                property int popupClosed: 0
                property int dialogAccepted: 0
                property int dialogRejected: 0
                property int dialogClosed: 0
                property int comboActivated: -1
                property int enumSum: TextField.Password + Slider.SnapAlways + Dialog.Accepted + ScrollBar.AlwaysOn + ToolBar.Header
                header: ToolBar { id: headerBar; position: ToolBar.Header }
                footer: ToolBar { id: footerBar; position: ToolBar.Footer }
                Button {
                    id: button
                    text: "Go"
                    checkable: true
                    implicitWidth: 120; implicitHeight: 36
                    padding: 8
                    background: Rectangle { color: "red" }
                    contentItem: Label { id: buttonLabel; text: button.text }
                    onClicked: root.clicked++
                    onPressed: root.pressedSignals++
                    onToggled: root.toggledSignals++
                }
                ToolButton { id: tool; text: "T"; flat: true }
                CheckBox { id: check; text: "Check"; checked: false }
                RadioButton { id: radio1; text: "R1"; checked: true }
                RadioButton { id: radio2; text: "R2" }
                Switch { id: sw; text: "Switch" }
                Label { id: label; text: "Hello"; padding: 4; color: "#112233" }
                Slider {
                    id: slider
                    from: 0; to: 10; stepSize: 1; value: 5
                    onMoved: root.movedSignals++
                    onPressedChanged: root.pressedChanges++
                }
                ProgressBar { id: progress; from: 0; to: 1; value: 0.5 }
                TextField {
                    id: field
                    text: "ab"; maxLength: 3; echoMode: TextField.Password
                    focus: true
                    onAccepted: root.fieldAccepted++
                }
                TextArea { id: area; text: "multi"; wrapMode: TextArea.WordWrap }
                ScrollView { id: scrollView; width: 100; height: 80; contentWidth: 200; contentHeight: 300 }
                ScrollBar { id: scrollBar; orientation: Qt.Vertical; policy: ScrollBar.AlwaysOn; size: 0.5; position: 0.25 }
                ItemDelegate { id: delegate; text: "Item"; onClicked: root.delegateClicked++ }
                TabBar {
                    id: tabs
                    TabButton { id: tab0; text: "One" }
                    TabButton { id: tab1; text: "Two" }
                }
                StackView { id: stack; initialItem: page1 }
                Page {
                    id: page1
                    title: "Page 1"
                    header: ToolBar { id: pageHeader }
                    footer: ToolBar { id: pageFooter }
                }
                Page { id: page2; title: "Page 2" }
                PageIndicator { id: indicator; count: 3; currentIndex: 1 }
                Pane { id: pane; padding: 6; contentItem: Item { id: paneContent } }
                Frame { id: frame; padding: 4 }
                BusyIndicator { id: busy; running: true }
                Menu {
                    id: menu
                    title: "Menu"
                    MenuItem { id: item1; text: "Item 1"; onTriggered: root.itemTriggered++ }
                    MenuSeparator { id: separator }
                    MenuItem { id: item2; text: "Item 2"; checkable: true }
                    onOpened: root.menuOpened++
                    onClosed: root.menuClosed++
                }
                Popup {
                    id: popup
                    width: 100; height: 60
                    onOpened: root.popupOpened++
                    onClosed: root.popupClosed++
                }
                Dialog {
                    id: dialog
                    title: "Dialog"
                    onAccepted: root.dialogAccepted++
                    onRejected: root.dialogRejected++
                    onClosed: root.dialogClosed++
                }
                ComboBox {
                    id: combo
                    model: ["Alpha", "Beta", "Gamma"]
                    onActivated: root.comboActivated = index
                }
            }
            "##,
        )
        .unwrap();
    no_diagnostics(&runtime);
    let root = runtime.root().unwrap();
    assert_eq!(text(&runtime, root, "title"), "Controls");
    assert!(boolean(&runtime, root, "visible"));
    assert_eq!(number(&runtime, root, "enumSum"), 1.0 + 1.0 + 1.0 + 2.0 + 0.0);

    let button = find_id(&runtime, "button");
    assert_eq!(text(&runtime, button, "text"), "Go");
    assert_eq!(number(&runtime, button, "implicitWidth"), 120.0);
    assert_eq!(number(&runtime, button, "padding"), 8.0);
    assert!(boolean(&runtime, button, "checkable"));
    let background = runtime.engine().get_property(button, "background").unwrap();
    assert!(matches!(background, QmlValue::Object(_)));
    let content = runtime.engine().get_property(button, "contentItem").unwrap();
    assert!(matches!(content, QmlValue::Object(_)));
    assert!(runtime.engine().get_property(find_id(&runtime, "buttonLabel"), "text").is_ok());

    invoke(&mut runtime, button, "click", &[]);
    assert!(boolean(&runtime, button, "checked"));
    assert_eq!(number(&runtime, root, "clicked"), 1.0);
    assert_eq!(number(&runtime, root, "pressedSignals"), 1.0);
    assert_eq!(number(&runtime, root, "toggledSignals"), 1.0);
    invoke(&mut runtime, button, "toggle", &[]);
    assert!(!boolean(&runtime, button, "checked"));
    assert_eq!(number(&runtime, root, "toggledSignals"), 2.0);
    invoke(&mut runtime, button, "press", &[]);
    assert!(boolean(&runtime, button, "pressed"));
    invoke(&mut runtime, button, "release", &[]);
    assert!(!boolean(&runtime, button, "pressed"));

    let check = find_id(&runtime, "check");
    invoke(&mut runtime, check, "click", &[]);
    assert!(boolean(&runtime, check, "checked"));
    assert_eq!(number(&runtime, check, "checkState"), 2.0);
    let radio1 = find_id(&runtime, "radio1");
    let radio2 = find_id(&runtime, "radio2");
    invariant_radio(&mut runtime, radio2);
    assert!(boolean(&runtime, radio2, "checked"));
    assert!(!boolean(&runtime, radio1, "checked"));
    let sw = find_id(&runtime, "sw");
    invoke(&mut runtime, sw, "toggle", &[]);
    assert!(boolean(&runtime, sw, "checked"));
    assert_eq!(number(&runtime, sw, "position"), 1.0);

    let slider = find_id(&runtime, "slider");
    assert_eq!(number(&runtime, slider, "value"), 5.0);
    assert_eq!(number(&runtime, slider, "from"), 0.0);
    assert_eq!(number(&runtime, slider, "to"), 10.0);
    assert_eq!(number(&runtime, slider, "stepSize"), 1.0);
    runtime
        .engine_mut()
        .set_property(slider, "value", QmlValue::Number(6.4))
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(number(&runtime, slider, "value"), 6.0);
    let moved_before = number(&runtime, root, "movedSignals");
    invoke(&mut runtime, slider, "increase", &[]);
    assert_eq!(number(&runtime, slider, "value"), 7.0);
    assert!(number(&runtime, root, "movedSignals") > moved_before);
    runtime
        .engine_mut()
        .set_property(slider, "value", QmlValue::Number(99.0))
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(number(&runtime, slider, "value"), 10.0);
    runtime
        .engine_mut()
        .set_property(slider, "pressed", QmlValue::Bool(true))
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(number(&runtime, root, "pressedChanges"), 1.0);

    let progress = find_id(&runtime, "progress");
    assert_eq!(number(&runtime, progress, "position"), 0.5);
    runtime
        .engine_mut()
        .set_property(progress, "value", QmlValue::Number(2.0))
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(number(&runtime, progress, "value"), 1.0);
    assert_eq!(number(&runtime, progress, "position"), 1.0);

    let field = find_id(&runtime, "field");
    assert_eq!(number(&runtime, field, "echoMode"), 1.0);
    assert!(boolean(&runtime, field, "acceptableInput"));
    assert_eq!(text(&runtime, field, "displayText"), "••");
    runtime
        .engine_mut()
        .set_property(field, "text", QmlValue::String("abcd".into()))
        .unwrap();
    runtime.engine_mut().flush();
    assert!(!boolean(&runtime, field, "acceptableInput"));
    assert_eq!(number(&runtime, field, "length"), 4.0);
    invoke(&mut runtime, field, "clear", &[]);
    assert_eq!(text(&runtime, field, "text"), "");
    assert!(boolean(&runtime, field, "acceptableInput"));
    assert!(runtime.engine_mut().dispatch_key(16777220, "\r", 0));
    runtime.engine_mut().flush();
    assert_eq!(number(&runtime, root, "fieldAccepted"), 1.0);
    let area = find_id(&runtime, "area");
    assert_eq!(text(&runtime, area, "text"), "multi");

    let delegate = find_id(&runtime, "delegate");
    invoke(&mut runtime, delegate, "click", &[]);
    assert_eq!(number(&runtime, root, "delegateClicked"), 1.0);

    let tabs = find_id(&runtime, "tabs");
    assert_eq!(number(&runtime, tabs, "count"), 2.0);
    assert_eq!(number(&runtime, tabs, "currentIndex"), 0.0);
    let tab1 = find_id(&runtime, "tab1");
    invoke(&mut runtime, tab1, "click", &[]);
    assert_eq!(number(&runtime, tabs, "currentIndex"), 1.0);
    assert!(boolean(&runtime, tab1, "checked"));
    assert!(!boolean(&runtime, find_id(&runtime, "tab0"), "checked"));

    let stack = find_id(&runtime, "stack");
    let page1 = find_id(&runtime, "page1");
    let page2 = find_id(&runtime, "page2");
    assert_eq!(number(&runtime, stack, "depth"), 1.0);
    assert_eq!(
        runtime.engine().get_property(stack, "currentItem").unwrap(),
        QmlValue::Object(page1)
    );
    invoke(&mut runtime, stack, "push", &[QmlValue::Object(page2)]);
    assert_eq!(number(&runtime, stack, "depth"), 2.0);
    assert_eq!(
        runtime.engine().get_property(stack, "currentItem").unwrap(),
        QmlValue::Object(page2)
    );
    invoke(&mut runtime, stack, "pop", &[]);
    assert_eq!(number(&runtime, stack, "depth"), 1.0);
    assert_eq!(
        runtime.engine().get_property(stack, "currentItem").unwrap(),
        QmlValue::Object(page1)
    );

    let indicator = find_id(&runtime, "indicator");
    assert_eq!(number(&runtime, indicator, "count"), 3.0);
    invoke(&mut runtime, indicator, "setCurrentIndex", &[QmlValue::Number(2.0)]);
    assert_eq!(number(&runtime, indicator, "currentIndex"), 2.0);
    let pane = find_id(&runtime, "pane");
    assert_eq!(number(&runtime, pane, "padding"), 6.0);
    assert!(matches!(
        runtime.engine().get_property(pane, "contentItem").unwrap(),
        QmlValue::Object(_)
    ));
    assert!(boolean(&runtime, find_id(&runtime, "busy"), "running"));

    let menu = find_id(&runtime, "menu");
    assert_eq!(number(&runtime, menu, "count"), 3.0);
    invoke(&mut runtime, menu, "open", &[]);
    assert!(boolean(&runtime, menu, "open"));
    assert_eq!(number(&runtime, root, "menuOpened"), 1.0);
    let item1 = find_id(&runtime, "item1");
    invoke(&mut runtime, item1, "trigger", &[]);
    assert_eq!(number(&runtime, root, "itemTriggered"), 1.0);
    invoke(&mut runtime, menu, "close", &[]);
    assert!(!boolean(&runtime, menu, "open"));
    assert_eq!(number(&runtime, root, "menuClosed"), 1.0);

    let popup = find_id(&runtime, "popup");
    invoke(&mut runtime, popup, "open", &[]);
    assert!(boolean(&runtime, popup, "visible"));
    assert_eq!(number(&runtime, root, "popupOpened"), 1.0);
    invoke(&mut runtime, popup, "close", &[]);
    assert!(!boolean(&runtime, popup, "visible"));
    assert_eq!(number(&runtime, root, "popupClosed"), 1.0);

    let dialog = find_id(&runtime, "dialog");
    invoke(&mut runtime, dialog, "open", &[]);
    assert!(boolean(&runtime, dialog, "visible"));
    invoke(&mut runtime, dialog, "accept", &[]);
    assert_eq!(number(&runtime, root, "dialogAccepted"), 1.0);
    assert_eq!(number(&runtime, dialog, "result"), 1.0);
    assert!(!boolean(&runtime, dialog, "visible"));
    assert!(number(&runtime, root, "dialogClosed") >= 1.0);
    invoke(&mut runtime, dialog, "open", &[]);
    invoke(&mut runtime, dialog, "reject", &[]);
    assert_eq!(number(&runtime, root, "dialogRejected"), 1.0);
    assert_eq!(number(&runtime, dialog, "result"), 0.0);

    let combo = find_id(&runtime, "combo");
    assert_eq!(number(&runtime, combo, "count"), 3.0);
    assert_eq!(text(&runtime, combo, "currentText"), "Alpha");
    invoke(&mut runtime, combo, "select", &[QmlValue::Number(1.0)]);
    assert_eq!(number(&runtime, combo, "currentIndex"), 1.0);
    assert_eq!(text(&runtime, combo, "currentText"), "Beta");
    assert_eq!(number(&runtime, root, "comboActivated"), 1.0);
    assert_eq!(
        invoke(&mut runtime, combo, "indexOf", &[QmlValue::String("Gamma".into())]),
        QmlValue::Number(2.0)
    );
    assert_eq!(
        invoke(&mut runtime, combo, "textAt", &[QmlValue::Number(2.0)]),
        QmlValue::String("Gamma".into())
    );

    let header = find_id(&runtime, "headerBar");
    let footer = find_id(&runtime, "footerBar");
    assert_eq!(number(&runtime, header, "position"), 0.0);
    assert_eq!(number(&runtime, footer, "position"), 1.0);
    assert!(matches!(
        runtime.engine().get_property(root, "header").unwrap(),
        QmlValue::Object(_)
    ));
    assert!(matches!(
        runtime.engine().get_property(root, "footer").unwrap(),
        QmlValue::Object(_)
    ));
}

fn invariant_radio(runtime: &mut Runtime, radio: ObjectId) {
    invoke(runtime, radio, "click", &[]);
}

#[test]
fn dialogs_use_injectable_deterministic_backend() {
    let backend = DialogBackend::default()
        .with_auto_accept(true)
        .with_file_selection(["/tmp/kani-picked.png"])
        .with_folder_selection("/tmp/kani-folder")
        .with_color_selection("#ff3366")
        .with_font_selection(DialogFontSelection::new("DejaVu Sans", 12.0))
        .with_message_button(0x00000400);
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated().with_dialog_backend(backend));
    runtime
        .load_str(
            r##"
            import QtQuick
            import QtQuick.Dialogs
            QtObject {
                id: root
                property int fileAccepted: 0
                property int folderAccepted: 0
                property int colorAccepted: 0
                property int fontAccepted: 0
                property int messageAccepted: 0
                property int messageClicked: 0
                FileDialog {
                    id: fileDialog
                    fileMode: FileDialog.OpenFile
                    selectedFile: "file:///tmp/manual.png"
                    onAccepted: root.fileAccepted++
                }
                FolderDialog { id: folderDialog; onAccepted: root.folderAccepted++ }
                ColorDialog { id: colorDialog; onAccepted: root.colorAccepted++ }
                FontDialog { id: fontDialog; onAccepted: root.fontAccepted++ }
                MessageDialog {
                    id: messageDialog
                    text: "Hello"
                    onAccepted: root.messageAccepted++
                    onButtonClicked: root.messageClicked++
                }
            }
            "##,
        )
        .unwrap();
    no_diagnostics(&runtime);
    let root = runtime.root().unwrap();
    let file = find_id(&runtime, "fileDialog");
    invoke(&mut runtime, file, "open", &[]);
    assert_eq!(text(&runtime, file, "selectedFile"), "/tmp/kani-picked.png");
    assert_eq!(text(&runtime, file, "currentFolder"), "/tmp");
    assert_eq!(
        runtime.engine().get_property(file, "selectedFiles").unwrap(),
        QmlValue::Array(vec![QmlValue::String("/tmp/kani-picked.png".into())])
    );
    assert!(!boolean(&runtime, file, "visible"));
    assert_eq!(number(&runtime, root, "fileAccepted"), 1.0);

    let folder = find_id(&runtime, "folderDialog");
    invoke(&mut runtime, folder, "open", &[]);
    assert_eq!(text(&runtime, folder, "selectedFolder"), "/tmp/kani-folder");
    assert_eq!(number(&runtime, root, "folderAccepted"), 1.0);

    runtime.queue_file_dialog_result(vec![
        "/tmp/a.png".into(),
        "/tmp/b.png".into(),
    ]);
    runtime.queue_folder_dialog_result("/tmp/second-folder");
    runtime.queue_color_dialog_result("#00ff00");
    runtime.queue_message_dialog_button(0x00000400);
    invoke(&mut runtime, file, "open", &[]);
    assert_eq!(text(&runtime, file, "selectedFile"), "/tmp/a.png");
    assert_eq!(
        runtime.engine().get_property(file, "selectedFiles").unwrap(),
        QmlValue::Array(vec![
            QmlValue::String("/tmp/a.png".into()),
            QmlValue::String("/tmp/b.png".into())
        ])
    );
    assert_eq!(number(&runtime, root, "fileAccepted"), 2.0);

    invoke(&mut runtime, folder, "open", &[]);
    assert_eq!(text(&runtime, folder, "selectedFolder"), "/tmp/second-folder");
    assert_eq!(number(&runtime, root, "folderAccepted"), 2.0);

    let color = find_id(&runtime, "colorDialog");
    invoke(&mut runtime, color, "open", &[]);
    assert_eq!(text(&runtime, color, "selectedColor"), "#ff3366");
    assert_eq!(number(&runtime, root, "colorAccepted"), 1.0);
    runtime.queue_color_dialog_result("#00ff00");
    invoke(&mut runtime, color, "open", &[]);
    assert_eq!(text(&runtime, color, "selectedColor"), "#00ff00");
    assert_eq!(number(&runtime, root, "colorAccepted"), 2.0);

    let font = find_id(&runtime, "fontDialog");
    invoke(&mut runtime, font, "open", &[]);
    let selected_font = map(&runtime, font, "selectedFont");
    assert_eq!(
        selected_font.get("family").map(|v| v.to_js_string()),
        Some("DejaVu Sans".to_string())
    );
    assert_eq!(selected_font.get("pointSize").and_then(QmlValue::as_f64), Some(12.0));
    assert_eq!(number(&runtime, root, "fontAccepted"), 1.0);
    runtime.queue_font_dialog_result(DialogFontSelection::new("Noto Sans", 14.0));
    invoke(&mut runtime, font, "open", &[]);
    let selected_font = map(&runtime, font, "selectedFont");
    assert_eq!(
        selected_font.get("family").map(|v| v.to_js_string()),
        Some("Noto Sans".to_string())
    );
    assert_eq!(selected_font.get("pointSize").and_then(QmlValue::as_f64), Some(14.0));
    assert_eq!(number(&runtime, root, "fontAccepted"), 2.0);

    let message = find_id(&runtime, "messageDialog");
    invoke(&mut runtime, message, "open", &[]);
    assert_eq!(number(&runtime, message, "result"), 0x400 as f64);
    assert_eq!(number(&runtime, root, "messageAccepted"), 1.0);
    assert_eq!(number(&runtime, root, "messageClicked"), 1.0);

    // Manual accept/reject path without auto-accept.
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime
        .load_str(
            r##"
            import QtQuick
            import QtQuick.Dialogs
            QtObject {
                id: root
                property int accepted: 0
                property int rejected: 0
                FileDialog {
                    id: manual
                    onAccepted: root.accepted++
                    onRejected: root.rejected++
                }
                ColorDialog { id: color; onAccepted: root.accepted++ }
            }
            "##,
        )
        .unwrap();
    no_diagnostics(&runtime);
    let root = runtime.root().unwrap();
    let manual = find_id(&runtime, "manual");
    runtime
        .engine_mut()
        .set_property(manual, "selectedFile", QmlValue::String("file:///tmp/manual.txt".into()))
        .unwrap();
    invoke(&mut runtime, manual, "open", &[]);
    assert!(boolean(&runtime, manual, "visible"));
    invoke(&mut runtime, manual, "accept", &[]);
    assert_eq!(number(&runtime, root, "accepted"), 1.0);
    assert_eq!(text(&runtime, manual, "selectedFile"), "file:///tmp/manual.txt");
    assert!(!boolean(&runtime, manual, "visible"));
    invoke(&mut runtime, manual, "open", &[]);
    invoke(&mut runtime, manual, "reject", &[]);
    assert_eq!(number(&runtime, root, "rejected"), 1.0);
    assert!(!boolean(&runtime, manual, "visible"));
    let color = find_id(&runtime, "color");
    runtime
        .engine_mut()
        .set_property(color, "selectedColor", QmlValue::String("#123456".into()))
        .unwrap();
    invoke(&mut runtime, color, "open", &[]);
    invoke(&mut runtime, color, "accept", &[]);
    assert_eq!(number(&runtime, root, "accepted"), 2.0);
}

#[test]
fn graphical_effects_library_loads_all_effect_types() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime
        .load_str(
            r##"
            import QtQuick
            import Qt5Compat.GraphicalEffects
            Item {
                width: 300; height: 200
                Rectangle { id: src; width: 50; height: 50; color: "red" }
                Rectangle { id: mask; width: 50; height: 50; color: "white" }
                ColorOverlay { id: overlay; source: src; color: "#ff0000"; cached: true }
                Colorize { id: colorize; source: src; hue: 0.5; saturation: 0.6; lightness: 0.5 }
                Desaturate { id: desaturate; source: src; desaturation: 0.5 }
                Saturation { id: saturation; source: src; saturation: 0.8 }
                BrightnessContrast { id: bc; source: src; brightness: 0.2; contrast: 0.1 }
                HueSaturation { id: hs; source: src; hue: 0.1; saturation: 0.2; lightness: 0.1 }
                GammaAdjust { id: gamma; source: src; gamma: 1.8 }
                Levels { id: levels; source: src; minimumInput: 0.1; maximumInput: 0.9 }
                Threshold { id: threshold; source: src; threshold: 0.5; smoothness: 0.1 }
                Blend { id: blend; source: src; foregroundSource: src; mode: Blend.Multiply }
                OpacityMask { id: opacityMask; source: src; maskSource: mask; invert: false }
                DropShadow { id: drop; source: src; radius: 8; spread: 0.2; horizontalOffset: 2; verticalOffset: 2; color: "#000000" }
                InnerShadow { id: inner; source: src; radius: 4 }
                GaussianBlur { id: gaussian; source: src; radius: 6; samples: 16; deviation: 2 }
                FastBlur { id: fast; source: src; radius: 4; transparentBorder: true }
                Glow { id: glow; source: src; radius: 5; color: "#ff00ff"; spread: 0.1 }
                RectangularGlow { id: rglow; glowRadius: 6; spread: 0.5; color: "#00ffff"; cornerRadius: 2 }
                DirectionalBlur { id: dblur; source: src; radius: 4; angle: 45; samples: 8 }
                ZoomBlur { id: zblur; source: src; length: 8; samples: 8 }
                MaskedBlur { id: mblur; source: src; maskSource: mask; radius: 4; samples: 8 }
                RadialBlur { id: rblur; source: src; angle: 10; samples: 8 }
                DisplacementMap { id: displacement; source: src; displacementSource: src; displacement: 0.2 }
                Magnifier { id: magnifier; source: src; zoomFactor: 2; radius: 10 }
                Perspective { id: perspective; source: src; grid: true }
                ConicalGradient {
                    id: conical
                    width: 50; height: 50; angle: 45
                    gradient: Gradient {
                        GradientStop { position: 0; color: "red" }
                        GradientStop { position: 1; color: "blue" }
                    }
                }
                LinearGradient { id: lin; width: 50; height: 50; x1: 0; y1: 0; x2: 50; y2: 0 }
                RadialGradient { id: rad; width: 50; height: 50; centerX: 25; centerY: 25; centerRadius: 25 }
            }
            "##,
        )
        .unwrap();
    no_diagnostics(&runtime);
    assert_eq!(text(&runtime, find_id(&runtime, "overlay"), "color"), "#ff0000");
    assert!(boolean(&runtime, find_id(&runtime, "overlay"), "cached"));
    assert_eq!(number(&runtime, find_id(&runtime, "bc"), "brightness"), 0.2);
    assert_eq!(number(&runtime, find_id(&runtime, "drop"), "radius"), 8.0);
    assert_eq!(number(&runtime, find_id(&runtime, "blend"), "mode"), 2.0);
    assert_eq!(number(&runtime, find_id(&runtime, "conical"), "angle"), 45.0);
    assert_eq!(number(&runtime, find_id(&runtime, "lin"), "x2"), 50.0);
    // QtGraphicalEffects aliases resolve to the same registered types.
    let mut alias_runtime = Runtime::with_config(RuntimeConfig::isolated());
    alias_runtime
        .load_str(
            r##"
            import QtQuick
            import QtGraphicalEffects
            Item {
                Rectangle { id: src; width: 10; height: 10; color: "red" }
                ColorOverlay { source: src; color: "blue" }
                FastBlur { source: src; radius: 2 }
            }
            "##,
        )
        .unwrap();
    no_diagnostics(&alias_runtime);
}

#[test]
fn multimedia_audio_metadata_and_explicit_audio_input_errors() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime
        .load_str(
            r##"
            import QtQuick
            import QtMultimedia
            Item {
                id: root
                property int soundPlayingChanges: 0
                property int inputErrors: 0
                property string inputErrorText: ""
                MediaPlayer {
                    id: player
                    source: "test://clip.mp4"
                    loops: MediaPlayer.Infinite
                    playbackState: MediaPlayer.StoppedState
                    audioOutput: output
                }
                AudioOutput { id: output; volume: 1.5; muted: true; deviceId: "default" }
                SoundEffect {
                    id: effect
                    source: "file:///tmp/beep.wav"
                    loops: 2
                    volume: 0.5
                    onPlayingChanged: root.soundPlayingChanges++
                }
                MediaMetaData {
                    id: meta
                    title: "Initial"
                    artist: "Artist"
                }
                AudioInput {
                    id: mic
                    onErrorOccurred: function(error, errorString) {
                        root.inputErrors++;
                        root.inputErrorText = errorString;
                    }
                }
                VideoOutput { id: videoOut; fillMode: VideoOutput.PreserveAspectFit; autoOrientation: true }
            }
            "##,
        )
        .unwrap();
    no_diagnostics(&runtime);
    let root = runtime.root().unwrap();
    let player = find_id(&runtime, "player");
    assert_eq!(number(&runtime, player, "loops"), -1.0);
    assert!(matches!(
        runtime.engine().get_property(player, "mediaMetaData").unwrap(),
        QmlValue::Map(_)
    ));
    let output = find_id(&runtime, "output");
    assert_eq!(number(&runtime, output, "volume"), 1.0);
    assert!(boolean(&runtime, output, "muted"));
    assert_eq!(text(&runtime, output, "deviceId"), "default");

    let effect = find_id(&runtime, "effect");
    assert_eq!(number(&runtime, effect, "status"), 2.0);
    assert_eq!(number(&runtime, effect, "loops"), 2.0);
    invoke(&mut runtime, effect, "play", &[]);
    assert!(boolean(&runtime, effect, "playing"));
    assert_eq!(number(&runtime, root, "soundPlayingChanges"), 1.0);
    invoke(&mut runtime, effect, "stop", &[]);
    assert!(!boolean(&runtime, effect, "playing"));
    assert_eq!(number(&runtime, root, "soundPlayingChanges"), 2.0);

    let meta = find_id(&runtime, "meta");
    assert_eq!(text(&runtime, meta, "title"), "Initial");
    invoke(
        &mut runtime,
        meta,
        "insert",
        &[QmlValue::String("Title".into()), QmlValue::String("Changed".into())],
    );
    assert_eq!(text(&runtime, meta, "title"), "Changed");
    assert_eq!(
        invoke(&mut runtime, meta, "stringValue", &[QmlValue::String("Title".into())]),
        QmlValue::String("Changed".into())
    );
    invoke(&mut runtime, meta, "clear", &[]);
    assert_eq!(text(&runtime, meta, "title"), "");

    let mic = find_id(&runtime, "mic");
    invoke(&mut runtime, mic, "start", &[]);
    assert!(!boolean(&runtime, mic, "active"));
    assert!(text(&runtime, mic, "errorString").contains("not supported"));
    assert_eq!(number(&runtime, root, "inputErrors"), 1.0);
    assert!(text(&runtime, root, "inputErrorText").contains("AudioInput"));
    assert_eq!(number(&runtime, mic, "status"), 3.0);
    let video_out = find_id(&runtime, "videoOut");
    assert!(boolean(&runtime, video_out, "autoOrientation"));
}

#[test]
fn kirigami_and_plasma_types_and_singletons() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime
        .load_str(
            r##"
            import QtQuick
            import QtQuick.Controls
            import org.kde.kirigami as Kirigami
            import org.kde.plasma.plasmoid
            WallpaperItem {
                id: root
                property int configReloads: 0
                property int actionTriggered: 0
                property int actionToggled: 0
                readonly property string bg: Kirigami.Theme.backgroundColor
                readonly property string accent: Kirigami.Theme.highlightColor
                readonly property string textColor: Kirigami.Theme.textColor
                readonly property string disabledColor: Kirigami.Theme.disabledTextColor
                readonly property real gridUnit: Kirigami.Units.gridUnit
                readonly property real dpr: Kirigami.Units.devicePixelRatio
                readonly property bool isDesktop: Kirigami.Platform.isDesktop
                readonly property bool linuxPlatform: Kirigami.Platform.isLinux
                readonly property string path: root.configuration.Path
                readonly property int fillMode: root.configuration.FillMode
                onConfigurationChanged: configReloads++
                Kirigami.ApplicationWindow { id: appWindow; title: "Kirigami"; wideScreen: true }
                Page { id: page; title: "Page" }
                ScrollablePage { id: scrollPage; title: "Scroll"; scrollable: true }
                ApplicationHeader { id: appHeader; title: "Header"; subtitle: "Sub" }
                GlobalDrawer {
                    id: drawer
                    title: "Drawer"
                    onOpened: root.configReloads++
                }
                OverlaySheet {
                    id: sheet
                    title: "Sheet"
                    onOpened: root.configReloads++
                }
                SwipeListItem { id: swipe; text: "Swipe"; supportsSwipe: true }
                FormLayout { id: form; spacing: 4; columns: 2 }
                Action {
                    id: action
                    text: "Do"
                    checkable: true
                    onTriggered: root.actionTriggered++
                    onToggled: root.actionToggled++
                }
                Settings { id: settings; fileName: "kani.conf"; property string theme: "dark" }
                Config { id: config; group: "General"; values: ({ "Path": "/tmp/wall.jpg", "FillMode": 1 }) }
                Heading { id: heading; text: "Heading"; level: 1 }
            }
            "##,
        )
        .unwrap();
    no_diagnostics(&runtime);
    let root = runtime.root().unwrap();
    assert!(!text(&runtime, root, "bg").is_empty());
    assert!(!text(&runtime, root, "accent").is_empty());
    assert!(!text(&runtime, root, "textColor").is_empty());
    assert!(!text(&runtime, root, "disabledColor").is_empty());
    assert!(number(&runtime, root, "gridUnit") > 0.0);
    assert_eq!(number(&runtime, root, "dpr"), 1.0);
    assert!(boolean(&runtime, root, "isDesktop"));
    assert!(boolean(&runtime, root, "linuxPlatform"));
    assert_eq!(text(&runtime, root, "path"), "");
    assert_eq!(number(&runtime, root, "fillMode"), 2.0);
    invoke(&mut runtime, root, "reloadConfig", &[]);
    assert_eq!(number(&runtime, root, "configReloads"), 1.0);

    let app = find_id(&runtime, "appWindow");
    assert_eq!(text(&runtime, app, "title"), "Kirigami");
    assert!(boolean(&runtime, app, "wideScreen"));
    let drawer = find_id(&runtime, "drawer");
    invoke(&mut runtime, drawer, "open", &[]);
    assert!(boolean(&runtime, drawer, "open"));
    assert_eq!(number(&runtime, root, "configReloads"), 2.0);
    invoke(&mut runtime, drawer, "close", &[]);
    assert!(!boolean(&runtime, drawer, "open"));
    let sheet = find_id(&runtime, "sheet");
    invoke(&mut runtime, sheet, "open", &[]);
    assert!(boolean(&runtime, sheet, "sheetOpen"));
    assert_eq!(number(&runtime, root, "configReloads"), 3.0);

    let action = find_id(&runtime, "action");
    invoke(&mut runtime, action, "trigger", &[]);
    assert!(boolean(&runtime, action, "checked"));
    assert_eq!(number(&runtime, root, "actionTriggered"), 1.0);
    assert_eq!(number(&runtime, root, "actionToggled"), 1.0);

    let settings = find_id(&runtime, "settings");
    assert_eq!(text(&runtime, settings, "fileName"), "kani.conf");
    assert_eq!(text(&runtime, settings, "theme"), "dark");
    invoke(&mut runtime, settings, "sync", &[]);
    let config = find_id(&runtime, "config");
    let values = map(&runtime, config, "values");
    assert_eq!(
        values.get("Path").map(|v| v.to_js_string()),
        Some("/tmp/wall.jpg".to_string())
    );
    let heading = find_id(&runtime, "heading");
    assert_eq!(number(&runtime, heading, "level"), 1.0);

    // PlasmaCore aliases.
    let mut plasma = Runtime::with_config(RuntimeConfig::isolated());
    plasma
        .load_str(
            r##"
            import QtQuick
            import org.kde.plasma.core as PlasmaCore
            Item {
                property string bg: PlasmaCore.Theme.backgroundColor
                property real unit: PlasmaCore.Units.gridUnit
                property string configurationPath: Plasmoid.configuration.Path
                property int fillMode: Plasmoid.configuration.FillMode
            }
            "##,
        )
        .unwrap();
    no_diagnostics(&plasma);
    let root = plasma.root().unwrap();
    assert!(!text(&plasma, root, "bg").is_empty());
    assert!(number(&plasma, root, "unit") > 0.0);
    assert_eq!(number(&plasma, root, "fillMode"), 2.0);
}

fn kabuto_root() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("QML_RUNTIME_KABUTO_ROOT").map(PathBuf::from),
        std::env::var_os("QML_SYNTAX_KABUTO_ROOT").map(PathBuf::from),
        Some(PathBuf::from("/home/deck/Documents/GitHub/kabuto-shell")),
    ];
    for candidate in candidates.into_iter().flatten() {
        if candidate.join("shell.qml").is_file() {
            return Some(candidate);
        }
    }
    None
}

#[test]
fn kabuto_and_kde_integration_load_without_diagnostics() {
    let Some(root) = kabuto_root() else {
        eprintln!("skipping: Kabuto root not found");
        return;
    };
    for relative in [
        "shell.qml",
        "integration/kde/plasma/wallpapers/org.kabuto.shell.wallpaper/contents/ui/main.qml",
        "integration/kde/look-and-feel/org.kabuto.shell.desktop/contents/splash/Splash.qml",
        "integration/kde/look-and-feel/org.kabuto.shell.light.desktop/contents/splash/Splash.qml",
    ] {
        let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
        let path = root.join(relative);
        runtime
            .load_file(&path)
            .unwrap_or_else(|e| panic!("load {}: {e}", path.display()));
        let errors = runtime
            .diagnostics()
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count();
        assert_eq!(errors, 0, "{}: {:?}", relative, runtime.diagnostics());
        assert!(
            runtime.diagnostics().is_empty(),
            "{}: {:?}",
            relative,
            runtime.diagnostics()
        );
    }
}
