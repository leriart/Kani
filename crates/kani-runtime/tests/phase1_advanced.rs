use std::collections::BTreeMap;
use std::path::PathBuf;

use kani_runtime::{Runtime, RuntimeConfig};
use qml_runtime::{ObjectId, QmlValue};

fn find_id(runtime: &Runtime, id_name: &str) -> ObjectId {
    runtime
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            runtime
                .engine()
                .object(*id)
                .and_then(|object| object.id_name.as_deref())
                == Some(id_name)
        })
        .unwrap_or_else(|| panic!("id {id_name} not found"))
}

fn number(runtime: &Runtime, object: ObjectId, name: &str) -> f64 {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::Number(value) => value,
        other => panic!("expected number {name}: {other:?}"),
    }
}

fn boolean(runtime: &Runtime, object: ObjectId, name: &str) -> bool {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::Bool(value) => value,
        other => panic!("expected bool {name}: {other:?}"),
    }
}

fn string(runtime: &Runtime, object: ObjectId, name: &str) -> String {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::String(value) => value,
        other => panic!("expected string {name}: {other:?}"),
    }
}

fn map(runtime: &Runtime, object: ObjectId, name: &str) -> BTreeMap<String, QmlValue> {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::Map(value) => value,
        other => panic!("expected map {name}: {other:?}"),
    }
}

fn color_list(runtime: &Runtime, object: ObjectId, name: &str) -> Vec<String> {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::Array(values) => values
            .into_iter()
            .map(|value| value.to_js_string())
            .collect(),
        other => panic!("expected array {name}: {other:?}"),
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kani-phase1-adv-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xedb88320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = kind.to_vec();
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    out
}

fn make_png(width: u32, height: u32, rgba_pixels: &[[u8; 4]]) -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..height as usize {
        raw.push(0u8);
        for x in 0..width as usize {
            let p = rgba_pixels[y * width as usize + x];
            raw.extend_from_slice(&p);
        }
    }
    // zlib stream using stored (uncompressed) DEFLATE blocks.
    let mut zlib = vec![0x78, 0x01];
    let mut offset = 0usize;
    while offset < raw.len() {
        let chunk_len = (raw.len() - offset).min(65535);
        let final_flag = if offset + chunk_len >= raw.len() { 1u8 } else { 0u8 };
        zlib.push(final_flag);
        let len = chunk_len as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(&raw[offset..offset + chunk_len]);
        offset += chunk_len;
    }
    let a = 1u32;
    let b = 0u32;
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &byte in &raw {
        s1 = (s1 + byte as u32) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    let adler = (s2 << 16) | s1;
    let _ = (a, b);
    zlib.extend_from_slice(&adler.to_be_bytes());

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    png.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
    png.extend_from_slice(&png_chunk(b"IDAT", &zlib));
    png.extend_from_slice(&png_chunk(b"IEND", &[]));
    png
}

