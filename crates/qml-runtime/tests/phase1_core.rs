use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use qml_runtime::{
    BuiltinKind, Engine, EngineConfig, FunctionRef, ObjectId, QmlValue, TypeMetadata,
};
use qml_syntax::PropertyKind;

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let base = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!(
            "qml-phase1-test-{}-{}-{}",
            std::process::id(),
            tag,
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, contents).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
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

fn array_objects(value: QmlValue) -> Vec<ObjectId> {
    value
        .as_array()
        .expect("expected array")
        .iter()
        .map(|item| item.as_object().expect("expected object in array"))
        .collect()
}

fn rect_numbers(value: QmlValue) -> (f64, f64, f64, f64) {
    let QmlValue::Map(map) = value else {
        panic!("expected childrenRect map");
    };
    let number = |key: &str| {
        map.get(key)
            .and_then(QmlValue::as_f64)
            .unwrap_or_else(|| panic!("missing childrenRect.{key}"))
    };
    (
        number("x"),
        number("y"),
        number("width"),
        number("height"),
    )
}

#[test]
fn default_property_alias_routes_children_and_dynamic_lists() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            Item {
                id: outer
                width: 200
                height: 150
                property int contentCount: content.length
                default property alias content: contentItem.data
                Item {
                    id: contentItem
                    width: 100
                    height: 100
                }
                Item {
                    id: childA
                    x: 10
                    y: 20
                    width: 30
                    height: 40
                }
                Item {
                    id: childB
                    x: 5
                    y: 2
                    width: 10
                    height: 8
                }
                function contentLength() { return outer.content.length; }
                function dataLength() { return contentItem.data.length; }
            }
            "#,
        )
        .unwrap();
    let content_item = find_id(&engine, "contentItem");
    let child_a = find_id(&engine, "childA");
    let child_b = find_id(&engine, "childB");

    assert_eq!(engine.parent(content_item), Some(root));
    assert_eq!(engine.parent(child_a), Some(content_item));
    assert_eq!(engine.parent(child_b), Some(content_item));

    // Routed children live in the alias target's children/data lists.
    assert_eq!(
        array_objects(engine.get_property(content_item, "children").unwrap()),
        vec![child_a, child_b]
    );
    assert_eq!(
        array_objects(engine.get_property(content_item, "data").unwrap()),
        vec![child_a, child_b]
    );
    // The outer object only directly owns contentItem.
    assert_eq!(
        array_objects(engine.get_property(root, "children").unwrap()),
        vec![content_item]
    );
    assert_eq!(
        array_objects(engine.get_property(root, "data").unwrap()),
        vec![content_item]
    );
    // The alias reads through to contentItem.data.
    assert_eq!(
        array_objects(engine.get_property(root, "content").unwrap()),
        vec![child_a, child_b]
    );
    assert_eq!(
        engine.get_property(root, "contentCount").unwrap(),
        QmlValue::Number(2.0)
    );
    assert_eq!(
        engine.invoke(root, "contentLength", vec![]).unwrap(),
        QmlValue::Number(2.0)
    );
    assert_eq!(
        engine.invoke(root, "dataLength", vec![]).unwrap(),
        QmlValue::Number(2.0)
    );

    // childrenRect is derived from direct children geometry.
    assert_eq!(
        rect_numbers(engine.get_property(content_item, "childrenRect").unwrap()),
        (5.0, 2.0, 35.0, 58.0)
    );
    assert_eq!(
        rect_numbers(engine.get_property(root, "childrenRect").unwrap()),
        (0.0, 0.0, 100.0, 100.0)
    );
    assert_eq!(
        engine.get_property(content_item, "childrenRect").unwrap(),
        engine.get_property(content_item, "childrenRect").unwrap()
    );

    // Empty childrenRect stays a zero map.
    assert_eq!(
        rect_numbers(engine.get_property(child_a, "childrenRect").unwrap()),
        (0.0, 0.0, 0.0, 0.0)
    );
}

