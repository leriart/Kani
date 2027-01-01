// SPDX-License-Identifier: AGPL-3.0-only
//! Active-frame regression tests: with Kabuto-style infinite animations and
//! video frames running, only the windows that actually changed may be
//! rebuilt/re-presented; static windows must stay cached. Also covers the
//! engine deadline scheduler used by the live host wait.

use kani_engine::ShellRuntime;
use kani_runtime::RuntimeConfig;
use kani_session::ScreenInfo;

fn screens() -> Vec<ScreenInfo> {
    vec![ScreenInfo::new("DP-1", 1920, 1080, 1.0).primary()]
}

/// Two windows: `bar` is fully static; `wall` hosts an infinite animation
/// and a FrameAnimation-driven visualizer (the Kabuto pattern).
const TWO_WINDOWS: &str = r##"
import QtQuick
import Quickshell
import Quickshell.Wayland
ShellRoot {
    property real spin: 0
    property real vis: 0
    NumberAnimation on spin {
        running: true
        loops: Animation.Infinite
        from: 0; to: 360; duration: 4000
    }
    FrameAnimation {
        running: true
        onFrameChanged: vis = (vis + frameTime * 60) % 1.0
    }
    PanelWindow {
        id: bar
        screen: Quickshell.screens[0]
        implicitWidth: 800
        implicitHeight: 40
        anchors { top: true; left: true; right: true }
        Rectangle { width: 10; height: 10; color: "#ff0000" }
        Text { text: "static clock"; color: "white"; font.pixelSize: 12 }
    }
    PanelWindow {
        id: wall
        screen: Quickshell.screens[0]
        implicitWidth: 800
        implicitHeight: 600
        anchors { fill: true }
        Rectangle {
            x: spin; y: vis * 100
            width: 20; height: 20; color: "#00ff00"
        }
    }
}
"##;

fn window_objects(runtime: &ShellRuntime) -> (kani_engine::ObjectId, kani_engine::ObjectId) {
    // First/second PanelWindow in object-id order.
    let engine = runtime.engine();
    let mut windows: Vec<kani_engine::ObjectId> = engine
        .object_ids()
        .into_iter()
        .filter(|id| engine.type_name(*id) == Some("PanelWindow"))
        .collect();
    windows.sort_by_key(|id| id.0);
    assert_eq!(
        windows.len(),
        2,
        "expected two PanelWindows, got {windows:?}"
    );
    (windows[0], windows[1])
}

#[test]
fn static_window_scene_is_cached_while_sibling_animates() {
    let mut runtime = ShellRuntime::with_screens(RuntimeConfig::isolated(), &screens());
    runtime.load_str(TWO_WINDOWS).expect("shell loads");
    runtime.flush();
    let _ = runtime.take_frame_dirty();
    let (bar, wall) = window_objects(&runtime);

    // Prime both caches.
    let (bar1, _) = runtime.window_scene(bar, Some(800.0), Some(40.0));
    let (wall1, _) = runtime.window_scene(wall, Some(800.0), Some(600.0));
    let (built0, reused0) = runtime.scene_cache_stats();

    let bar_rev0 = runtime.window_revision(bar);
    let wall_rev0 = runtime.window_revision(wall);

    // Animate for 60 frames: the wallpaper window moves every frame.
    for _ in 0..60 {
        runtime.tick(16.0);
        runtime.flush();
        let _ = runtime.take_frame_dirty();
        let _ = runtime.window_scene(bar, Some(800.0), Some(40.0));
        let _ = runtime.window_scene(wall, Some(800.0), Some(600.0));
    }

    let (built1, reused1) = runtime.scene_cache_stats();
    let bar_rev1 = runtime.window_revision(bar);
    let wall_rev1 = runtime.window_revision(wall);

    // Static window: revision stable, zero rebuilds after priming.
    assert_eq!(
        bar_rev0, bar_rev1,
        "static window revision must not move while sibling animates"
    );
    // Animating window: revision advances and it really rebuilds.
    assert_ne!(
        wall_rev0, wall_rev1,
        "animating window revision must advance"
    );
    let extra_builds = built1 - built0;
    let extra_reuses = reused1 - reused0;
    // 60 frames x 2 windows = 120 lookups: the static window contributes
    // 60 reuses and ~0 builds; the animating window rebuilds each frame.
    assert!(
        extra_reuses >= 55,
        "static window should serve cached scenes (reuses={extra_reuses}, builds={extra_builds})"
    );
    assert!(
        extra_builds >= 50,
        "animating window should rebuild per frame (builds={extra_builds})"
    );
    assert!(
        extra_builds <= 65,
        "only the animating window should rebuild (builds={extra_builds} for 60 frames)"
    );

    // Scene content sanity: cached static scene equals a fresh build.
    let fresh = runtime
        .window_scene_uncached(bar, Some(800.0), Some(40.0))
        .0;
    assert_eq!(
        fresh.len(),
        bar1.len(),
        "cached static scene must match fresh build node count"
    );
    let _ = wall1;
}