#[test]
fn easing_curve_covers_curves_and_interpolation() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            Item {
                id: root
                property int changes: 0
                EasingCurve { id: linear; curve: "Linear"; onCurveChanged: root.changes += 1 }
                EasingCurve { id: quad; curve: Easing.InQuad }
                EasingCurve { id: cubic; curve: "InOutCubic" }
                EasingCurve { id: sine; curve: "OutSine" }
                EasingCurve { id: expo; curve: "InExpo" }
                EasingCurve { id: circ; curve: "InOutCirc" }
                EasingCurve { id: elastic; curve: "OutElastic" }
                EasingCurve { id: back; curve: "InBack" }
                EasingCurve { id: bounce; curve: "OutBounce" }
                EasingCurve { id: pointCurve; curve: "Linear" }
                EasingCurve { id: rectCurve; curve: "Linear" }
                property real linMid: linear.valueAt(0.5)
                property real quadMid: quad.valueAt(0.5)
                property real cubicQuarter: cubic.valueAt(0.25)
                property real sineMid: sine.valueAt(0.5)
                property real expoMid: expo.valueAt(0.5)
                property real circMid: circ.valueAt(0.5)
                property real elasticMid: elastic.valueAt(0.5)
                property real backMid: back.valueAt(0.5)
                property real bounceMid: bounce.valueAt(0.5)
                property real interpolated: linear.interpolate(0.25, 10, 50)
                property var point: pointCurve.interpolate(0.5, Qt.point(0, 10), Qt.point(20, 30))
                property var rect: rectCurve.interpolate(0.5, Qt.rect(0, 0, 10, 20), Qt.rect(100, 200, 30, 60))
                function changeCurve() { linear.curve = "OutQuad" }
            }
            "#,
        )
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(number(&runtime, root, "linMid"), 0.5);
    assert!((number(&runtime, root, "quadMid") - 0.25).abs() < 1e-9);
    assert!((number(&runtime, root, "cubicQuarter") - 0.0625).abs() < 1e-9);
    assert!((number(&runtime, root, "sineMid") - 0.70710678).abs() < 1e-6);
    assert!((number(&runtime, root, "expoMid") - 0.03125).abs() < 1e-9);
    assert!((number(&runtime, root, "circMid") - 0.5).abs() < 1e-9);
    assert!(number(&runtime, root, "elasticMid") > 0.5);
    assert!(number(&runtime, root, "backMid") < 0.0);
    assert!(number(&runtime, root, "bounceMid") > 0.0);
    assert!((number(&runtime, root, "interpolated") - 20.0).abs() < 1e-9);
    let point = map(&runtime, root, "point");
    assert!((point["x"].as_f64().unwrap() - 10.0).abs() < 1e-9);
    assert!((point["y"].as_f64().unwrap() - 20.0).abs() < 1e-9);
    let rect = map(&runtime, root, "rect");
    assert!((rect["width"].as_f64().unwrap() - 20.0).abs() < 1e-9);
    assert!((rect["height"].as_f64().unwrap() - 40.0).abs() < 1e-9);

    let before_change = number(&runtime, root, "changes");
    runtime.engine_mut().invoke(root, "changeCurve", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(number(&runtime, root, "changes"), before_change + 1.0);
    let linear = find_id(&runtime, "linear");
    assert_eq!(string(&runtime, linear, "curve"), "OutQuad");
    // Verify the curve actually updates.
    let qml = runtime
        .load_str(
            r#"
            import Quickshell
            EasingCurve { id: c; curve: Easing.OutCubic; property real at: c.valueAt(0.5) }
            "#,
        )
        .unwrap();
    runtime.engine_mut().flush();
    assert!((number(&runtime, qml, "at") - 0.875).abs() < 1e-9);
}

