use qml_syntax::{
    parse_file, parse_object, parse_str, Error, Import, PropertyKind, ValueExpr,
};

#[test]
fn parses_imports_ids_bindings_and_children() {
    let document = parse_str(
        r##"
        import QtQuick 2.15
        import QtQml.Models 2.15

        Rectangle {
            id: root
            width: 400
            height: width / 2
            color: "#334455"

            property int count: 0
            readonly property string title: "Parser"
            signal add(int amount)
            function double(value) { return value * 2; }

            Rectangle {
                id: child
                anchors.centerIn: parent
            }
        }
        "##,
    )
    .unwrap();
    assert_eq!(document.imports.len(), 2);
    assert_eq!(document.root.type_name, "Rectangle");
    assert_eq!(document.root.children.len(), 1);
    assert_eq!(document.root.properties.len(), 2);
    assert_eq!(document.root.signals[0].parameters, vec!["amount"]);
    assert_eq!(document.root.functions[0].name, "double");
    assert_eq!(
        document.root.assignment("height").unwrap().value,
        ValueExpr::Binding("width / 2".into())
    );
    assert_eq!(document.root.children[0].type_name, "Rectangle");
}

#[test]
fn parses_object_arrays_and_nested_components() {
    let document = parse_str(
        r##"
        Item {
            property var states: [
                State { name: "a" },
                State { name: "b" }
            ]
            Component {
                id: delegate
                Rectangle { width: 10; height: 10 }
            }
            componentHolder: Rectangle { color: "red" }
        }
        "##,
    )
    .unwrap();
    assert_eq!(document.root.children.len(), 1);
    let states = document
        .root
        .property("states")
        .and_then(|property| property.default.as_ref())
        .unwrap();
    match states {
        ValueExpr::Array(items) => assert_eq!(items.len(), 2),
        other => panic!("expected array, got {other:?}"),
    }
    assert!(document
        .root
        .children
        .iter()
        .any(|child| child.type_name == "Component"));
    assert!(matches!(
        document.root.assignment("componentHolder").unwrap().value,
        ValueExpr::Object(_)
    ));
}

#[test]
fn parses_multiline_ternary_bindings() {
    let document = parse_str(
        r##"
        Rectangle {
            property color accent: count > 5 ? "green"
                                 : count < 0 ? "red"
                                 : "blue"
            property int count: 0
        }
        "##,
    )
    .unwrap();
    let binding = document
        .root
        .property("accent")
        .and_then(|property| property.default.as_ref())
        .unwrap();
    match binding {
        ValueExpr::Binding(source) => {
            assert!(source.contains("count > 5"));
            assert!(source.contains("count < 0"));
            assert!(source.contains("\"blue\""));
        }
        other => panic!("expected binding, got {other:?}"),
    }
}

#[test]
fn comments_after_bindings_do_not_extend_the_expression() {
    let document = parse_str(
        r##"
        Rectangle {
            color: "#123456"

            // A comment after a binding.
            property int count: 1
        }
        "##,
    )
    .unwrap();
    assert_eq!(
        document.root.assignment("color").unwrap().value,
        ValueExpr::Binding("\"#123456\"".into())
    );
    assert_eq!(document.root.properties.len(), 1);
}

#[test]
fn trailing_comments_after_values_do_not_break_following_members() {
    let document = parse_str(
        r##"
        Rectangle {
            color: "#123456" // trailing note
            width: 120
            Text { text: "hi" } // child note
            height: 40
        }
        "##,
    )
    .unwrap();
    assert_eq!(
        document.root.assignment("color").unwrap().value,
        ValueExpr::Binding("\"#123456\" // trailing note".into())
    );
    assert_eq!(
        document.root.assignment("width").unwrap().value,
        ValueExpr::Binding("120".into())
    );
    assert_eq!(
        document.root.assignment("height").unwrap().value,
        ValueExpr::Binding("40".into())
    );
    assert_eq!(document.root.children.len(), 1);
}

#[test]
fn reports_parse_errors_with_line_and_column() {
    let error = parse_str("Rectangle {\n    width: 10").unwrap_err();
    assert!(error.to_string().contains("unterminated"));
    assert_eq!(error.line(), Some(2));
    assert_eq!(error.column(), Some(14));
}

#[test]
fn parses_list_properties_in_all_modifier_forms() {
    let document = parse_str(
        r#"
        Item {
            property list<QtObject> windows
            readonly property list<string> names: []
            required property list<real> levels
            default property list<Item> children: []
            property list<list<int>> nested
            readonly property string title: "x"
        }
        "#,
    )
    .unwrap();
    let windows = document.root.property("windows").unwrap();
    assert_eq!(windows.type_name, "list<QtObject>");
    assert_eq!(windows.kind, PropertyKind::List);
    assert_eq!(windows.list_element_type(), Some("QtObject"));

    let names = document.root.property("names").unwrap();
    assert!(names.readonly);
    assert_eq!(names.list_element_type(), Some("string"));

    let levels = document.root.property("levels").unwrap();
    assert!(levels.required);
    assert_eq!(levels.list_element_type(), Some("real"));

    let children = document.root.property("children").unwrap();
    assert!(children.is_default);
    assert_eq!(children.kind, PropertyKind::List);

    let nested = document.root.property("nested").unwrap();
    assert_eq!(nested.list_element_type(), Some("list<int>"));
}

