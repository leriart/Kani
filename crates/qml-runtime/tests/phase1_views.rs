use qml_runtime::{Engine, ObjectId, QmlValue};

fn find_id(engine: &Engine, id_name: &str) -> ObjectId {
    engine
        .object_ids()
        .into_iter()
        .find(|id| engine.object(*id).and_then(|obj| obj.id_name.as_deref()) == Some(id_name))
        .unwrap_or_else(|| panic!("id {id_name} not found"))
}

fn num(value: QmlValue) -> f64 {
    value.as_f64().unwrap_or_else(|| panic!("expected number, got {value:?}"))
}

fn string(value: QmlValue) -> String {
    match value {
        QmlValue::String(text) => text,
        other => panic!("expected string, got {other:?}"),
    }
}

#[test]
fn listmodel_roles_bare_and_model_access_update_delegates() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                property int dataEvents: 0
                property int dynamicEvents: 0
                property int countEvents: 0
                ListModel {
                    id: lm
                    ListElement { name: "one"; value: 1 }
                    ListElement { name: "two"; value: 2 }
                }
                Connections {
                    target: lm
                    function onDataChanged(index, role) { root.dataEvents += 1 }
                    function onDynamicRolesChanged() { root.dynamicEvents += 1 }
                    function onCountChanged() { root.countEvents += 1 }
                }
                Repeater {
                    id: rep
                    model: lm
                    Item {
                        property string label: model.name
                        property string direct: name
                        property int amount: model.value
                        property string extraRole: model.extra
                        property string directExtra: extra
                        property string dataName: modelData.name
                        property int idx: index
                        property int localState: 0
                    }
                }
                function appendRow() { lm.append({ name: "three", value: 3 }); }
                function addRole() { lm.setProperty(0, "extra", "tagged"); }
                function getLabel(i) { return lm.get(i).name; }
                function getProperty(i, role) { return lm.getProperty(i, role); }
                function mutate() {
                    lm.insert(0, { name: "zero", value: 0 });
                    lm.move(0, 2, 1);
                    lm.set(1, { name: "TWO", value: 22 });
                    lm.remove(3, 1);
                    return lm.count;
                }
                function clearAll() { lm.clear(); }
                function itemProp(i, prop) { return rep.itemAt(i)[prop]; }
            }
            "#,
        )
        .unwrap();
    engine.flush();
    let lm = find_id(&engine, "lm");
    let rep = find_id(&engine, "rep");
    assert_eq!(num(engine.get_property(lm, "count").unwrap()), 2.0);
    assert_eq!(num(engine.get_property(rep, "count").unwrap()), 2.0);
    assert_eq!(
        string(engine.invoke(root, "itemProp", vec![QmlValue::Number(0.0), QmlValue::String("label".into())]).unwrap()),
        "one"
    );
    assert_eq!(
        string(engine.invoke(root, "itemProp", vec![QmlValue::Number(1.0), QmlValue::String("direct".into())]).unwrap()),
        "two"
    );
    assert_eq!(
        string(engine.invoke(root, "itemProp", vec![QmlValue::Number(1.0), QmlValue::String("dataName".into())]).unwrap()),
        "two"
    );
    assert_eq!(
        num(engine.invoke(root, "itemProp", vec![QmlValue::Number(1.0), QmlValue::String("amount".into())]).unwrap()),
        2.0
    );
    assert_eq!(
        num(engine.invoke(root, "itemProp", vec![QmlValue::Number(1.0), QmlValue::String("idx".into())]).unwrap()),
        1.0
    );
    // Dynamic role addition changes the role set and updates existing delegates.
    engine.invoke(root, "addRole", vec![]).unwrap();
    engine.flush();
    assert!(num(engine.get_property(root, "dynamicEvents").unwrap()) >= 1.0);
    assert_eq!(
        string(engine.invoke(root, "itemProp", vec![QmlValue::Number(0.0), QmlValue::String("extraRole".into())]).unwrap()),
        "tagged"
    );
    assert_eq!(
        string(engine.invoke(root, "itemProp", vec![QmlValue::Number(0.0), QmlValue::String("directExtra".into())]).unwrap()),
        "tagged"
    );
    assert_eq!(
        string(engine.invoke(root, "getProperty", vec![QmlValue::Number(0.0), QmlValue::String("name".into())]).unwrap()),
        "one"
    );
    // Appending reuses the existing delegate instances and updates role bindings.
    assert_eq!(
        string(engine.invoke(root, "itemProp", vec![QmlValue::Number(0.0), QmlValue::String("label".into())]).unwrap()),
        "one"
    );
    engine.invoke(root, "appendRow", vec![]).unwrap();
    engine.flush();
    assert_eq!(num(engine.get_property(lm, "count").unwrap()), 3.0);
    assert_eq!(num(engine.get_property(rep, "count").unwrap()), 3.0);
    assert!(num(engine.get_property(root, "dataEvents").unwrap()) >= 1.0);
    assert!(num(engine.get_property(root, "countEvents").unwrap()) >= 1.0);
    assert_eq!(
        string(engine.invoke(root, "itemProp", vec![QmlValue::Number(2.0), QmlValue::String("label".into())]).unwrap()),
        "three"
    );

    // ListModel insert/move/set/remove/get all operate on live rows.
    assert_eq!(num(engine.invoke(root, "mutate", vec![]).unwrap()), 3.0);
    engine.flush();
    assert_eq!(string(engine.invoke(root, "getLabel", vec![QmlValue::Number(0.0)]).unwrap()), "one");
    assert_eq!(string(engine.invoke(root, "getLabel", vec![QmlValue::Number(1.0)]).unwrap()), "TWO");
    assert_eq!(string(engine.invoke(root, "getLabel", vec![QmlValue::Number(2.0)]).unwrap()), "zero");
    assert_eq!(
        string(engine.invoke(root, "itemProp", vec![QmlValue::Number(1.0), QmlValue::String("label".into())]).unwrap()),
        "TWO"
    );
}

