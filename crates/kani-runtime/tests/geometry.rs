use kani_runtime::{Runtime, RuntimeConfig};
use qml_runtime::{ObjectId, QmlValue};

fn id_of(runtime: &Runtime, name: &str) -> ObjectId {
    runtime
        .engine()
        .registered_ids()
        .into_iter()
        .find(|(id, _)| id == name)
        .map(|(_, object)| object)
        .unwrap_or_else(|| panic!("missing id {name}"))
}

fn number(runtime: &Runtime, object: ObjectId, name: &str) -> f64 {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::Number(value) => value,
        other => panic!("{name} is not a number: {other:?}"),
    }
}

#[test]
fn anchors_lines_fill_center_and_sibling_lines_resolve() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            Item {
                id: root
                width: 200
                height: 100
                Rectangle {
                    id: top
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.top: parent.top
                    anchors.margins: 5
                    height: 20
                }
                Item { id: sibling; x: 50; y: 10; width: 40; height: 30 }
                Rectangle {
                    id: beside
                    anchors.left: sibling.right
                    anchors.verticalCenter: parent.verticalCenter
                    width: 10
                    height: 10
                }
                Rectangle {
                    id: filled
                    anchors.fill: parent
                    anchors.margins: 10
                }
                Rectangle {
                    id: centered
                    anchors.centerIn: parent
                    width: 40
                    height: 20
                }
            }
            "#,
        )
        .unwrap();
    runtime.engine_mut().flush();

    let top = id_of(&runtime, "top");
    assert_eq!(number(&runtime, top, "x"), 5.0);
    assert_eq!(number(&runtime, top, "y"), 5.0);
    assert_eq!(number(&runtime, top, "width"), 190.0);

    let beside = id_of(&runtime, "beside");
    assert_eq!(number(&runtime, beside, "x"), 90.0);
    assert_eq!(number(&runtime, beside, "y"), 45.0);

    let filled = id_of(&runtime, "filled");
    assert_eq!(number(&runtime, filled, "x"), 10.0);
    assert_eq!(number(&runtime, filled, "y"), 10.0);
    assert_eq!(number(&runtime, filled, "width"), 180.0);
    assert_eq!(number(&runtime, filled, "height"), 80.0);

    let centered = id_of(&runtime, "centered");
    assert_eq!(number(&runtime, centered, "x"), 80.0);
    assert_eq!(number(&runtime, centered, "y"), 40.0);

    runtime.engine_mut().set_property(root, "width", 300.0).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(number(&runtime, top, "width"), 290.0);
    assert_eq!(number(&runtime, filled, "width"), 280.0);
    assert_eq!(number(&runtime, centered, "x"), 130.0);
}

#[test]
fn text_implicit_sizes_and_positioners_feed_layouts() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime
        .load_str(
            r#"
            import QtQuick
            Item {
                id: root
                width: 300
                height: 120
                Text {
                    id: label
                    text: "Hello world"
                    font.pixelSize: 16
                }
                Row {
                    id: row
                    spacing: 5
                    anchors.centerIn: parent
                    Rectangle { id: first; width: 20; height: 10 }
                    Rectangle { id: second; width: 30; height: 12 }
                }
                Column {
                    id: column
                    x: 10
                    spacing: 4
                    Rectangle { id: colFirst; width: 20; height: 10 }
                    Rectangle { id: colSecond; width: 35; height: 12 }
                }
            }
            "#,
        )
        .unwrap();
    runtime.engine_mut().flush();

    let label = id_of(&runtime, "label");
    let label_w = number(&runtime, label, "implicitWidth");
    let label_h = number(&runtime, label, "implicitHeight");
    assert!(label_w > 50.0 && label_w < 100.0, "label width {label_w}");
    assert!(label_h > 10.0 && label_h < 30.0, "label height {label_h}");
    assert_eq!(number(&runtime, label, "width"), label_w);
    assert_eq!(number(&runtime, label, "height"), label_h);

    let row = id_of(&runtime, "row");
    assert_eq!(number(&runtime, row, "implicitWidth"), 55.0);
    assert_eq!(number(&runtime, row, "width"), 55.0);
    assert_eq!(number(&runtime, row, "height"), 12.0);
    assert_eq!(number(&runtime, row, "x"), 122.5);
    assert_eq!(number(&runtime, row, "y"), 54.0);
    assert_eq!(number(&runtime, id_of(&runtime, "first"), "x"), 0.0);
    assert_eq!(number(&runtime, id_of(&runtime, "second"), "x"), 25.0);

    let column = id_of(&runtime, "column");
    assert_eq!(number(&runtime, column, "implicitHeight"), 26.0);
    assert_eq!(number(&runtime, column, "implicitWidth"), 35.0);
    assert_eq!(number(&runtime, id_of(&runtime, "colFirst"), "y"), 0.0);
    assert_eq!(number(&runtime, id_of(&runtime, "colSecond"), "y"), 14.0);
}