#[test]
fn metadata_default_property_routes_children_to_property_object() {
    let mut engine = Engine::new();
    engine.register_type(
        TypeMetadata::new("Container")
            .with_property("content", PropertyKind::Var, QmlValue::Undefined)
            .with_default_property("content"),
    );
    let root = engine
        .load_str(
            r#"
            Container {
                id: container
                content: Item {
                    id: holder
                    width: 10
                    height: 10
                }
                Item {
                    id: routed
                    x: 2
                    y: 3
                    width: 4
                    height: 5
                }
            }
            "#,
        )
        .unwrap();
    let holder = find_id(&engine, "holder");
    let routed = find_id(&engine, "routed");
    assert_eq!(
        engine.get_property(root, "content").unwrap(),
        QmlValue::Object(holder)
    );
    assert_eq!(engine.parent(routed), Some(holder));
    assert_eq!(engine.children(holder), &[routed]);
    assert_eq!(
        array_objects(engine.get_property(root, "children").unwrap()),
        vec![holder]
    );
}

#[test]
fn file_component_default_property_alias_routes_usage_children() {
    let dir = TempDir::new("alias-file");
    dir.write(
        "Surface.qml",
        r#"
        Item {
            id: root
            default property alias content: contentItem.data
            Item {
                id: contentItem
                width: 50
                height: 50
            }
        }
        "#,
    );
    let main = dir.write(
        "main.qml",
        r#"
        Item {
            id: outer
            Surface {
                id: surface
                width: 100
                height: 100
                Item {
                    id: child
                    x: 1
                    y: 2
                    width: 3
                    height: 4
                }
            }
        }
        "#,
    );
    let mut engine = Engine::new();
    let root = engine.load_file(&main).unwrap();
    let surface = find_id(&engine, "surface");
    let child = find_id(&engine, "child");
    let content_item = find_id(&engine, "contentItem");

    assert_eq!(engine.parent(surface), Some(root));
    assert_eq!(engine.parent(child), Some(content_item));
    assert_eq!(engine.children(content_item), &[child]);
    assert_eq!(
        array_objects(engine.get_property(surface, "content").unwrap()),
        vec![child]
    );
    assert_eq!(
        array_objects(engine.get_property(content_item, "data").unwrap()),
        vec![child]
    );
    assert_eq!(
        array_objects(engine.get_property(surface, "children").unwrap()),
        vec![content_item]
    );
    assert_eq!(
        rect_numbers(engine.get_property(content_item, "childrenRect").unwrap()),
        (1.0, 2.0, 3.0, 4.0)
    );
}

#[test]
fn qml_functions_are_exposed_as_function_values() {
    let mut engine = Engine::new();
    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                property int value: 5
                property int shadow: 9
                property string fnType: typeof root.double
                property string missingType: typeof root.doesNotExist
                property string propType: typeof root.value
                property string shadowType: typeof root.shadow
                property int computed: root.double(4)
                function double(n) { return n * 2; }
                function shadow() { return 77; }
                function callDouble(n) { return root.double(n); }
                function getDouble() { return root.double; }
                function callStored(n) { var f = root.double; return f(n); }
                function readShadow() { return root.shadow; }
            }
            "#,
        )
        .unwrap();
    assert_eq!(
        engine.get_property(root, "fnType").unwrap(),
        QmlValue::String("function".into())
    );
    assert_eq!(
        engine.get_property(root, "missingType").unwrap(),
        QmlValue::String("undefined".into())
    );
    assert_eq!(
        engine.get_property(root, "propType").unwrap(),
        QmlValue::String("number".into())
    );
    assert_eq!(
        engine.get_property(root, "shadowType").unwrap(),
        QmlValue::String("number".into())
    );
    assert_eq!(
        engine.get_property(root, "computed").unwrap(),
        QmlValue::Number(8.0)
    );
    assert_eq!(
        engine.invoke(root, "callDouble", vec![QmlValue::Number(6.0)]).unwrap(),
        QmlValue::Number(12.0)
    );
    assert_eq!(
        engine.invoke(root, "callStored", vec![QmlValue::Number(3.0)]).unwrap(),
        QmlValue::Number(6.0)
    );
    assert_eq!(
        engine.invoke(root, "getDouble", vec![]).unwrap(),
        QmlValue::Function(FunctionRef::Qml {
            owner: root,
            name: "double".into(),
        })
    );
    // A QML function does not shadow a declared property of the same name.
    assert_eq!(
        engine.invoke(root, "readShadow", vec![]).unwrap(),
        QmlValue::Number(9.0)
    );
}