#[test]
fn listmodel_get_move_and_signals() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                property int dataEvents: 0
                property int dynamicEvents: 0
                ListModel {
                    id: lm
                    ListElement { name: "a"; value: 1 }
                    ListElement { name: "b"; value: 2 }
                    ListElement { name: "c"; value: 3 }
                    ListElement { name: "d"; value: 4 }
                }
                Connections {
                    target: lm
                    function onDataChanged(index, role) { root.dataEvents += 1 }
                    function onDynamicRolesChanged() { root.dynamicEvents += 1 }
                }
                function moveFirst() { lm.move(0, 2, 1); }
                function removeTwo() { lm.remove(1, 2); }
                function getNames() {
                    const out = [];
                    for (let i = 0; i < lm.count; ++i) out.push(lm.get(i).name);
                    return out.join("");
                }
                function newRole() { lm.setProperty(1, "fresh", 9); }
                function freshAt() { return lm.getProperty(1, "fresh"); }
                function clear() { lm.clear(); }
            }
            "#,
        )
        .unwrap();
    engine.flush();
    let lm = find_id(&engine, "lm");
    assert_eq!(string(engine.invoke(root, "getNames", vec![]).unwrap()), "abcd");
    engine.invoke(root, "moveFirst", vec![]).unwrap();
    assert_eq!(string(engine.invoke(root, "getNames", vec![]).unwrap()), "bcad");
    engine.invoke(root, "removeTwo", vec![]).unwrap();
    assert_eq!(string(engine.invoke(root, "getNames", vec![]).unwrap()), "bd");
    assert_eq!(num(engine.get_property(lm, "count").unwrap()), 2.0);
    let before_dynamic = num(engine.get_property(root, "dynamicEvents").unwrap());
    engine.invoke(root, "newRole", vec![]).unwrap();
    assert!(num(engine.get_property(root, "dynamicEvents").unwrap()) > before_dynamic);
    assert_eq!(num(engine.invoke(root, "freshAt", vec![]).unwrap()), 9.0);
    engine.flush();
    assert!(num(engine.get_property(root, "dataEvents").unwrap()) >= 1.0);
    engine.invoke(root, "clear", vec![]).unwrap();
    assert_eq!(num(engine.get_property(lm, "count").unwrap()), 0.0);
}

