use std::path::PathBuf;

use qml_runtime::{Engine, ObjectId, QmlValue};

fn fixture(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/containers")
        .join(path)
}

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
fn loader_and_lazyloader_manage_items_by_component_and_source() {
    let mut engine = Engine::new();
    let root = engine.load_file(fixture("loader.qml")).unwrap();
    let loader = find_id(&engine, "loader");
    let file_loader = find_id(&engine, "fileLoader");
    let root_loader = find_id(&engine, "rootLoader");

    let item = engine
        .get_property(loader, "item")
        .unwrap()
        .as_object()
        .expect("loader created its component item");
    assert_eq!(engine.parent(item), Some(loader));
    assert_eq!(engine.get_property(item, "value").unwrap(), QmlValue::Number(7.0));
    assert_eq!(engine.get_property(root, "created").unwrap(), QmlValue::Number(1.0));

    let file_item = engine
        .get_property(file_loader, "item")
        .unwrap()
        .as_object()
        .expect("file loader created its item");
    assert_eq!(engine.get_property(file_item, "value").unwrap(), QmlValue::Number(17.0));
    assert_eq!(engine.get_property(file_loader, "status").unwrap(), QmlValue::Number(1.0));

    let root_item = engine
        .get_property(root_loader, "item")
        .unwrap()
        .as_object()
        .expect("root: loader created its item");
    assert_eq!(engine.get_property(root_item, "value").unwrap(), QmlValue::Number(17.0));

    // Inactive unloads the item; a new activation creates a fresh instance.
    engine.set_property(root, "enabled", false).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(loader, "item").unwrap(), QmlValue::Null);
    assert_eq!(engine.get_property(root, "created").unwrap(), QmlValue::Number(1.0));
    assert_eq!(engine.get_property(root, "destroyed").unwrap(), QmlValue::Number(1.0));

    engine.set_property(root, "enabled", true).unwrap();
    engine.flush();
    let second = engine
        .get_property(loader, "item")
        .unwrap()
        .as_object()
        .expect("loader recreated its item");
    assert_ne!(second, item);
    assert_eq!(engine.get_property(root, "created").unwrap(), QmlValue::Number(2.0));

    // Explicit reload destroys the previous item and creates another one.
    engine.invoke(root, "reloadLoader", vec![]).unwrap();
    engine.flush();
    let third = engine
        .get_property(loader, "item")
        .unwrap()
        .as_object()
        .expect("reload recreated its item");
    assert_ne!(third, second);
    assert_eq!(engine.get_property(root, "created").unwrap(), QmlValue::Number(3.0));
    assert_eq!(engine.get_property(root, "destroyed").unwrap(), QmlValue::Number(2.0));
    assert!(!engine.object_ids().contains(&second));
}

#[test]
fn loader_accepts_inline_source_component_assignment() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                Loader {
                    id: loader
                    active: true
                    sourceComponent: Item { property int v: 9 }
                }
                function itemValue() { return loader.item.v; }
            }
            "#,
        )
        .unwrap();
    assert_eq!(engine.invoke(root, "itemValue", vec![]).unwrap(), QmlValue::Number(9.0));
}

