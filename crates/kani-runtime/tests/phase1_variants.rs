use std::collections::BTreeMap;

use kani_runtime::{ObjectId, QmlValue, Runtime, RuntimeConfig, Screen};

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

fn num(value: QmlValue) -> f64 {
    value
        .as_f64()
        .unwrap_or_else(|| panic!("expected number, got {value:?}"))
}

fn string(value: QmlValue) -> String {
    match value {
        QmlValue::String(text) => text,
        other => panic!("expected string, got {other:?}"),
    }
}

#[test]
fn object_model_diffs_values_and_emits_insert_remove_signals() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            Item {
                id: root
                property int inserted: 0
                property int removed: 0
                property int insertedPre: 0
                property int removedPre: 0
                property int valuesChanged: 0
                QtObject { id: objA; property string name: "a" }
                QtObject { id: objB; property string name: "b" }
                QtObject { id: objC; property string name: "c" }
                ObjectModel { id: objectModel }
                Connections {
                    target: objectModel
                    function onObjectInsertedPre(object, index) { root.insertedPre += 1 }
                    function onObjectInsertedPost(object, index) { root.inserted += 1 }
                    function onObjectRemovedPre(object, index) { root.removedPre += 1 }
                    function onObjectRemovedPost(object, index) { root.removed += 1 }
                    function onValuesChanged() { root.valuesChanged += 1 }
                }
                Instantiator {
                    id: inst
                    model: objectModel
                    delegate: Component {
                        QtObject {
                            required property var modelData
                            property string tag: modelData.name
                            property int idx: index
                        }
                    }
                }
                function indexOf(object) { return objectModel.indexOf(object) }
                function tagAt(i) { return inst.objectAt(i).tag }
                function objectAt(i) { return inst.objectAt(i) }
                function count() { return inst.count }
            }
            "#,
        )
        .unwrap();
    runtime.engine_mut().flush();
    let model = find_id(&runtime, "objectModel");
    let inst = find_id(&runtime, "inst");
    let obj_a = find_id(&runtime, "objA");
    let obj_b = find_id(&runtime, "objB");
    let obj_c = find_id(&runtime, "objC");
    assert!(
        runtime
            .engine()
            .object(model)
            .and_then(|obj| obj.property("values"))
            .is_some_and(|property| property.readonly)
    );
    assert_eq!(num(runtime.engine().get_property(model, "count").unwrap_or(QmlValue::Number(0.0))), 0.0);

    runtime
        .engine_mut()
        .set_property(
            model,
            "values",
            QmlValue::Array(vec![QmlValue::Object(obj_a), QmlValue::Object(obj_b)]),
        )
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(runtime.engine().get_property(inst, "count").unwrap()), 2.0);
    assert_eq!(num(runtime.engine().get_property(root, "inserted").unwrap()), 2.0);
    assert_eq!(num(runtime.engine().get_property(root, "insertedPre").unwrap()), 2.0);
    assert!(num(runtime.engine().get_property(root, "valuesChanged").unwrap()) >= 1.0);
    assert_eq!(
        runtime.engine_mut().invoke(root, "indexOf", vec![QmlValue::Object(obj_a)]).unwrap(),
        QmlValue::Number(0.0)
    );
    assert_eq!(
        runtime.engine_mut().invoke(root, "indexOf", vec![QmlValue::Object(obj_c)]).unwrap(),
        QmlValue::Number(-1.0)
    );
    let delegate0 = runtime
        .engine_mut()
        .invoke(root, "objectAt", vec![QmlValue::Number(0.0)])
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(string(runtime.engine().get_property(delegate0, "tag").unwrap()), "a");

    let old_removed = num(runtime.engine().get_property(root, "removed").unwrap());
    runtime
        .engine_mut()
        .set_property(
            model,
            "values",
            QmlValue::Array(vec![
                QmlValue::Object(obj_b),
                QmlValue::Object(obj_a),
                QmlValue::Object(obj_c),
            ]),
        )
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(runtime.engine().get_property(inst, "count").unwrap()), 3.0);
    assert!(num(runtime.engine().get_property(root, "removed").unwrap()) > old_removed);
    assert_eq!(num(runtime.engine().get_property(root, "inserted").unwrap()), 4.0);
    let delegate0_after = runtime
        .engine_mut()
        .invoke(root, "objectAt", vec![QmlValue::Number(0.0)])
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(delegate0, delegate0_after);
    assert_eq!(string(runtime.engine().get_property(delegate0, "tag").unwrap()), "b");
    assert_eq!(string(runtime.engine_mut().invoke(root, "tagAt", vec![QmlValue::Number(2.0)]).unwrap()), "c");

    let extra_delegate = runtime
        .engine_mut()
        .invoke(root, "objectAt", vec![QmlValue::Number(2.0)])
        .unwrap()
        .as_object()
        .unwrap();
    runtime
        .engine_mut()
        .set_property(
            model,
            "values",
            QmlValue::Array(vec![QmlValue::Object(obj_b), QmlValue::Object(obj_c)]),
        )
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(runtime.engine().get_property(inst, "count").unwrap()), 2.0);
    assert!(runtime.engine().object_ids().contains(&delegate0));
    assert!(!runtime.engine().object_ids().contains(&extra_delegate));
    assert_eq!(string(runtime.engine_mut().invoke(root, "tagAt", vec![QmlValue::Number(1.0)]).unwrap()), "c");
}