#[test]
fn parses_inline_components() {
    let document = parse_str(
        r#"
        pragma ComponentBehavior: Bound
        Item {
            component Tile: Rectangle {
                width: 10
                component Inner: Item { height: 4 }
            }
            component Plain: Text {}
            Tile { x: 1 }
            Plain {}
        }
        "#,
    )
    .unwrap();
    assert_eq!(document.component_behavior(), Some("Bound"));
    assert_eq!(document.root.components.len(), 2);
    let tile = document.root.component("Tile").unwrap();
    assert_eq!(tile.name, "Tile");
    assert_eq!(tile.base_type(), "Rectangle");
    assert_eq!(tile.body.assignments.len(), 1);
    assert_eq!(tile.body.components.len(), 1);
    assert_eq!(tile.body.components[0].base_type(), "Item");
    assert_eq!(document.root.children.len(), 2);
}

#[test]
fn captures_pragmas_and_comment_directives() {
    let document = parse_str(
        r#"
        //@ pragma UseQApplication
        //@ pragma DefaultEnv QT_DISABLE_HW_TEXTURES_CONVERSION = 1
        pragma Singleton
        pragma ComponentBehavior: Bound

        import QtQml
        Item {}
        "#,
    )
    .unwrap();
    assert!(document.is_singleton());
    assert_eq!(document.component_behavior(), Some("Bound"));
    assert_eq!(document.pragmas.len(), 4);

    let use_app = document.pragma("UseQApplication").unwrap();
    assert!(use_app.comment_directive);
    assert_eq!(use_app.value, None);

    let default_env = document.pragma("DefaultEnv").unwrap();
    assert!(default_env.comment_directive);
    assert_eq!(
        default_env.value.as_deref(),
        Some("QT_DISABLE_HW_TEXTURES_CONVERSION = 1")
    );

    let singleton = document.pragma("Singleton").unwrap();
    assert!(!singleton.comment_directive);
}

#[test]
fn parses_multiline_and_inline_enums() {
    let document = parse_str(
        r#"
        QtObject {
            enum State {
                Idle = 0,
                Running = 1,
                Failed = -1,
                Flagged = 1 << 2
            }
            enum Small { A, B = 2, C }
            property int current: State.Running
        }
        "#,
    )
    .unwrap();
    let state = document.root.enum_decl("State").unwrap();
    assert_eq!(state.members.len(), 4);
    assert_eq!(state.members[0].name, "Idle");
    assert_eq!(state.members[0].value.as_deref(), Some("0"));
    assert_eq!(state.members[2].value.as_deref(), Some("-1"));
    assert_eq!(state.members[3].value.as_deref(), Some("1 << 2"));

    let small = document.root.enum_decl("Small").unwrap();
    assert_eq!(small.members.len(), 3);
    assert_eq!(small.members[0].value, None);
    assert_eq!(small.members[1].value.as_deref(), Some("2"));
}

#[test]
fn parses_import_variants() {
    let document = parse_str(
        r#"
        import QtQuick
        import QtQuick.Window 2.15 as QW
        import Quickshell.Services.Mpris
        import "../components"
        import "root:urlslib"
        import "lib/viz.js" as Viz
        import org.kde.kirigami as Kirigami

        Item {}
        "#,
    )
    .unwrap();
    assert_eq!(
        document.imports,
        vec![
            Import {
                uri: "QtQuick".into(),
                version: None,
                qualifier: None,
                is_file: false,
                line: 2,
            },
            Import {
                uri: "QtQuick.Window".into(),
                version: Some("2.15".into()),
                qualifier: Some("QW".into()),
                is_file: false,
                line: 3,
            },
            Import {
                uri: "Quickshell.Services.Mpris".into(),
                version: None,
                qualifier: None,
                is_file: false,
                line: 4,
            },
            Import {
                uri: "../components".into(),
                version: None,
                qualifier: None,
                is_file: true,
                line: 5,
            },
            Import {
                uri: "root:urlslib".into(),
                version: None,
                qualifier: None,
                is_file: true,
                line: 6,
            },
            Import {
                uri: "lib/viz.js".into(),
                version: None,
                qualifier: Some("Viz".into()),
                is_file: true,
                line: 7,
            },
            Import {
                uri: "org.kde.kirigami".into(),
                version: None,
                qualifier: Some("Kirigami".into()),
                is_file: false,
                line: 8,
            },
        ]
    );
    assert_eq!(document.imports[3].path(), Some("../components"));
    assert_eq!(document.imports[0].module_name(), "QtQuick");
    assert_eq!(document.imports[3].module_name(), "file");
}