#[test]
fn persistent_properties_reload_and_disk_storage() {
    let dir = temp_dir("persistent");
    let config = RuntimeConfig::isolated().with_env("XDG_STATE_HOME", dir.to_string_lossy());
    let source = r#"
        import QtQuick
        import Quickshell
        Item {
            id: root
            property int loadedCount: 0
            property int reloadedCount: 0
            PersistentProperties {
                id: pp
                reloadableId: "phase1-advanced-test"
                property int count: 0
                property string label: "initial"
                property bool flag: false
                property var values: [1, 2]
                onLoaded: root.loadedCount += 1
                onReloaded: root.reloadedCount += 1
            }
            function setCount(value) { pp.count = value }
            function setDynamic(value) { pp.dynamicValue = value }
            property int count: pp.count
            property string label: pp.label
            property bool flag: pp.flag
            property var values: pp.values
            property var dynamicValue: pp.dynamicValue
        }
    "#;
    let baseline;
    {
        let mut runtime = Runtime::with_config(config.clone());
        baseline = runtime.engine().object_ids().len();
        let root = runtime.load_str(source).unwrap();
        runtime.engine_mut().flush();
        let pp = find_id(&runtime, "pp");
        assert_eq!(number(&runtime, pp, "count"), 0.0);
        assert_eq!(number(&runtime, root, "loadedCount"), 1.0);
        assert_eq!(number(&runtime, root, "reloadedCount"), 0.0);

        runtime
            .engine_mut()
            .set_property(pp, "count", QmlValue::Number(7.0))
            .unwrap();
        runtime
            .engine_mut()
            .set_property(pp, "label", QmlValue::String("saved".into()))
            .unwrap();
        runtime
            .engine_mut()
            .set_property(pp, "flag", QmlValue::Bool(true))
            .unwrap();
        runtime
            .engine_mut()
            .invoke(root, "setDynamic", vec![QmlValue::Number(42.0)])
            .unwrap();
        runtime.engine_mut().flush();
        assert_eq!(number(&runtime, root, "count"), 7.0);

        // Runtime reload restores saved values and fires loaded + reloaded.
        let root2 = runtime.reload_str(source).unwrap();
        runtime.engine_mut().flush();
        let pp2 = find_id(&runtime, "pp");
        assert_eq!(number(&runtime, pp2, "count"), 7.0);
        assert_eq!(string(&runtime, pp2, "label"), "saved");
        assert_eq!(number(&runtime, root2, "loadedCount"), 1.0);
        assert_eq!(number(&runtime, root2, "reloadedCount"), 1.0);
        assert_eq!(number(&runtime, pp2, "dynamicValue"), 42.0);

        runtime.engine_mut().destroy_object(root2);
        assert_eq!(runtime.engine().object_ids().len(), baseline);
    }
    let state_dir = dir.join("kani").join("quickshell").join("persistent-properties");
    assert!(state_dir.is_dir(), "expected persistent dir at {}", state_dir.display());
    let entries: Vec<_> = std::fs::read_dir(&state_dir).unwrap().collect();
    assert!(!entries.is_empty());

    // New runtime instance restores from the persisted file/memory store.
    let mut runtime2 = Runtime::with_config(config);
    let root = runtime2.load_str(source).unwrap();
    runtime2.engine_mut().flush();
    let pp = find_id(&runtime2, "pp");
    assert_eq!(number(&runtime2, pp, "count"), 7.0);
    assert_eq!(string(&runtime2, pp, "label"), "saved");
    assert_eq!(boolean(&runtime2, pp, "flag"), true);
    match runtime2.engine().get_property(root, "values").unwrap() {
        QmlValue::Array(values) => {
            assert_eq!(values.len(), 2);
            assert_eq!(values[0], QmlValue::Number(1.0));
            assert_eq!(values[1], QmlValue::Number(2.0));
        }
        other => panic!("expected array values: {other:?}"),
    }
    assert_eq!(number(&runtime2, root, "reloadedCount"), 1.0);
    assert_eq!(number(&runtime2, pp, "dynamicValue"), 42.0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bound_component_instantiates_binds_sizes_and_cleans_up() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let baseline = runtime.engine().object_ids().len();
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            Item {
                id: root
                property int loaded: 0
                BoundComponent {
                    id: bc
                    sourceComponent: Component {
                        Item {
                            property string label: "default"
                            implicitWidth: 120
                            implicitHeight: 45
                        }
                    }
                    property string label: "hello"
                    onLoaded: root.loaded += 1
                }
                BoundComponent {
                    id: empty
                }
                property var item: bc.item
                property string childLabel: bc.item ? bc.item.label : ""
                property real iw: bc.implicitWidth
                property real ih: bc.implicitHeight
                function updateFromRoot(value) { bc.label = value }
            }
            "#,
        )
        .unwrap();
    runtime.engine_mut().flush();
    let bc = find_id(&runtime, "bc");
    assert_eq!(number(&runtime, root, "loaded"), 1.0);
    let item = runtime
        .engine()
        .get_property(bc, "item")
        .unwrap()
        .as_object()
        .expect("bound item");
    assert_eq!(string(&runtime, item, "label"), "hello");
    assert_eq!(string(&runtime, root, "childLabel"), "hello");
    assert_eq!(number(&runtime, bc, "implicitWidth"), 120.0);
    assert_eq!(number(&runtime, bc, "implicitHeight"), 45.0);
    assert_eq!(number(&runtime, root, "iw"), 120.0);
    assert_eq!(number(&runtime, root, "ih"), 45.0);

    runtime
        .engine_mut()
        .invoke(root, "updateFromRoot", vec![QmlValue::String("world".into())])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(string(&runtime, item, "label"), "world");

    runtime
        .engine_mut()
        .set_property(item, "implicitHeight", QmlValue::Number(66.0))
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(number(&runtime, bc, "implicitHeight"), 66.0);

    // Source path loading through the internal loader.
    let dir = temp_dir("bound-src");
    let comp_path = dir.join("Comp.qml");
    std::fs::write(
        &comp_path,
        "import QtQuick\nItem { property int answer: 42; width: 30; height: 40 }\n",
    )
    .unwrap();
    let source2 = format!(
        r#"
        import QtQuick
        import Quickshell
        Item {{
            id: root
            property int loaded: 0
            BoundComponent {{
                id: bc2
                source: "{}"
                onLoaded: root.loaded += 1
            }}
            property var item: bc2.item
        }}
        "#,
        comp_path.to_string_lossy()
    );
    let root2 = runtime.load_str(&source2).unwrap();
    let bc2 = find_id(&runtime, "bc2");
    let item2 = runtime
        .engine()
        .get_property(bc2, "item")
        .unwrap()
        .as_object()
        .expect("bound source item");
    assert_eq!(number(&runtime, item2, "answer"), 42.0);
    assert_eq!(number(&runtime, bc2, "implicitWidth"), 30.0);
    assert_eq!(number(&runtime, bc2, "implicitHeight"), 40.0);
    assert_eq!(number(&runtime, root2, "loaded"), 1.0);
    let _ = std::fs::remove_file(&comp_path);
    let _ = std::fs::remove_dir_all(&dir);

    // Destroy all roots and verify no native/group objects leak.
    runtime.engine_mut().destroy_object(root);
    runtime.engine_mut().destroy_object(root2);
    assert_eq!(runtime.engine().object_ids().len(), baseline);
}