#[test]
fn script_model_updates_values_signals_and_reuses_delegates() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            Item {
                id: root
                property int valuesChanges: 0
                property int objectPropChanges: 0
                ScriptModel {
                    id: scriptModel
                    values: ["a", "b"]
                }
                Connections {
                    target: scriptModel
                    function onValuesChanged() { root.valuesChanges += 1 }
                    function onObjectPropChanged() { root.objectPropChanges += 1 }
                }
                Repeater {
                    id: rep
                    model: scriptModel
                    Item {
                        required property var modelData
                        property string text: modelData
                        property int localState: 0
                    }
                }
                function setValues(values) { scriptModel.values = values; }
                function setObjectProp(name) { scriptModel.objectProp = name; }
                function repItem(i) { return rep.itemAt(i); }
                function textAt(i) { return rep.itemAt(i).text }
                function stateAt(i) { return rep.itemAt(i).localState }
                function setStateAt(i, value) { rep.itemAt(i).localState = value }
                function rowCount() { return scriptModel.rowCount() }
            }
            "#,
        )
        .unwrap();
    runtime.engine_mut().flush();
    let rep = find_id(&runtime, "rep");
    let model = find_id(&runtime, "scriptModel");
    assert_eq!(num(runtime.engine().get_property(rep, "count").unwrap()), 2.0);
    assert_eq!(num(runtime.engine_mut().invoke(root, "rowCount", vec![]).unwrap()), 2.0);
    let item0 = runtime
        .engine_mut()
        .invoke(root, "repItem", vec![QmlValue::Number(0.0)])
        .unwrap()
        .as_object()
        .unwrap();
    let item1 = runtime
        .engine_mut()
        .invoke(root, "repItem", vec![QmlValue::Number(1.0)])
        .unwrap()
        .as_object()
        .unwrap();
    runtime.engine_mut().invoke(root, "setStateAt", vec![QmlValue::Number(0.0), QmlValue::Number(5.0)]).unwrap();
    assert_eq!(string(runtime.engine().get_property(item0, "text").unwrap()), "a");

    runtime
        .engine_mut()
        .invoke(root, "setValues", vec![QmlValue::Array(vec![
            QmlValue::String("a".into()),
            QmlValue::String("b".into()),
            QmlValue::String("c".into()),
        ])])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(runtime.engine().get_property(rep, "count").unwrap()), 3.0);
    assert!(num(runtime.engine().get_property(root, "valuesChanges").unwrap()) >= 1.0);
    let item0_after = runtime
        .engine_mut()
        .invoke(root, "repItem", vec![QmlValue::Number(0.0)])
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(item0, item0_after);
    assert_eq!(string(runtime.engine_mut().invoke(root, "textAt", vec![QmlValue::Number(2.0)]).unwrap()), "c");
    assert_eq!(num(runtime.engine_mut().invoke(root, "stateAt", vec![QmlValue::Number(0.0)]).unwrap()), 5.0);

    runtime
        .engine_mut()
        .invoke(root, "setObjectProp", vec![QmlValue::String("id".into())])
        .unwrap();
    runtime.engine_mut().flush();
    assert!(num(runtime.engine().get_property(root, "objectPropChanges").unwrap()) >= 1.0);
    assert_eq!(string(runtime.engine().get_property(model, "objectProp").unwrap()), "id");

    runtime
        .engine_mut()
        .invoke(root, "setValues", vec![QmlValue::Array(vec![QmlValue::String("b".into())])])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(runtime.engine().get_property(rep, "count").unwrap()), 1.0);
    assert_eq!(item0, runtime
        .engine_mut()
        .invoke(root, "repItem", vec![QmlValue::Number(0.0)])
        .unwrap()
        .as_object()
        .unwrap());
    assert!(!runtime.engine().object_ids().contains(&item1));
    assert_eq!(string(runtime.engine_mut().invoke(root, "textAt", vec![QmlValue::Number(0.0)]).unwrap()), "b");
}

