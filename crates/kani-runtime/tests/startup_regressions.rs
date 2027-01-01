// SPDX-License-Identifier: AGPL-3.0-only
//! Startup regression tests for the Phase 0+1 performance fixes:
//!
//! * Media flush hook must be idle-cheap: flushing with no clock advance and
//!   no playing media must not evaluate bindings or change `frameCount`.
//! * `SoundEffect`/`MediaPlayer` methods registered once must stay callable.
//! * Repeated flushes must be stable (no object churn).

use kani_runtime::{Runtime, RuntimeConfig};
use qml_runtime::QmlValue;

fn load(runtime: &mut Runtime, source: &str) -> qml_runtime::ObjectId {
    runtime.load_str(source).unwrap()
}

#[test]
fn idle_flushes_do_not_advance_media_or_evaluate_bindings() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = load(
        &mut runtime,
        r#"
        import QtQuick
        import QtMultimedia
        QtObject {
            id: root
            property int evals: 0
            property int watched: 42
            property int doubled: { root.evals += 1; root.watched * 2 }
            MediaPlayer { id: player }
            SoundEffect { id: se }
        }
        "#,
    );
    let engine = runtime.engine_mut();
    let evals_after_load = engine.load_stats().binding_evaluations;
    assert!(evals_after_load > 0, "initial load must evaluate bindings once");
    // Idle flushes with the clock frozen must not re-evaluate untouched
    // bindings: the media hook previously cloned every entry and re-registered
    // methods per flush, and the audio hook scanned all objects.
    for _ in 0..20 {
        engine.flush();
    }
    let evals_after_idle = engine.load_stats().binding_evaluations;
    assert_eq!(
        evals_after_idle, evals_after_load,
        "idle flushes must not re-evaluate bindings (before={evals_after_load} after={evals_after_idle})"
    );
    assert_eq!(engine.get_property(root, "doubled").unwrap(), QmlValue::Number(84.0));
}

#[test]
fn player_methods_stay_callable_after_many_flushes() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = load(
        &mut runtime,
        r#"
        import QtQuick
        import QtMultimedia
        QtObject {
            MediaPlayer { id: player }
            property var p: player
        }
        "#,
    );
    let engine = runtime.engine_mut();
    for _ in 0..10 {
        engine.flush();
    }
    let player = match engine.get_property(root, "p").unwrap() {
        QmlValue::Object(id) => id,
        other => panic!("expected player object, got {other:?}"),
    };
    // Methods were previously (re)registered on every flush; after the fix
    // they are registered once at creation and must remain callable.
    let result = engine.invoke(player, "pause", vec![]);
    assert!(result.is_ok(), "pause() must stay callable: {result:?}");
    let result = engine.invoke(player, "play", vec![]);
    assert!(result.is_ok(), "play() must stay callable: {result:?}");
}

#[test]
fn sound_effect_flush_stays_cheap_when_idle() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    load(
        &mut runtime,
        r#"
        import QtQuick
        import QtMultimedia
        QtObject {
            SoundEffect { id: se; source: "test://tone440.audio10" }
        }
        "#,
    );
    let engine = runtime.engine_mut();
    let objects_before = engine.object_ids().len();
    for _ in 0..50 {
        engine.flush();
    }
    assert_eq!(engine.object_ids().len(), objects_before, "idle flushes must not create objects");
}