#[test]
fn repeater_and_instantiator_handle_dynamic_models_and_cleanup() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                property var values: ["a", "b"]
                QtObject { id: objA; property string tag: "A" }
                QtObject { id: objB; property string tag: "B" }
                property var mapModel: ({ count: 2, values: [{ key: "k1" }, { key: "k2" }] })
                Repeater {
                    id: rep
                    model: root.values
                    Item {
                        property string text: modelData
                        property int idx: index
                        property int localState: 0
                    }
                }
                Repeater {
                    id: mapRep
                    model: root.mapModel
                    delegate: Item {
                        property string key: modelData.key
                        property string directKey: key
                        property int idx: index
                    }
                }
                Instantiator {
                    id: inst
                    model: [objA, objB]
                    delegate: Component {
                        QtObject {
                            property QtObject target: modelData
                            property int idx: index
                        }
                    }
                }
                function setValues(v) { root.values = v; }
                function setObjects(a, b) { inst.model = [a, b]; }
                function itemAt(container, i) { return container.itemAt(i); }
                function objectAt(i) { return inst.objectAt(i); }
            }
            "#,
        )
        .unwrap();
    engine.flush();
    let rep = find_id(&engine, "rep");
    let map_rep = find_id(&engine, "mapRep");
    let inst = find_id(&engine, "inst");
    let obj_a = find_id(&engine, "objA");
    let obj_b = find_id(&engine, "objB");
    assert_eq!(num(engine.get_property(rep, "count").unwrap()), 2.0);
    let first = engine
        .invoke(root, "itemAt", vec![QmlValue::Object(rep), QmlValue::Number(0.0)])
        .unwrap()
        .as_object()
        .unwrap();
    engine.set_property(first, "localState", QmlValue::Number(7.0)).unwrap();
    engine.invoke(root, "setValues", vec![QmlValue::Array(vec![
        QmlValue::String("a".into()),
        QmlValue::String("b".into()),
        QmlValue::String("c".into()),
    ])]).unwrap();
    engine.flush();
    assert_eq!(num(engine.get_property(rep, "count").unwrap()), 3.0);
    let first_after = engine
        .invoke(root, "itemAt", vec![QmlValue::Object(rep), QmlValue::Number(0.0)])
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(first, first_after);
    assert_eq!(num(engine.get_property(first, "localState").unwrap()), 7.0);
    let third = engine
        .invoke(root, "itemAt", vec![QmlValue::Object(rep), QmlValue::Number(2.0)])
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(string(engine.get_property(third, "text").unwrap()), "c");
    // Shrinking destroys only the extra delegate.
    engine.invoke(root, "setValues", vec![QmlValue::Array(vec![
        QmlValue::String("a".into()),
    ])]).unwrap();
    engine.flush();
    assert_eq!(num(engine.get_property(rep, "count").unwrap()), 1.0);
    assert!(engine.object_ids().contains(&first));
    assert!(!engine.object_ids().contains(&third));

    assert_eq!(num(engine.get_property(map_rep, "count").unwrap()), 2.0);
    let map_item = engine
        .invoke(root, "itemAt", vec![QmlValue::Object(map_rep), QmlValue::Number(1.0)])
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(string(engine.get_property(map_item, "key").unwrap()), "k2");
    assert_eq!(string(engine.get_property(map_item, "directKey").unwrap()), "k2");

    assert_eq!(num(engine.get_property(inst, "count").unwrap()), 2.0);
    let inst_item = engine
        .invoke(root, "objectAt", vec![QmlValue::Number(0.0)])
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(engine.type_name(inst_item), Some("QtObject"));
    assert_eq!(engine.get_property(inst_item, "target").unwrap(), QmlValue::Object(obj_a));
    // Changing the model replaces the delegate object for the new object but reuses index 0.
    engine.invoke(root, "setObjects", vec![QmlValue::Object(obj_b), QmlValue::Object(obj_a)]).unwrap();
    engine.flush();
    let inst_item_after = engine
        .invoke(root, "objectAt", vec![QmlValue::Number(0.0)])
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(inst_item, inst_item_after);
    assert_eq!(engine.get_property(inst_item, "target").unwrap(), QmlValue::Object(obj_b));

    // Destroying one instantiated object removes it from the container.
    engine.destroy_object(inst_item);
    engine.flush();
    assert_eq!(num(engine.get_property(inst, "count").unwrap()), 1.0);
    let remaining = engine
        .invoke(root, "objectAt", vec![QmlValue::Number(0.0)])
        .unwrap()
        .as_object()
        .unwrap();
    assert_ne!(remaining, inst_item);
    assert_eq!(engine.get_property(remaining, "target").unwrap(), QmlValue::Object(obj_a));
    // Destroying the container destroys its remaining delegates.
    engine.destroy_object(inst);
    assert!(!engine.object_ids().contains(&remaining));
}