#[test]
fn parses_handlers_behavior_functions_and_signals() {
    let document = parse_str(
        r#"
        import QtQuick
        Item {
            id: root
            signal pressed(point p, int count)
            signal changed()

            function depth(edge: string): real { return edge === "top" ? 3 : 1 }
            function plain(a, b = 2) { return a + b }

            onClicked: console.log("clicked")
            onPressed: (p) => { console.log(p) }
            Component.onCompleted: {
                console.log("ready");
            }
            Behavior on width {
                NumberAnimation { duration: 120 }
            }
            transitions: [
                Transition {
                    NumberAnimation { properties: "opacity"; duration: 100 }
                }
            ]
            property var empty: []
        }
        "#,
    )
    .unwrap();
    assert_eq!(document.root.signals[0].parameters, vec!["p", "count"]);
    assert_eq!(document.root.signals[1].parameters.len(), 0);
    let depth = document.root.function("depth").unwrap();
    assert_eq!(depth.parameters, vec!["edge"]);
    assert_eq!(depth.return_type.as_deref(), Some("real"));
    assert!(depth.body.starts_with('{') && depth.body.ends_with('}'));
    let plain = document.root.function("plain").unwrap();
    assert_eq!(plain.parameters, vec!["a", "b"]);
    assert_eq!(plain.return_type, None);

    assert!(document.root.assignment("onClicked").is_some());
    assert!(document.root.assignment("onPressed").is_some());
    assert!(document.root.assignment("Component.onCompleted").is_some());
    assert!(document
        .root
        .assignment("transitions")
        .is_some_and(|assignment| matches!(assignment.value, ValueExpr::Array(_))));

    let behavior = document
        .root
        .children
        .iter()
        .find(|child| child.type_name == "Behavior")
        .unwrap();
    assert_eq!(
        behavior.assignment("property").unwrap().value,
        ValueExpr::Binding("\"width\"".into())
    );
}

#[test]
fn parses_top_level_functions_with_return_types_and_comments() {
    let document = parse_str(
        r#"
        Item {
            function toStr(state): string { return String(state) }
            function multi(
                a: int,
                b: string = "x"
            ): void {
                // braces in strings/comments are ignored: "}"
                /* } */
                return ({ a: 1 })["a"] ?? 0
            }
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        document.root.function("toStr").unwrap().return_type.as_deref(),
        Some("string")
    );
    let multi = document.root.function("multi").unwrap();
    assert_eq!(multi.parameters, vec!["a", "b"]);
    assert_eq!(multi.return_type.as_deref(), Some("void"));
}

#[test]
fn parses_object_without_document_header() {
    let object = parse_object("Rectangle { width: 10 }").unwrap();
    assert_eq!(object.type_name, "Rectangle");
    assert_eq!(
        object.assignment("width").unwrap().value,
        ValueExpr::Binding("10".into())
    );
}

#[test]
fn strips_utf8_bom_and_reports_io_errors() {
    let document = parse_str("\u{feff}Item {}").unwrap();
    assert_eq!(document.root.type_name, "Item");

    let error = parse_file("/definitely/not/a/real/file.qml").unwrap_err();
    assert!(matches!(error, Error::Io { .. }));
    assert_eq!(error.line(), None);
    assert!(error.to_string().contains("failed to read"));
}

#[test]
fn error_positions_point_at_the_failure() {
    let error = parse_str("Item {\n  @\n}").unwrap_err();
    let parse = error.parse_error().unwrap();
    assert_eq!(parse.line, 2);
    assert_eq!(parse.column, 3);
    assert!(parse.message.contains("identifier"));

    let error = parse_str("Item {\n  property int 1bad\n}").unwrap_err();
    let parse = error.parse_error().unwrap();
    assert_eq!(parse.line, 2);
    assert_eq!(parse.column, 16);
    assert!(parse.message.contains("identifier"));
}

#[test]
fn parses_multiline_control_handlers_and_chained_arrays() {
    let document = parse_str(
        r#"
        Item {
            Keys.onReturnPressed: if (actionEnabled)
                root.runAction("x")
            onTriggered: if (root.visible && root.active
                    && !root.silent)
                root.reset()
            readonly property string key: [
                root.a, root.b, root.c
            ].join("|")
            readonly property bool extra:
                root.first !== "cut"
                && root.second > 0
        }
        "#,
    )
    .unwrap();
    let handler = document.root.assignment("Keys.onReturnPressed").unwrap();
    match &handler.value {
        ValueExpr::Binding(source) => {
            assert!(source.contains("if (actionEnabled)"));
            assert!(source.contains("root.runAction"));
        }
        other => panic!("expected binding, got {other:?}"),
    }
    let triggered = document.root.assignment("onTriggered").unwrap();
    match &triggered.value {
        ValueExpr::Binding(source) => assert!(source.contains("root.reset()")),
        other => panic!("expected binding, got {other:?}"),
    }
    let key = document.root.property("key").unwrap();
    assert!(matches!(key.default, Some(ValueExpr::Binding(_))));
    let extra = document.root.property("extra").unwrap();
    assert!(matches!(extra.default, Some(ValueExpr::Binding(_))));
}
