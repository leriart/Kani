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
fn headless_row_column_and_grid_position_children() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                Column {
                    id: col
                    spacing: 5
                    Item { id: a; width: 20; height: 10 }
                    Item { id: b; width: 30; height: 20 }
                }
                Row {
                    id: row
                    spacing: 4
                    Item { id: c; width: 10; height: 10 }
                    Item { id: d; width: 20; height: 10 }
                }
                RowLayout {
                    id: rowLayout
                    spacing: 2
                    Item { id: rl1; width: 5; height: 5 }
                    Item { id: rl2; width: 5; height: 5 }
                }
                ColumnLayout {
                    id: columnLayout
                    spacing: 2
                    Item { id: cl1; width: 5; height: 5 }
                    Item { id: cl2; width: 5; height: 5 }
                }
                Grid {
                    id: grid
                    columns: 2
                    spacing: 3
                    Item { id: e1; width: 10; height: 10 }
                    Item { id: e2; width: 10; height: 10 }
                    Item { id: e3; width: 10; height: 10 }
                    Item { id: e4; width: 10; height: 10 }
                }
            }
            "#,
        )
        .unwrap();
    let a = find_id(&engine, "a");
    let b = find_id(&engine, "b");
    let c = find_id(&engine, "c");
    let d = find_id(&engine, "d");
    let e1 = find_id(&engine, "e1");
    let e2 = find_id(&engine, "e2");
    let e3 = find_id(&engine, "e3");
    let e4 = find_id(&engine, "e4");

    assert_eq!(engine.get_property(a, "y").unwrap(), QmlValue::Number(0.0));
    assert_eq!(engine.get_property(b, "y").unwrap(), QmlValue::Number(15.0));
    assert_eq!(engine.get_property(c, "x").unwrap(), QmlValue::Number(0.0));
    assert_eq!(engine.get_property(d, "x").unwrap(), QmlValue::Number(14.0));
    assert_eq!(engine.get_property(e1, "x").unwrap(), QmlValue::Number(0.0));
    assert_eq!(engine.get_property(e1, "y").unwrap(), QmlValue::Number(0.0));
    assert_eq!(engine.get_property(e2, "x").unwrap(), QmlValue::Number(13.0));
    assert_eq!(engine.get_property(e2, "y").unwrap(), QmlValue::Number(0.0));
    assert_eq!(engine.get_property(e3, "x").unwrap(), QmlValue::Number(0.0));
    assert_eq!(engine.get_property(e3, "y").unwrap(), QmlValue::Number(13.0));
    assert_eq!(engine.get_property(e4, "x").unwrap(), QmlValue::Number(13.0));
    assert_eq!(engine.get_property(e4, "y").unwrap(), QmlValue::Number(13.0));

    // Layout reflows when spacing or a child size changes.
    let col = find_id(&engine, "col");
    engine.set_property(col, "spacing", 12).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(b, "y").unwrap(), QmlValue::Number(22.0));

    let _row = find_id(&engine, "row");
    engine.set_property(c, "width", 25).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(d, "x").unwrap(), QmlValue::Number(29.0));

    let rl2 = find_id(&engine, "rl2");
    let cl2 = find_id(&engine, "cl2");
    assert_eq!(engine.get_property(rl2, "x").unwrap(), QmlValue::Number(7.0));
    assert_eq!(engine.get_property(cl2, "y").unwrap(), QmlValue::Number(7.0));
    let _ = root;
}