#[test]
fn listview_instantiates_positions_selects_and_reuses_delegates() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                ListView {
                    id: view
                    width: 200
                    height: 100
                    model: 5
                    spacing: 10
                    delegate: Item {
                        width: 80
                        height: 30
                        property int idx: index
                        property var data: modelData
                        property bool current: ListView.isCurrentItem
                        property int localState: 0
                    }
                }
                function itemAtIndex(i) { return view.itemAtIndex(i); }
                function position(i, mode) { view.positionViewAtIndex(i, mode); }
                function increment() { view.incrementCurrentIndex(); }
                function decrement() { view.decrementCurrentIndex(); }
                function setModel(n) { view.model = n; }
                function itemProp(i, prop) { return view.itemAtIndex(i)[prop]; }
            }
            "#,
        )
        .unwrap();
    engine.flush();
    let view = find_id(&engine, "view");
    assert_eq!(num(engine.get_property(view, "count").unwrap()), 5.0);
    assert_eq!(num(engine.get_property(view, "currentIndex").unwrap()), 0.0);
    let item0 = engine.invoke(root, "itemAtIndex", vec![QmlValue::Number(0.0)]).unwrap().as_object().unwrap();
    let item1 = engine.invoke(root, "itemAtIndex", vec![QmlValue::Number(1.0)]).unwrap().as_object().unwrap();
    let item2 = engine.invoke(root, "itemAtIndex", vec![QmlValue::Number(2.0)]).unwrap().as_object().unwrap();
    assert_eq!(engine.parent(item0), Some(view));
    assert_eq!(num(engine.get_property(item0, "y").unwrap()), 0.0);
    assert_eq!(num(engine.get_property(item1, "y").unwrap()), 40.0);
    assert_eq!(num(engine.get_property(item2, "y").unwrap()), 80.0);
    assert_eq!(num(engine.get_property(view, "contentHeight").unwrap()), 190.0);
    assert_eq!(num(engine.get_property(view, "contentWidth").unwrap()), 200.0);
    assert_eq!(num(engine.get_property(item0, "idx").unwrap()), 0.0);
    assert_eq!(num(engine.get_property(item2, "data").unwrap()), 2.0);
    assert_eq!(engine.get_property(view, "currentItem").unwrap(), QmlValue::Object(item0));
    assert_eq!(engine.get_property(item0, "current").unwrap(), QmlValue::Bool(true));

    engine.invoke(root, "increment", vec![]).unwrap();
    engine.flush();
    assert_eq!(num(engine.get_property(view, "currentIndex").unwrap()), 1.0);
    assert_eq!(engine.get_property(view, "currentItem").unwrap(), QmlValue::Object(item1));
    assert_eq!(engine.get_property(item0, "current").unwrap(), QmlValue::Bool(false));
    assert_eq!(engine.get_property(item1, "current").unwrap(), QmlValue::Bool(true));

    engine.invoke(root, "position", vec![QmlValue::Number(2.0), QmlValue::Number(0.0)]).unwrap();
    engine.flush();
    assert_eq!(num(engine.get_property(view, "contentY").unwrap()), 80.0);
    engine.invoke(root, "position", vec![QmlValue::Number(4.0), QmlValue::Number(2.0)]).unwrap();
    engine.flush();
    assert_eq!(num(engine.get_property(view, "contentY").unwrap()), 90.0);
    engine.invoke(root, "position", vec![QmlValue::Number(0.0), QmlValue::Number(1.0)]).unwrap();
    engine.flush();
    assert_eq!(num(engine.get_property(view, "contentY").unwrap()), 0.0);

    // Increasing the model count reuses all existing delegates, preserving per-delegate state.
    engine.set_property(item0, "localState", QmlValue::Number(99.0)).unwrap();
    engine.invoke(root, "setModel", vec![QmlValue::Number(7.0)]).unwrap();
    engine.flush();
    assert_eq!(num(engine.get_property(view, "count").unwrap()), 7.0);
    let item0_after = engine.invoke(root, "itemAtIndex", vec![QmlValue::Number(0.0)]).unwrap().as_object().unwrap();
    let item5 = engine.invoke(root, "itemAtIndex", vec![QmlValue::Number(5.0)]).unwrap().as_object().unwrap();
    assert_eq!(item0, item0_after);
    assert_eq!(num(engine.get_property(item0, "localState").unwrap()), 99.0);
    assert_eq!(num(engine.get_property(item5, "idx").unwrap()), 5.0);
    // Shrinking destroys only the extra delegates.
    engine.invoke(root, "setModel", vec![QmlValue::Number(2.0)]).unwrap();
    engine.flush();
    assert_eq!(num(engine.get_property(view, "count").unwrap()), 2.0);
    assert!(engine.object_ids().contains(&item0));
    assert!(!engine.object_ids().contains(&item5));
    assert_eq!(num(engine.get_property(view, "currentIndex").unwrap()), 1.0);
}