#[test]
fn repeater_instantiates_numeric_array_and_listmodel_models() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                property int numericModel: 3
                Repeater {
                    id: numeric
                    model: root.numericModel
                    Item {
                        property int idx: index
                        property int data: modelData
                    }
                }
                Repeater {
                    id: arrayRep
                    model: ["a", "b"]
                    Item {
                        property string text: modelData
                    }
                }
                ListModel {
                    id: lm
                    ListElement { name: "one"; value: 1 }
                    ListElement { name: "two"; value: 2 }
                }
                Repeater {
                    id: lmRep
                    model: lm
                    delegate: Component {
                        Item {
                            property string label: name
                            property int amount: value
                        }
                    }
                }
                function itemProperty(repeater, index, prop) {
                    return repeater.itemAt(index)[prop];
                }
                function appendRow() { lm.append({ name: "three", value: 3 }); }
                function lmCount() { return lm.count; }
                function itemAt(rep, index) { return rep.itemAt(index); }
            }
            "#,
        )
        .unwrap();
    let numeric = find_id(&engine, "numeric");
    let array_rep = find_id(&engine, "arrayRep");
    let lm_rep = find_id(&engine, "lmRep");

    assert_eq!(engine.get_property(numeric, "count").unwrap(), QmlValue::Number(3.0));
    assert_eq!(
        engine
            .invoke(root, "itemAt", vec![
                QmlValue::Object(numeric),
                QmlValue::Number(1.0),
            ])
            .unwrap()
            .as_object()
            .and_then(|item| engine.get_property(item, "idx").ok()),
        Some(QmlValue::Number(1.0))
    );
    let array_item = engine
        .invoke(root, "itemAt", vec![
            QmlValue::Object(array_rep),
            QmlValue::Number(1.0),
        ])
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(
        engine.get_property(array_item, "text").unwrap(),
        QmlValue::String("b".to_string())
    );

    assert_eq!(engine.get_property(lm_rep, "count").unwrap(), QmlValue::Number(2.0));
    assert_eq!(
        engine
            .invoke(root, "itemProperty", vec![
                QmlValue::Object(lm_rep),
                QmlValue::Number(0.0),
                QmlValue::String("label".to_string()),
            ])
            .unwrap(),
        QmlValue::String("one".to_string())
    );
    assert_eq!(engine.invoke(root, "lmCount", vec![]).unwrap(), QmlValue::Number(2.0));

    // ListModel mutations update count and rebuild delegates.
    engine.invoke(root, "appendRow", vec![]).unwrap();
    engine.flush();
    assert_eq!(engine.get_property(lm_rep, "count").unwrap(), QmlValue::Number(3.0));
    assert_eq!(
        engine
            .invoke(root, "itemProperty", vec![
                QmlValue::Object(lm_rep),
                QmlValue::Number(2.0),
                QmlValue::String("amount".to_string()),
            ])
            .unwrap(),
        QmlValue::Number(3.0)
    );
}

#[test]
fn listmodel_supports_append_insert_remove_get_set_clear_and_set_property() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                ListModel {
                    id: lm
                    ListElement { name: "a"; value: 1 }
                    ListElement { name: "b"; value: 2 }
                }
                function mutate() {
                    lm.append({ name: "c", value: 3 });
                    lm.insert(0, { name: "z", value: 0 });
                    lm.setProperty(1, "name", "A");
                    lm.set(2, { name: "B", value: 20 });
                    lm.remove(3, 1);
                    return lm.get(0).name + ":" + lm.get(1).name + ":" + lm.get(2).value + ":" + lm.count;
                }
                function clearAll() { lm.clear(); }
                function count() { return lm.count; }
            }
            "#,
        )
        .unwrap();
    assert_eq!(
        engine.invoke(root, "mutate", vec![]).unwrap(),
        QmlValue::String("z:A:20:3".to_string())
    );
    assert_eq!(engine.invoke(root, "count", vec![]).unwrap(), QmlValue::Number(3.0));
    engine.invoke(root, "clearAll", vec![]).unwrap();
    assert_eq!(engine.invoke(root, "count", vec![]).unwrap(), QmlValue::Number(0.0));
}

#[test]
fn instantiator_exposes_count_and_object_at() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                Instantiator {
                    id: inst
                    model: 2
                    delegate: Component {
                        QtObject {
                            property int idx: index
                            property int data: modelData
                        }
                    }
                }
                function count() { return inst.count; }
                function valueAt(i) { return inst.objectAt(i).data; }
            }
            "#,
        )
        .unwrap();
    assert_eq!(engine.invoke(root, "count", vec![]).unwrap(), QmlValue::Number(2.0));
    assert_eq!(
        engine.invoke(root, "valueAt", vec![QmlValue::Number(1.0)]).unwrap(),
        QmlValue::Number(1.0)
    );
}