#[test]
fn variants_reuse_instances_track_instances_and_selection() {
    let mut runtime = Runtime::with_config(
        RuntimeConfig::isolated().with_screens(vec![Screen::new("DP-1", 1920, 1080, 1.0, true)]),
    );
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            Item {
                id: root
                property var items: [
                    { key: "wide", available: true, minWidth: 400 },
                    { key: "narrow", available: true, maxWidth: 399 }
                ]
                property int currentChanges: 0
                property int instanceChanges: 0
                Component {
                    id: alternate
                    Item {
                        required property var modelData
                        property string optionKey: modelData.key
                        property int kind: 2
                    }
                }
                Variants {
                    id: variants
                    model: root.items
                    availableWidth: 500
                    delegate: Component {
                        Item {
                            required property var modelData
                            property string optionKey: modelData.key
                            property int kind: 1
                            property int localState: 0
                        }
                    }
                }
                Connections {
                    target: variants
                    function onCurrentIndexChanged() { root.currentChanges += 1 }
                    function onInstancesChanged() { root.instanceChanges += 1 }
                }
                Variants {
                    id: inline
                    model: ["x", "y"]
                    Item {
                        required property string modelData
                        property string got: modelData
                    }
                }
                function setItems(items) { root.items = items; }
                function setWidth(width) { variants.availableWidth = width; }
                function useAlternate() { variants.delegate = alternate; }
                function setVariantState(i, value) { variants.instances[i].localState = value }
                function variantState(i) { return variants.instances[i].localState }
                function instanceCount() { return variants.instances.length }
                function keyAt(i) { return variants.itemAt(i).optionKey }
                function variantItem(i) { return variants.itemAt(i) }
                function inlineGot(i) { return inline.itemAt(i).got }
            }
            "#,
        )
        .unwrap();
    runtime.engine_mut().flush();
    let variants = find_id(&runtime, "variants");
    let inline = find_id(&runtime, "inline");
    assert_eq!(num(runtime.engine().get_property(variants, "count").unwrap()), 2.0);
    assert_eq!(num(runtime.engine_mut().invoke(root, "instanceCount", vec![]).unwrap()), 2.0);
    assert_eq!(num(runtime.engine().get_property(variants, "currentIndex").unwrap()), 0.0);
    assert_eq!(num(runtime.engine().get_property(inline, "count").unwrap()), 2.0);
    assert_eq!(string(runtime.engine_mut().invoke(root, "inlineGot", vec![QmlValue::Number(1.0)]).unwrap()), "y");
    let instance0 = runtime
        .engine_mut()
        .invoke(root, "variantItem", vec![QmlValue::Number(0.0)])
        .unwrap()
        .as_object()
        .unwrap();
    let instance1 = runtime
        .engine_mut()
        .invoke(root, "variantItem", vec![QmlValue::Number(1.0)])
        .unwrap()
        .as_object()
        .unwrap();
    runtime
        .engine_mut()
        .invoke(root, "setVariantState", vec![QmlValue::Number(0.0), QmlValue::Number(42.0)])
        .unwrap();

    runtime
        .engine_mut()
        .invoke(root, "setWidth", vec![QmlValue::Number(300.0)])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(runtime.engine().get_property(variants, "currentIndex").unwrap()), 1.0);
    assert!(num(runtime.engine().get_property(root, "currentChanges").unwrap()) >= 1.0);

    runtime
        .engine_mut()
        .invoke(
            root,
            "setItems",
            vec![QmlValue::Array(vec![
                QmlValue::Map(BTreeMap::from([
                    ("key".into(), QmlValue::String("wide".into())),
                    ("available".into(), QmlValue::Bool(true)),
                    ("minWidth".into(), QmlValue::Number(400.0)),
                ])),
                QmlValue::Map(BTreeMap::from([
                    ("key".into(), QmlValue::String("narrow".into())),
                    ("available".into(), QmlValue::Bool(true)),
                    ("maxWidth".into(), QmlValue::Number(399.0)),
                ])),
                QmlValue::Map(BTreeMap::from([
                    ("key".into(), QmlValue::String("extra".into())),
                    ("available".into(), QmlValue::Bool(true)),
                ])),
            ])],
        )
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(runtime.engine().get_property(variants, "count").unwrap()), 3.0);
    assert_eq!(num(runtime.engine_mut().invoke(root, "instanceCount", vec![]).unwrap()), 3.0);
    assert!(num(runtime.engine().get_property(root, "instanceChanges").unwrap()) >= 1.0);
    let instance0_after = runtime
        .engine_mut()
        .invoke(root, "variantItem", vec![QmlValue::Number(0.0)])
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(instance0, instance0_after);
    assert_eq!(num(runtime.engine_mut().invoke(root, "variantState", vec![QmlValue::Number(0.0)]).unwrap()), 42.0);
    assert_eq!(string(runtime.engine_mut().invoke(root, "keyAt", vec![QmlValue::Number(2.0)]).unwrap()), "extra");

    runtime
        .engine_mut()
        .invoke(
            root,
            "setItems",
            vec![QmlValue::Array(vec![QmlValue::Map(BTreeMap::from([
                ("key".into(), QmlValue::String("wide".into())),
                ("available".into(), QmlValue::Bool(true)),
                ("minWidth".into(), QmlValue::Number(400.0)),
            ]))])],
        )
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(runtime.engine().get_property(variants, "count").unwrap()), 1.0);
    assert_eq!(num(runtime.engine_mut().invoke(root, "instanceCount", vec![]).unwrap()), 1.0);
    assert!(runtime.engine().object_ids().contains(&instance0));
    assert!(!runtime.engine().object_ids().contains(&instance1));
    assert_eq!(num(runtime.engine().get_property(variants, "currentIndex").unwrap()), 0.0);

    runtime.engine_mut().invoke(root, "useAlternate", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert!(!runtime.engine().object_ids().contains(&instance0));
    let alternate0 = runtime
        .engine_mut()
        .invoke(root, "variantItem", vec![QmlValue::Number(0.0)])
        .unwrap()
        .as_object()
        .unwrap();
    assert_ne!(alternate0, instance0);
    assert_eq!(num(runtime.engine().get_property(alternate0, "kind").unwrap()), 2.0);

    // Destroying an instance externally removes it from count/instances.
    runtime.engine_mut().destroy_object(alternate0);
    runtime.engine_mut().flush();
    assert_eq!(num(runtime.engine().get_property(variants, "count").unwrap()), 0.0);
    assert_eq!(num(runtime.engine_mut().invoke(root, "instanceCount", vec![]).unwrap()), 0.0);
}