#[test]
fn retainable_and_lock_model_refcounts_and_cleanup() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let baseline = runtime.engine().object_ids().len();
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            Item {
                id: root
                property bool dropped: false
                property bool retainedSeen: false
                property int retainedEvents: 0
                property int lockAbout: 0
                property int lockDropped: 0
                property int targetAbout: 0
                property int targetDropped: 0
                property bool lockLocked: true
                property bool lockRetained: true
                Item {
                    id: target
                    Retainable.onRetainedChanged: {
                        root.retainedEvents += 1;
                        root.retainedSeen = Retainable.retained;
                    }
                    Retainable.onDropped: { root.dropped = true; root.targetDropped += 1 }
                    Retainable.onAboutToDestroy: root.targetAbout += 1
                    function lock() { Retainable.lock() }
                    function unlock() { Retainable.unlock() }
                    function force() { Retainable.forceUnlock() }
                    function isRetained() { return Retainable.retained }
                }
                RetainableLock {
                    id: lock
                    object: target
                    locked: true
                    onAboutToDestroy: root.lockAbout += 1
                    onDropped: root.lockDropped += 1
                }
                property bool targetRetained: target.isRetained()
                property bool lockRetainedValue: lock.retained
            }
            "#,
        )
        .unwrap();
    runtime.engine_mut().flush();
    let target = find_id(&runtime, "target");
    let lock = find_id(&runtime, "lock");
    assert_eq!(boolean(&runtime, root, "targetRetained"), true);
    assert_eq!(boolean(&runtime, root, "lockRetainedValue"), true);
    assert_eq!(boolean(&runtime, lock, "retained"), true);

    let initial_events = number(&runtime, root, "retainedEvents");
    assert_eq!(initial_events, 1.0);
    assert_eq!(boolean(&runtime, root, "retainedSeen"), true);
    runtime.engine_mut().invoke(target, "lock", vec![]).unwrap();
    runtime.engine_mut().flush();
    // Retain count went 1 -> 2; retained flag did not change.
    assert_eq!(number(&runtime, root, "retainedEvents"), initial_events);

    runtime.engine_mut().invoke(target, "unlock", vec![]).unwrap();
    runtime.engine_mut().flush();
    // Lock from RetainableLock still holds.
    assert_eq!(boolean(&runtime, lock, "retained"), true);
    assert!(!boolean(&runtime, root, "dropped"));

    // Releasing the RetainableLock drops the final reference.
    runtime
        .engine_mut()
        .set_property(lock, "locked", QmlValue::Bool(false))
        .unwrap();
    runtime.engine_mut().flush();
    assert!(boolean(&runtime, root, "dropped"));
    assert_eq!(boolean(&runtime, lock, "retained"), false);
    assert!(number(&runtime, root, "lockDropped") >= 1.0);
    let retained_state = runtime.engine_mut().invoke(target, "isRetained", vec![]).unwrap();
    assert_eq!(retained_state, QmlValue::Bool(false));

    // forceUnlock releases all nested locks.
    runtime
        .engine_mut()
        .invoke(target, "lock", vec![])
        .unwrap();
    runtime
        .engine_mut()
        .invoke(target, "lock", vec![])
        .unwrap();
    runtime.engine_mut().flush();
    let retained_after_locks = runtime
        .engine_mut()
        .invoke(target, "isRetained", vec![])
        .unwrap();
    assert_eq!(retained_after_locks, QmlValue::Bool(true));
    runtime
        .engine_mut()
        .invoke(target, "force", vec![])
        .unwrap();
    runtime.engine_mut().flush();
    let retained_after_force = runtime
        .engine_mut()
        .invoke(target, "isRetained", vec![])
        .unwrap();
    assert_eq!(retained_after_force, QmlValue::Bool(false));

    // Lock can acquire another locked target and cleans up on destroy.
    runtime
        .engine_mut()
        .set_property(lock, "object", QmlValue::Object(target))
        .unwrap();
    runtime
        .engine_mut()
        .set_property(lock, "locked", QmlValue::Bool(true))
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(boolean(&runtime, lock, "retained"), true);
    runtime.engine_mut().destroy_object(target);
    runtime.engine_mut().flush();
    assert_eq!(boolean(&runtime, lock, "locked"), false);
    assert_eq!(boolean(&runtime, lock, "retained"), false);
    assert!(matches!(
        runtime.engine().get_property(lock, "object").unwrap(),
        QmlValue::Null
    ));
    assert_eq!(number(&runtime, root, "lockAbout"), 1.0);
    assert!(number(&runtime, root, "lockDropped") >= 2.0);
    assert_eq!(number(&runtime, root, "targetAbout"), 1.0);

    runtime.engine_mut().destroy_object(root);
    runtime.engine_mut().flush();
    assert_eq!(runtime.engine().object_ids().len(), baseline);
}

