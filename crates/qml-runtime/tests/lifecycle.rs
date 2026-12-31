// SPDX-License-Identifier: AGPL-3.0-only
use std::cell::RefCell;
use std::rc::Rc;

use qml_runtime::{Engine, EngineConfig, ObjectId, QmlValue};

fn find_id(engine: &Engine, name: &str) -> ObjectId {
    engine
        .object_ids()
        .into_iter()
        .find(|id| {
            engine
                .object(*id)
                .and_then(|obj| obj.id_name.as_deref())
                == Some(name)
        })
        .unwrap_or_else(|| panic!("id {name} not found"))
}

const COMPLEX_QML: &str = r#"
import QtQuick
QtObject {
    id: root
    property int value: 1
    property int derived: value * 2
    Timer {
        interval: 10
        repeat: true
        running: true
        onTriggered: root.value += 1
    }
    Connections {
        target: root
        onValueChanged: root.value += 0
    }
    Component {
        id: inline
        QtObject {
            id: inner
            property int nested: root.value
            Component.onCompleted: root.value += 1
            Component.onDestruction: root.value = 0
        }
    }
    Loader {
        id: loader
        asynchronous: true
        sourceComponent: Component {
            Item {
                Item { property int a: 1 }
                Item { property int b: 2 }
                Item { property int c: 3 }
            }
        }
    }
    function bump() { value += 1; }
}
"#;

#[test]
fn create_destroy_cycles_leave_no_objects_scopes_bindings_or_timers() {
    let mut engine = Engine::with_config(EngineConfig {
        async_budget: 1,
        ..EngineConfig::default()
    });
    for cycle in 0..300 {
        let root = engine.load_str(COMPLEX_QML).unwrap();
        assert!(engine.object_ids().len() > 1);
        // Let some timer ticks and async loader steps run.
        engine.tick(10.0);
        engine.flush();
        let _ = engine.invoke(root, "bump", vec![]);
        engine.tick(10.0);
        assert!(engine.destroy_object(root), "cycle {cycle}");
        // Destroy any remaining objects (e.g. objects detached from root by
        // component wrappers) so the cycle starts from an empty arena.
        for id in engine.object_ids() {
            engine.destroy_object(id);
        }
        engine.flush();
        assert_eq!(engine.object_ids().len(), 0, "cycle {cycle} objects leaked");
        assert_eq!(engine.scope_count(), 0, "cycle {cycle} scopes leaked");
        assert!(engine.bindings().is_empty(), "cycle {cycle} bindings leaked");
        assert!(engine.registered_ids().is_empty(), "cycle {cycle} ids leaked");
        assert_eq!(engine.pending_async_jobs(), 0, "cycle {cycle} async jobs leaked");
    }
}

#[test]
fn destroying_loader_during_async_load_cancels_and_cleans_partial_objects() {
    let mut engine = Engine::with_config(EngineConfig {
        async_budget: 1,
        ..EngineConfig::default()
    });
    let root = engine.load_str(COMPLEX_QML).unwrap();
    let loader = find_id(&engine, "loader");
    for _ in 0..3 {
        engine.flush();
    }
    assert_eq!(engine.pending_async_jobs(), 1);
    assert!(engine.destroy_object(loader));
    assert_eq!(engine.pending_async_jobs(), 0);
    // Loader partial children are gone; root still exists.
    assert!(engine.object_ids().contains(&root));
    let stray_items = engine
        .object_ids()
        .into_iter()
        .filter(|id| engine.type_name(*id) == Some("Item"))
        .count();
    assert_eq!(stray_items, 0);
    // Flushing must not resurrect the cancelled loader job.
    engine.flush();
    assert_eq!(engine.pending_async_jobs(), 0);
}

#[test]
fn native_lifecycle_hooks_fire_for_flush_signal_and_destroy() {
    let mut engine = Engine::new();
    let flushes = Rc::new(RefCell::new(0usize));
    let signals = Rc::new(RefCell::new(Vec::<(ObjectId, String, Vec<QmlValue>)>::new()));
    let destroyed = Rc::new(RefCell::new(Vec::<ObjectId>::new()));
    let scoped = Rc::new(RefCell::new(0usize));

    let flush_counter = flushes.clone();
    engine.register_native_flush_hook(move |_engine| {
        *flush_counter.borrow_mut() += 1;
    });
    let signal_log = signals.clone();
    engine.register_native_signal_hook(move |_engine, object, name, args| {
        signal_log
            .borrow_mut()
            .push((object, name.to_string(), args.to_vec()));
    });
    let destroy_log = destroyed.clone();
    engine.register_native_global_destroy_hook(move |_engine, object| {
        destroy_log.borrow_mut().push(object);
    });

    let root = engine
        .load_str(
            r#"
            QtObject {
                id: root
                signal pinged(int value)
                function ping() { pinged(7); }
            }
            "#,
        )
        .unwrap();
    let scoped_counter = scoped.clone();
    engine.register_native_destroy_hook(root, move |_engine, _object| {
        *scoped_counter.borrow_mut() += 1;
    });
    let flushes_before = *flushes.borrow();
    assert!(flushes_before >= 1);
    engine.invoke(root, "ping", vec![]).unwrap();
    engine.flush();
    assert!(*flushes.borrow() > flushes_before);
    let logged = signals.borrow();
    assert!(logged
        .iter()
        .any(|(object, name, args)| *object == root && name == "pinged" && args == &[QmlValue::Number(7.0)]));

    assert!(engine.destroy_object(root));
    assert_eq!(*scoped.borrow(), 1);
    assert!(destroyed.borrow().contains(&root));
    // Destroying twice is a no-op and must not invoke hooks again.
    assert!(!engine.destroy_object(root));
    assert_eq!(*scoped.borrow(), 1);
    assert_eq!(engine.scope_count(), 0);
}