#[test]
fn loader_emits_loaded_once_and_again_on_source_change() {
    let dir = TempDir::new("loader-loaded");
    let a = dir.write("A.qml", "Item { property int v: 1 }");
    let b = dir.write("B.qml", "Item { property int v: 2 }");
    assert!(a.is_file() && b.is_file());
    let main = dir.write(
        "main.qml",
        r#"
        Item {
            id: root
            property int loadedCount: 0
            property int lastValue: 0
            Loader {
                id: loader
                source: "A.qml"
                onLoaded: {
                    root.loadedCount += 1;
                    root.lastValue = item ? item.v : -1;
                }
            }
            function switchToB() { loader.source = "B.qml"; }
            function switchToA() { loader.source = "A.qml"; }
        }
        "#,
    );
    let mut engine = Engine::new();
    let root = engine.load_file(&main).unwrap();
    let loader = find_id(&engine, "loader");
    let first = engine
        .get_property(loader, "item")
        .unwrap()
        .as_object()
        .expect("initial loader item");
    assert_eq!(
        engine.get_property(root, "loadedCount").unwrap(),
        QmlValue::Number(1.0)
    );
    assert_eq!(
        engine.get_property(root, "lastValue").unwrap(),
        QmlValue::Number(1.0)
    );

    // Extra flushes must not re-emit for the same loaded item.
    engine.flush();
    engine.flush();
    assert_eq!(
        engine.get_property(root, "loadedCount").unwrap(),
        QmlValue::Number(1.0)
    );

    engine.invoke(root, "switchToB", vec![]).unwrap();
    engine.flush();
    let second = engine
        .get_property(loader, "item")
        .unwrap()
        .as_object()
        .expect("second loader item");
    assert_ne!(first, second);
    assert_eq!(
        engine.get_property(root, "loadedCount").unwrap(),
        QmlValue::Number(2.0)
    );
    assert_eq!(
        engine.get_property(root, "lastValue").unwrap(),
        QmlValue::Number(2.0)
    );
    engine.flush();
    assert_eq!(
        engine.get_property(root, "loadedCount").unwrap(),
        QmlValue::Number(2.0)
    );

    engine.invoke(root, "switchToA", vec![]).unwrap();
    engine.flush();
    assert_eq!(
        engine.get_property(root, "loadedCount").unwrap(),
        QmlValue::Number(3.0)
    );
    assert_eq!(
        engine.get_property(root, "lastValue").unwrap(),
        QmlValue::Number(1.0)
    );
}

#[test]
fn lazyloader_emits_loaded_on_async_completion() {
    let mut engine = Engine::with_config(EngineConfig {
        async_budget: 1,
        ..EngineConfig::default()
    });
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                property int loadedCount: 0
                LazyLoader {
                    id: lazy
                    active: true
                    activeAsync: true
                    sourceComponent: Component {
                        Item { property int value: 3 }
                    }
                    onLoaded: root.loadedCount += 1
                }
            }
            "#,
        )
        .unwrap();
    let lazy = find_id(&engine, "lazy");
    for _ in 0..100 {
        engine.flush();
        if engine
            .get_property(lazy, "status")
            .ok()
            .and_then(|value| value.as_f64())
            == Some(1.0)
        {
            break;
        }
    }
    let item = engine
        .get_property(lazy, "item")
        .unwrap()
        .as_object()
        .expect("lazyloader item ready");
    assert_eq!(
        engine.get_property(item, "value").unwrap(),
        QmlValue::Number(3.0)
    );
    assert_eq!(
        engine.get_property(root, "loadedCount").unwrap(),
        QmlValue::Number(1.0)
    );
    engine.flush();
    engine.flush();
    assert_eq!(
        engine.get_property(root, "loadedCount").unwrap(),
        QmlValue::Number(1.0)
    );
}

