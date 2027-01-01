// SPDX-License-Identifier: AGPL-3.0-only
//! Scene-revision and wakeup-deadline semantics for the frame-paced host:
//! idle ticks must not move the revision, visual changes must, animations
//! must report frame-paced deadlines and timers their remaining time.

use kani_engine::ShellRuntime;
use kani_runtime::RuntimeConfig;
use kani_session::ScreenInfo;

fn screens() -> Vec<ScreenInfo> {
    vec![ScreenInfo::new("DP-1", 1920, 1080, 1.0).primary()]
}

const STATIC: &str = r##"
import QtQuick
import Quickshell
import Quickshell.Wayland
ShellRoot {
    property int value: 0
    PanelWindow {
        id: bar
        screen: Quickshell.screens[0]
        implicitWidth: 800
        implicitHeight: 40
        anchors { top: true; left: true; right: true }
        Rectangle { x: parent.value; width: 10; height: 10; color: "#ff0000" }
    }
}
"##;

fn load(source: &str) -> ShellRuntime {
    let screens = screens();
    let mut runtime = ShellRuntime::with_screens(RuntimeConfig::isolated(), &screens);
    runtime.load_str(source).expect("shell loads");
    runtime.flush();
    let _ = runtime.take_frame_dirty();
    runtime
}

#[test]
fn idle_ticks_keep_scene_revision_stable() {
    let mut runtime = load(STATIC);
    let revision = runtime.scene_revision();
    for _ in 0..100 {
        runtime.tick(16.0);
        runtime.flush();
        assert!(!runtime.take_frame_dirty(), "static shell must stay clean");
    }
    assert_eq!(
        runtime.scene_revision(),
        revision,
        "idle ticks must not move the scene revision"
    );
}

#[test]
fn property_change_advances_scene_revision() {
    let mut runtime = load(STATIC);
    let root = runtime.engine().root().expect("root");
    let before = runtime.scene_revision();
    runtime
        .engine_mut()
        .set_property(root, "value", 42.0)
        .expect("set value");
    runtime.flush();
    assert!(runtime.take_frame_dirty(), "visual change must mark dirty");
    assert_ne!(
        runtime.scene_revision(),
        before,
        "visual change must advance the scene revision"
    );
    // Settling back to idle keeps the new revision stable.
    let settled = runtime.scene_revision();
    for _ in 0..10 {
        runtime.tick(16.0);
        runtime.flush();
        let _ = runtime.take_frame_dirty();
    }
    assert_eq!(runtime.scene_revision(), settled);
}

#[test]
fn wakeup_deadline_none_when_fully_idle() {
    let mut runtime = load(STATIC);
    assert_eq!(runtime.next_wakeup_deadline_ms(), None);
    assert!(!runtime.animations_active());
}

#[test]
fn wakeup_deadline_reports_timer_remaining() {
    const TIMER: &str = r##"
import QtQuick
import Quickshell
import Quickshell.Wayland
ShellRoot {
    property int count: 0
    Timer { interval: 1000; running: true; repeat: true; onTriggered: count++ }
    PanelWindow {
        id: bar
        screen: Quickshell.screens[0]
        implicitWidth: 800
        implicitHeight: 40
        anchors { top: true; left: true; right: true }
        Rectangle { width: 10; height: 10; color: "#ff0000" }
    }
}
"##;
    let mut runtime = load(TIMER);
    let deadline = runtime
        .next_wakeup_deadline_ms()
        .expect("running timer must report a deadline");
    assert!(
        deadline > 900.0 && deadline <= 1000.0,
        "fresh 1000ms timer deadline must be ~1000ms, got {deadline}"
    );
    // Advance part-way: remaining shrinks, still no spurious dirty.
    runtime.tick(400.0);
    runtime.flush();
    let _ = runtime.take_frame_dirty();
    let deadline = runtime.next_wakeup_deadline_ms().expect("timer still running");
    assert!(
        deadline > 500.0 && deadline <= 650.0,
        "deadline after 400ms must be ~600ms, got {deadline}"
    );
    // Due tick fires the timer and marks dirty exactly then.
    runtime.tick(700.0);
    runtime.flush();
    assert!(runtime.take_frame_dirty(), "timer fire must mark dirty");
}

#[test]
fn wakeup_deadline_zero_while_animating() {
    const ANIM: &str = r##"
import QtQuick
import Quickshell
import Quickshell.Wayland
ShellRoot {
    property real v: 0
    NumberAnimation on v {
        running: true
        loops: Animation.Infinite
        from: 0; to: 100; duration: 2000
    }
    PanelWindow {
        id: bar
        screen: Quickshell.screens[0]
        implicitWidth: 800
        implicitHeight: 40
        anchors { top: true; left: true; right: true }
        Rectangle { x: v; width: 10; height: 10; color: "#ff0000" }
    }
}
"##;
    let mut runtime = load(ANIM);
    assert!(runtime.animations_active(), "running animation must be active");
    assert_eq!(
        runtime.next_wakeup_deadline_ms(),
        Some(0.0),
        "animations need frame-paced ticks"
    );
    // Every animation tick moves the revision (the property really moves).
    let mut previous = runtime.scene_revision();
    for _ in 0..10 {
        runtime.tick(16.0);
        runtime.flush();
        assert!(runtime.take_frame_dirty(), "animating tick must be dirty");
        let current = runtime.scene_revision();
        assert_ne!(current, previous, "animation must advance revision");
        previous = current;
    }
}

#[test]
fn mark_frame_dirty_advances_revision_once_per_call() {
    let mut runtime = load(STATIC);
    let before = runtime.scene_revision();
    runtime.mark_frame_dirty();
    let after = runtime.scene_revision();
    assert_ne!(before, after);
    assert!(runtime.take_frame_dirty());
    // Consuming the dirty flag must not move the revision again.
    assert_eq!(runtime.scene_revision(), after);
}