#[test]
fn infinite_animation_does_not_force_zero_deadline() {
    let mut runtime = ShellRuntime::with_screens(RuntimeConfig::isolated(), &screens());
    runtime.load_str(TWO_WINDOWS).expect("shell loads");
    runtime.flush();
    assert!(
        runtime.animations_active(),
        "infinite animation + FrameAnimation must be active"
    );
    // Legacy wakeup API still reports frame-paced (0) for compatibility.
    assert_eq!(runtime.next_wakeup_deadline_ms(), Some(0.0));
    // New deadline API: FrameAnimation frameTime boundary (default 16ms-ish
    // step) or the infinite spin's absence — never a busy 0 unless a
    // finite timeline boundary is actually due.
    let deadline = runtime.next_frame_deadline_ms();
    assert!(
        deadline.is_none_or(|d| d > 0.0),
        "infinite animations must not schedule a 0ms busy wakeup, got {deadline:?}"
    );
}

#[test]
fn video_slot_change_dirties_only_owning_window() {
    use kani_runtime::state::{
        LiveVideoFrame, alloc_live_frame_slot, clear_live_frame_slot, store_live_frame,
    };
    use std::sync::Arc;

    const MEDIA: &str = r##"
import QtQuick
import Quickshell
import Quickshell.Wayland
ShellRoot {
    PanelWindow {
        id: bar
        screen: Quickshell.screens[0]
        implicitWidth: 800
        implicitHeight: 40
        anchors { top: true; left: true; right: true }
        Rectangle { width: 10; height: 10; color: "#ff0000" }
    }
    PanelWindow {
        id: wall
        screen: Quickshell.screens[0]
        implicitWidth: 800
        implicitHeight: 600
        anchors { fill: true }
        Video {
            anchors.fill: parent
            source: "clip.mp4"
        }
    }
}
"##;
    let mut runtime = ShellRuntime::with_screens(RuntimeConfig::isolated(), &screens());
    runtime.load_str(MEDIA).expect("shell loads");
    runtime.flush();
    let _ = runtime.take_frame_dirty();
    let (bar, wall) = window_objects(&runtime);

    // Find the Video object and stamp it with a fresh slot, mimicking the
    // runtime media layer.
    let engine = runtime.engine_mut();
    let video = engine
        .object_ids()
        .into_iter()
        .find(|id| engine.type_name(*id) == Some("Video"))
        .expect("Video object");
    let slot = alloc_live_frame_slot();
    let _ = engine.set_property(video, "__kaniFrameSlot", slot as f64);
    store_live_frame(
        slot,
        Arc::new(LiveVideoFrame::new(
            4,
            4,
            vec![255, 0, 0, 255].repeat(16),
            1,
        )),
    );
    runtime.flush();
    let _ = runtime.take_frame_dirty();

    let bar_rev0 = runtime.window_revision(bar);
    let wall_rev0 = runtime.window_revision(wall);
    // Prime caches, then publish a new frame sequence.
    let _ = runtime.window_scene(bar, Some(800.0), Some(40.0));
    let _ = runtime.window_scene(wall, Some(800.0), Some(600.0));
    let (built0, _) = runtime.scene_cache_stats();

    store_live_frame(
        slot,
        Arc::new(LiveVideoFrame::new(
            4,
            4,
            vec![0, 255, 0, 255].repeat(16),
            2,
        )),
    );
    runtime.flush();
    let bar_rev1 = runtime.window_revision(bar);
    let wall_rev1 = runtime.window_revision(wall);
    assert_eq!(
        bar_rev0, bar_rev1,
        "video change must not dirty the static bar window"
    );
    assert_ne!(
        wall_rev0, wall_rev1,
        "video change must dirty the wallpaper window"
    );

    let _ = runtime.window_scene(bar, Some(800.0), Some(40.0));
    let _ = runtime.window_scene(wall, Some(800.0), Some(600.0));
    let (built1, _) = runtime.scene_cache_stats();
    assert_eq!(
        built1 - built0,
        1,
        "exactly one window (the video owner) should rebuild"
    );
    clear_live_frame_slot(slot);
}