#[test]
fn repeater_and_variants_instantiate_map_models() {
    let mut engine = Engine::new();
    engine.register_type(
        TypeMetadata::new("Variants")
            .with_builtin(BuiltinKind::Repeater)
            .with_property("model", PropertyKind::Var, QmlValue::Array(Vec::new()))
            .with_property("delegate", PropertyKind::Var, QmlValue::Undefined)
            .with_readonly_property("count", PropertyKind::Int, QmlValue::Number(0.0))
            .with_method("itemAt", &["index"], "Return the delegate item at index"),
    );
    let root = engine
        .load_str(
            r#"
            Item {
                id: root
                property var mapModel: ({
                    count: 2,
                    values: [
                        { name: "first", amount: 10 },
                        { name: "second", amount: 20 }
                    ]
                })
                property QtObject firstObj: QtObject { property string tag: "obj-a" }
                property QtObject secondObj: QtObject { property string tag: "obj-b" }
                property var objectMap: ({ count: 2, values: [firstObj, secondObj] })
                Repeater {
                    id: mapRep
                    model: root.mapModel
                    delegate: Item {
                        property string label: modelData.name
                        property int amount: modelData.amount
                        property string directName: name
                        property int idx: index
                    }
                }
                Repeater {
                    id: objectRep
                    model: root.objectMap
                    delegate: Item {
                        property string tag: modelData.tag
                        property int idx: index
                    }
                }
                Variants {
                    id: variants
                    model: ({
                        count: 2,
                        values: ["alpha", "beta"]
                    })
                    delegate: Component {
                        Item {
                            property string text: modelData
                            property int idx: index
                        }
                    }
                }
                function repAt(rep, index, property) {
                    return rep.itemAt(index)[property];
                }
                function variantText(i) { return variants.itemAt(i).text; }
                function variantIndex(i) { return variants.itemAt(i).idx; }
            }
            "#,
        )
        .unwrap();
    let map_rep = find_id(&engine, "mapRep");
    let object_rep = find_id(&engine, "objectRep");
    let variants = find_id(&engine, "variants");

    assert_eq!(
        engine.get_property(map_rep, "count").unwrap(),
        QmlValue::Number(2.0)
    );
    assert_eq!(
        engine
            .invoke(
                root,
                "repAt",
                vec![
                    QmlValue::Object(map_rep),
                    QmlValue::Number(0.0),
                    QmlValue::String("label".into()),
                ],
            )
            .unwrap(),
        QmlValue::String("first".into())
    );
    assert_eq!(
        engine
            .invoke(
                root,
                "repAt",
                vec![
                    QmlValue::Object(map_rep),
                    QmlValue::Number(1.0),
                    QmlValue::String("amount".into()),
                ],
            )
            .unwrap(),
        QmlValue::Number(20.0)
    );
    assert_eq!(
        engine
            .invoke(
                root,
                "repAt",
                vec![
                    QmlValue::Object(map_rep),
                    QmlValue::Number(1.0),
                    QmlValue::String("directName".into()),
                ],
            )
            .unwrap(),
        QmlValue::String("second".into())
    );
    assert_eq!(
        engine
            .invoke(
                root,
                "repAt",
                vec![
                    QmlValue::Object(map_rep),
                    QmlValue::Number(1.0),
                    QmlValue::String("idx".into()),
                ],
            )
            .unwrap(),
        QmlValue::Number(1.0)
    );

    assert_eq!(
        engine.get_property(object_rep, "count").unwrap(),
        QmlValue::Number(2.0)
    );
    assert_eq!(
        engine
            .invoke(
                root,
                "repAt",
                vec![
                    QmlValue::Object(object_rep),
                    QmlValue::Number(1.0),
                    QmlValue::String("tag".into()),
                ],
            )
            .unwrap(),
        QmlValue::String("obj-b".into())
    );

    assert_eq!(
        engine.get_property(variants, "count").unwrap(),
        QmlValue::Number(2.0)
    );
    assert_eq!(
        engine.invoke(root, "variantText", vec![QmlValue::Number(1.0)]).unwrap(),
        QmlValue::String("beta".into())
    );
    assert_eq!(
        engine.invoke(root, "variantIndex", vec![QmlValue::Number(1.0)]).unwrap(),
        QmlValue::Number(1.0)
    );
}
