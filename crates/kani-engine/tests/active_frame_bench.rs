// SPDX-License-Identifier: AGPL-3.0-only
//! Synthetic Kabuto-like active-frame workload (diagnostic, not a gate):
//! runs 600 ticks of two windows (one static bar, one animating+video) and
//! prints scene build/reuse counters and timings. Run with `--nocapture`.

use kani_engine::ShellRuntime;
use kani_runtime::RuntimeConfig;
use kani_session::ScreenInfo;
use std::time::Instant;

const WORKLOAD: &str = r##"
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
        Text { text: "static"; color: "white"; font.pixelSize: 12 }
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

#[test]
fn active_frame_workload_counters_and_timing() {
    let screens = vec![ScreenInfo::new("DP-1", 1920, 1080, 1.0).primary()];
    let mut runtime = ShellRuntime::with_screens(RuntimeConfig::isolated(), &screens);
    runtime.load_str(WORKLOAD).expect("loads");
    runtime.flush();
    let _ = runtime.take_frame_dirty();

    let engine = runtime.engine();
    let mut windows: Vec<_> = engine
        .object_ids()
        .into_iter()
        .filter(|id| engine.type_name(*id) == Some("PanelWindow"))
        .collect();
    windows.sort_by_key(|id| id.0);
    assert_eq!(windows.len(), 2);
    let (bar, wall) = (windows[0], windows[1]);

    // Prime caches, snapshot counters.
    let _ = runtime.window_scene(bar, Some(800.0), Some(40.0));
    let _ = runtime.window_scene(wall, Some(800.0), Some(600.0));
    let (built0, reused0) = runtime.scene_cache_stats();

    const TICKS: usize = 600;
    let start = Instant::now();
    for _ in 0..TICKS {
        runtime.tick(16.0);
        runtime.flush();
        let _ = runtime.take_frame_dirty();
        let _ = runtime.window_scene(bar, Some(800.0), Some(40.0));
        let _ = runtime.window_scene(wall, Some(800.0), Some(600.0));
    }
    let elapsed = start.elapsed();
    let (built1, reused1) = runtime.scene_cache_stats();

    eprintln!(
        "active-frame workload: ticks={TICKS} elapsed={elapsed:?} ({:.2}ms/tick) \
         scene_builds={} scene_reuses={} builds_per_tick={:.2}",
        elapsed.as_secs_f64() * 1000.0 / TICKS as f64,
        built1 - built0,
        reused1 - reused0,
        (built1 - built0) as f64 / TICKS as f64,
    );
    // Sanity: static window must not rebuild; exactly the animating one does.
    assert!(
        built1 - built0 <= TICKS as u64 + 2,
        "expected <=1 rebuild/tick (static window cached), got {} builds for {TICKS} ticks",
        built1 - built0
    );
    assert!(
        reused1 - reused0 >= 550,
        "static window should be served from cache"
    );
}