#[test]
fn listview_horizontal_and_gridview_layouts() {
    let mut engine = Engine::new();
    engine
        .load_str(
            r#"
            Item {
                id: root
                ListView {
                    id: horizontal
                    width: 200
                    height: 50
                    orientation: ListView.Horizontal
                    spacing: 5
                    model: 4
                    delegate: Item { width: 40; height: 20 }
                }
                GridView {
                    id: grid
                    width: 220
                    height: 300
                    cellWidth: 100
                    cellHeight: 50
                    spacing: 10
                    model: 5
                    delegate: Item { width: 100; height: 50 }
                }
                function gridItem(i) { return grid.itemAtIndex(i); }
                function gridPosition(i, mode) { grid.positionViewAtIndex(i, mode); }
            }
            "#,
        )
        .unwrap();
    engine.flush();
    let horizontal = find_id(&engine, "horizontal");
    let grid = find_id(&engine, "grid");
    let h0 = engine.get_property(horizontal, "count").unwrap();
    assert_eq!(num(h0), 4.0);
    let delegate_ids: Vec<ObjectId> = engine
        .object_ids()
        .into_iter()
        .filter(|id| {
            engine.parent(*id) == Some(horizontal)
                && engine
                    .object(*id)
                    .is_some_and(|obj| obj.type_name == "Item")
        })
        .collect();
    let h_item0 = delegate_ids
        .iter()
        .copied()
        .find(|id| num(engine.get_property(*id, "x").unwrap()) == 0.0)
        .unwrap();
    let h_item1 = delegate_ids
        .iter()
        .copied()
        .find(|id| num(engine.get_property(*id, "x").unwrap()) == 45.0)
        .unwrap();
    let h_item3 = delegate_ids
        .iter()
        .copied()
        .find(|id| num(engine.get_property(*id, "x").unwrap()) == 135.0)
        .unwrap();
    assert_eq!(engine.parent(h_item0), Some(horizontal));
    assert_eq!(engine.parent(h_item1), Some(horizontal));
    assert_eq!(num(engine.get_property(h_item3, "x").unwrap()), 135.0);
    assert_eq!(num(engine.get_property(horizontal, "contentWidth").unwrap()), 175.0);
    assert_eq!(num(engine.get_property(horizontal, "contentHeight").unwrap()), 50.0);

    assert_eq!(num(engine.get_property(grid, "count").unwrap()), 5.0);
    let positions: Vec<(f64, f64)> = (0..5)
        .map(|i| {
            let item = engine
                .invoke(find_id(&engine, "root"), "gridItem", vec![QmlValue::Number(i as f64)])
                .unwrap()
                .as_object()
                .unwrap();
            (
                num(engine.get_property(item, "x").unwrap()),
                num(engine.get_property(item, "y").unwrap()),
            )
        })
        .collect();
    assert_eq!(
        positions,
        vec![
            (0.0, 0.0),
            (110.0, 0.0),
            (0.0, 60.0),
            (110.0, 60.0),
            (0.0, 120.0),
        ]
    );
    assert_eq!(num(engine.get_property(grid, "contentWidth").unwrap()), 210.0);
    assert_eq!(num(engine.get_property(grid, "contentHeight").unwrap()), 170.0);
    assert_eq!(num(engine.get_property(grid, "currentIndex").unwrap()), 0.0);
    let grid_item0 = engine
        .invoke(find_id(&engine, "root"), "gridItem", vec![QmlValue::Number(0.0)])
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(engine.get_property(grid, "currentItem").unwrap(), QmlValue::Object(grid_item0));
}

