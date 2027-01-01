// SPDX-License-Identifier: AGPL-3.0-only
use qml_runtime::{Engine, InputModifiers, PointerButton, QmlValue};

#[test]
fn direct_engine_mouse_area_shortcut_and_text_input() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                width: 200; height: 120
                property int clicks: 0; property int shortcut: 0
                MouseArea {
                    id: area
                    x: 10; y: 10; width: 80; height: 60
                    onClicked: root.clicks++
                }
                Shortcut { sequence: "F5"; onActivated: root.shortcut++ }
                TextInput { id: field; x: 10; y: 80; width: 100; height: 30 }
            }
            "#,
        )
        .unwrap();
    assert!(engine.diagnostics().is_empty(), "{:?}", engine.diagnostics());
    assert!(engine.tap(20.0, 20.0, PointerButton::Left, InputModifiers::NONE));
    assert_eq!(engine.get_property(root, "clicks").unwrap(), QmlValue::Number(1.0));
    assert!(engine.key_press_with_modifiers(0x0100_0034, "", InputModifiers::NONE));
    assert_eq!(engine.get_property(root, "shortcut").unwrap(), QmlValue::Number(1.0));
    let field = engine
        .object_ids()
        .into_iter()
        .find(|id| engine.object(*id).and_then(|o| o.id_name.as_deref()) == Some("field"))
        .unwrap();
    assert!(engine.mouse_press(20.0, 90.0, PointerButton::Left, InputModifiers::NONE));
    assert!(engine.mouse_release(20.0, 90.0, PointerButton::Left, InputModifiers::NONE));
    assert!(engine.key_press_with_modifiers('a' as u32, "a", InputModifiers::NONE));
    assert_eq!(engine.get_property(field, "text").unwrap(), QmlValue::String("a".into()));
}