#[test]
fn transform_watcher_computes_maps_and_updates() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let baseline = runtime.engine().object_ids().len();
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            Item {
                id: root
                width: 500
                height: 500
                property int changes: 0
                Item {
                    id: group
                    x: 10
                    y: 20
                    Item { id: itemA; x: 5; y: 6; width: 100; height: 50; scale: 2 }
                }
                Item { id: itemB; x: 50; y: 70; width: 20; height: 10; scale: 1 }
                TransformWatcher {
                    id: watcher
                    a: itemA
                    b: itemB
                    commonParent: root
                    onTransformChanged: root.changes += 1
                }
                property var transform: watcher.transform
                property real tx: watcher.transform.x
                property real ty: watcher.transform.y
                property real ts: watcher.transform.scale
                function recalc() { watcher.recalcChains() }
            }
            "#,
        )
        .unwrap();
    runtime.engine_mut().flush();
    let watcher = find_id(&runtime, "watcher");
    // a absolute origin = (15, 26), b origin = (50, 70) -> map a -> b = (-35, -44)
    let t = map(&runtime, watcher, "transform");
    assert!((t["x"].as_f64().unwrap() - (-35.0)).abs() < 1e-9, "{t:?}");
    assert!((t["y"].as_f64().unwrap() - (-44.0)).abs() < 1e-9, "{t:?}");
    assert!((t["scale"].as_f64().unwrap() - 2.0).abs() < 1e-9, "{t:?}");
    assert_eq!(number(&runtime, root, "changes"), 1.0);

    let a = find_id(&runtime, "itemA");
    let group = find_id(&runtime, "group");
    runtime
        .engine_mut()
        .set_property(group, "x", QmlValue::Number(20.0))
        .unwrap();
    runtime.engine_mut().flush();
    // absolute a origin = (25, 26) -> map = (-25, -44)
    let t2 = map(&runtime, watcher, "transform");
    assert!((t2["x"].as_f64().unwrap() - (-25.0)).abs() < 1e-9, "{t2:?}");
    assert!(number(&runtime, root, "changes") >= 2.0);

    runtime
        .engine_mut()
        .set_property(a, "scale", QmlValue::Number(3.0))
        .unwrap();
    runtime.engine_mut().flush();
    let t3 = map(&runtime, watcher, "transform");
    assert!((t3["scale"].as_f64().unwrap() - 3.0).abs() < 1e-9, "{t3:?}");

    runtime.engine_mut().invoke(root, "recalc", vec![]).unwrap();
    runtime.engine_mut().flush();

    runtime.engine_mut().destroy_object(root);
    runtime.engine_mut().flush();
    assert_eq!(runtime.engine().object_ids().len(), baseline);
}