#[test]
fn listview_sections_headers_and_current_section() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                property int sectionDelegates: 0
                ListView {
                    id: view
                    width: 200
                    height: 120
                    model: ListModel {
                        ListElement { sectionName: "A"; label: "a1" }
                        ListElement { sectionName: "A"; label: "a2" }
                        ListElement { sectionName: "B"; label: "b1" }
                    }
                    header: Component {
                        Item {
                            width: 100
                            height: 15
                            property string kind: "header"
                        }
                    }
                    section.property: "sectionName"
                    section.delegate: Component {
                        Item {
                            width: 80
                            height: 20
                            property string section: section
                            Component.onCompleted: root.sectionDelegates += 1
                        }
                    }
                    delegate: Component {
                        Item {
                            width: 100
                            height: 25
                            property string label: label
                            property string sectionLabel: ListView.section
                            property string currentSection: ListView.currentSection
                            property bool current: ListView.isCurrentItem
                        }
                    }
                }
                function item(i) { return view.itemAtIndex(i); }
                function select(i) { view.currentIndex = i; }
            }
            "#,
        )
        .unwrap();
    engine.flush();
    let view = find_id(&engine, "view");
    assert_eq!(num(engine.get_property(root, "sectionDelegates").unwrap()), 2.0);
    let header = engine
        .get_property(view, "headerItem")
        .unwrap()
        .as_object()
        .expect("header item created");
    assert_eq!(
        engine.get_property(header, "kind").unwrap(),
        QmlValue::String("header".into())
    );
    let item0 = engine.invoke(root, "item", vec![QmlValue::Number(0.0)]).unwrap().as_object().unwrap();
    let item1 = engine.invoke(root, "item", vec![QmlValue::Number(1.0)]).unwrap().as_object().unwrap();
    let item2 = engine.invoke(root, "item", vec![QmlValue::Number(2.0)]).unwrap().as_object().unwrap();
    assert_eq!(string(engine.get_property(item0, "label").unwrap()), "a1");
    assert_eq!(string(engine.get_property(item0, "sectionLabel").unwrap()), "A");
    assert_eq!(string(engine.get_property(item1, "sectionLabel").unwrap()), "A");
    assert_eq!(string(engine.get_property(item2, "sectionLabel").unwrap()), "B");
    assert_eq!(string(engine.get_property(view, "currentSection").unwrap()), "A");
    assert_eq!(string(engine.get_property(item0, "currentSection").unwrap()), "A");
    assert_eq!(engine.get_property(item0, "current").unwrap(), QmlValue::Bool(true));
    engine.invoke(root, "select", vec![QmlValue::Number(2.0)]).unwrap();
    engine.flush();
    assert_eq!(num(engine.get_property(view, "currentIndex").unwrap()), 2.0);
    assert_eq!(string(engine.get_property(view, "currentSection").unwrap()), "B");
    assert_eq!(string(engine.get_property(item2, "currentSection").unwrap()), "B");
    assert_eq!(engine.get_property(item2, "current").unwrap(), QmlValue::Bool(true));
    assert_eq!(engine.get_property(item0, "current").unwrap(), QmlValue::Bool(false));
}

#[test]
fn view_delegate_and_model_replacement_destroys_old_delegates() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                property int count: 0
                Component {
                    id: firstComp
                    Item { width: 20; height: 20; property int kind: 1; Component.onCompleted: root.count += 1 }
                }
                Component {
                    id: secondComp
                    Item { width: 20; height: 20; property int kind: 2; Component.onCompleted: root.count += 1 }
                }
                ListView {
                    id: view
                    width: 100
                    height: 100
                    model: 2
                    delegate: firstComp
                    Component.onCompleted: {}
                }
                function useSecond() { view.delegate = secondComp; }
                function item(i) { return view.itemAtIndex(i); }
            }
            "#,
        )
        .unwrap();
    engine.flush();
    let old0 = engine.invoke(root, "item", vec![QmlValue::Number(0.0)]).unwrap().as_object().unwrap();
    assert_eq!(num(engine.get_property(old0, "kind").unwrap()), 1.0);
    engine.invoke(root, "useSecond", vec![]).unwrap();
    engine.flush();
    assert!(!engine.object_ids().contains(&old0));
    let new0 = engine.invoke(root, "item", vec![QmlValue::Number(0.0)]).unwrap().as_object().unwrap();
    assert_ne!(old0, new0);
    assert_eq!(num(engine.get_property(new0, "kind").unwrap()), 2.0);
    assert_eq!(num(engine.get_property(root, "count").unwrap()), 4.0);
}