#[test]
fn color_quantizer_quantizes_sources_and_honors_rect_rescale_depth() {
    let ppm = "P3\n# sample\n4 1\n255\n255 0 0  255 0 0  0 255 0  0 0 255\n";
    let config = RuntimeConfig::isolated().with_file("sample.ppm", ppm);
    let mut runtime = Runtime::with_config(config);
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            Item {
                id: root
                property int finished: 0
                property int colorEvents: 0
                property var result: []
                ColorQuantizer {
                    id: q
                    source: "sample.ppm"
                    depth: 2
                    onColorsChanged: root.colorEvents += 1
                    onOperationFinished: {
                        root.finished += 1;
                        root.result = result;
                    }
                }
                property var colors: q.colors
                function setDepth(d) { q.depth = d }
                function setRect(x, y, w, h) { q.imageRect = Qt.rect(x, y, w, h) }
                function setSource(s) { q.source = s }
                function setRescale(v) { q.rescaleSize = v }
            }
            "#,
        )
        .unwrap();
    runtime.engine_mut().flush();
    let q = find_id(&runtime, "q");
    assert_eq!(number(&runtime, root, "finished"), 1.0);
    assert!(number(&runtime, root, "colorEvents") >= 1.0);
    let colors = color_list(&runtime, q, "colors");
    assert_eq!(colors.len(), 3);
    assert!(colors.contains(&"#ff0000".to_string()));
    assert!(colors.contains(&"#00ff00".to_string()));
    assert!(colors.contains(&"#0000ff".to_string()));
    let result = color_list(&runtime, root, "result");
    assert_eq!(result, colors);

    // Depth 1 limits to 2 colors.
    runtime
        .engine_mut()
        .invoke(root, "setDepth", vec![QmlValue::Number(1.0)])
        .unwrap();
    runtime.engine_mut().flush();
    let colors1 = color_list(&runtime, q, "colors");
    assert!(colors1.len() <= 2 && !colors1.is_empty(), "{colors1:?}");
    assert_eq!(number(&runtime, root, "finished"), 2.0);

    // imageRect selects only the blue pixel.
    runtime
        .engine_mut()
        .invoke(
            root,
            "setRect",
            vec![
                QmlValue::Number(3.0),
                QmlValue::Number(0.0),
                QmlValue::Number(1.0),
                QmlValue::Number(1.0),
            ],
        )
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(color_list(&runtime, q, "colors"), vec!["#0000ff".to_string()]);

    // Rescale maintains colors deterministically.
    runtime
        .engine_mut()
        .invoke(root, "setRect", vec![QmlValue::Number(0.0), QmlValue::Number(0.0), QmlValue::Number(0.0), QmlValue::Number(0.0)])
        .unwrap();
    runtime
        .engine_mut()
        .invoke(root, "setDepth", vec![QmlValue::Number(3.0)])
        .unwrap();
    runtime
        .engine_mut()
        .invoke(root, "setRescale", vec![QmlValue::Number(2.0)])
        .unwrap();
    runtime.engine_mut().flush();
    let rescaled = color_list(&runtime, q, "colors");
    assert!(rescaled.len() >= 2 && rescaled.len() <= 3, "{rescaled:?}");

    // PNG from a base64 data URL (2x2 with four distinct colors).
    let png = make_png(
        2,
        2,
        &[
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
            [255, 255, 0, 255],
        ],
    );
    let data_url = format!("data:image/png;base64,{}", base64(&png));
    runtime
        .engine_mut()
        .invoke(root, "setSource", vec![QmlValue::String(data_url)])
        .unwrap();
    runtime
        .engine_mut()
        .invoke(root, "setDepth", vec![QmlValue::Number(2.0)])
        .unwrap();
    runtime
        .engine_mut()
        .invoke(root, "setRescale", vec![QmlValue::Number(0.0)])
        .unwrap();
    runtime.engine_mut().flush();
    let png_colors = color_list(&runtime, q, "colors");
    assert_eq!(png_colors.len(), 4, "{png_colors:?}");
    assert!(png_colors.contains(&"#ff0000".to_string()));
    assert!(png_colors.contains(&"#00ff00".to_string()));
    assert!(png_colors.contains(&"#0000ff".to_string()));
    assert!(png_colors.contains(&"#ffff00".to_string()));

    // Deflate-compressed (dynamic Huffman) PNG data URL.
    let compressed_png = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAYAAACp8Z5+AAAAGklEQVR42mP4z8DwH4SRIJoAlA8EDGCMIQAAZhYj3eRg21gAAAAASUVORK5CYII=";
    runtime
        .engine_mut()
        .invoke(
            root,
            "setSource",
            vec![QmlValue::String(format!("data:image/png;base64,{compressed_png}"))],
        )
        .unwrap();
    runtime.engine_mut().flush();
    let compressed_colors = color_list(&runtime, q, "colors");
    assert_eq!(compressed_colors.len(), 4, "{compressed_colors:?}");
    assert!(compressed_colors.contains(&"#ff0000".to_string()));
    assert!(compressed_colors.contains(&"#00ff00".to_string()));
    assert!(compressed_colors.contains(&"#0000ff".to_string()));
    assert!(compressed_colors.contains(&"#ffff00".to_string()));

    // Injectable color list.
    runtime
        .engine_mut()
        .invoke(
            root,
            "setSource",
            vec![QmlValue::String("colors:#112233,#445566".into())],
        )
        .unwrap();
    runtime.engine_mut().flush();
    let injected = color_list(&runtime, q, "colors");
    assert_eq!(injected.len(), 2);
    assert!(injected.contains(&"#112233".to_string()));
    assert!(injected.contains(&"#445566".to_string()));

    // Invalid/nonexistent source results in a completed empty operation.
    runtime
        .engine_mut()
        .invoke(root, "setSource", vec![QmlValue::String("missing.ppm".into())])
        .unwrap();
    runtime.engine_mut().flush();
    assert!(color_list(&runtime, q, "colors").is_empty());

    runtime.engine_mut().destroy_object(root);
    runtime.engine_mut().flush();
}
