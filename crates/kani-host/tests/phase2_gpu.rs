// SPDX-License-Identifier: AGPL-3.0-only
//! Phase 2 fractional-scale, shared GPU and frame-dirty host tests.

use kani_host::{resolve_physical_size, resolve_render_geometry, HeadlessShell, HostError};
use kani_render::NodeKind;
use kani_runtime::RuntimeConfig;
use kani_session::{kabuto_plan, KabutoConfig, ScreenInfo, Session, WindowRole};

const DPR_SHELL: &str = r##"
import QtQuick
import QtQuick.Effects
import Quickshell
import Quickshell.Wayland
ShellRoot {
    PanelWindow {
        id: first
        screen: Quickshell.screens[0]
        implicitWidth: 200
        implicitHeight: 100
        anchors { top: true; left: true }
        color: "#102030"
        Rectangle {
            x: 20; y: 10; width: 100; height: 60
            color: "#ff0000"
            layer.enabled: true
            layer.effect: MultiEffect {
                blurEnabled: true
                blur: 0.25
                blurMax: 8
            }
        }
    }
    PanelWindow {
        id: second
        screen: Quickshell.screens[1]
        implicitWidth: 200
        implicitHeight: 100
        anchors { top: true; left: true }
        color: "#203040"
        Rectangle {
            x: 40; y: 20; width: 80; height: 40
            color: "#00ff00"
            layer.enabled: true
            layer.effect: MultiEffect {
                blurEnabled: true
                blur: 0.25
                blurMax: 8
            }
        }
    }
}
"##;

#[test]
fn fractional_geometry_dpr_125_and_150_logical_vs_physical() {
    let screens = [
        ScreenInfo::new("DP-1.25", 1000, 500, 1.25).primary(),
        ScreenInfo::new("DP-1.5", 1000, 500, 1.5),
    ];
    assert_eq!(resolve_physical_size(200, 100, 1.25), (250, 125));
    assert_eq!(resolve_physical_size(200, 100, 1.5), (300, 150));

    let plan = kabuto_plan(&screens, &KabutoConfig::default());
    let mut session = Session::headless();
    session.set_screens(screens.clone());
    session.apply_plan(&plan).expect("plan applies");
    let bar_125 = session
        .windows()
        .find(|w| {
            w.config.role == WindowRole::Bar && w.config.screen.as_deref() == Some("DP-1.25")
        })
        .expect("bar 1.25");
    let geom = resolve_render_geometry(bar_125, &screens, None);
    assert_eq!((geom.logical_width, geom.logical_height), (1000, 40));
    assert_eq!((geom.physical_width, geom.physical_height), (1250, 50));
    assert!((geom.scale - 1.25).abs() < 1e-4);
    assert_eq!(geom.buffer_scale, 2);
    assert_eq!(geom.viewport_destination, Some((1000, 40)));

    let bar_150 = session
        .windows()
        .find(|w| {
            w.config.role == WindowRole::Bar && w.config.screen.as_deref() == Some("DP-1.5")
        })
        .expect("bar 1.5");
    let geom = resolve_render_geometry(bar_150, &screens, None);
    assert_eq!((geom.logical_width, geom.logical_height), (1000, 40));
    assert_eq!((geom.physical_width, geom.physical_height), (1500, 60));
    assert!((geom.scale - 1.5).abs() < 1e-4);
    assert_eq!(geom.buffer_scale, 2);
    assert_eq!(geom.viewport_destination, Some((1000, 40)));

    // Integer scale needs no viewporter destination.
    let integer = [ScreenInfo::new("INT", 800, 600, 2.0).primary()];
    let plan = kabuto_plan(&integer, &KabutoConfig::default());
    let mut session = Session::headless();
    session.set_screens(integer.clone());
    session.apply_plan(&plan).expect("plan applies");
    let bar = session
        .windows()
        .find(|w| w.config.role == WindowRole::Bar)
        .expect("bar");
    let geom = resolve_render_geometry(bar, &integer, None);
    assert_eq!((geom.physical_width, geom.physical_height), (1600, 80));
    assert_eq!(geom.buffer_scale, 2);
    assert_eq!(geom.viewport_destination, None);
}

#[test]
fn headless_multi_window_shared_gpu_dpr_and_frame_dirty_gating() {
    let screens = vec![
        ScreenInfo::new("DP-1.25", 800, 600, 1.25).primary(),
        ScreenInfo::new("DP-1.5", 800, 600, 1.5),
    ];
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens);
    host.load_str(DPR_SHELL).expect("DPR shell loads");
    let summary = match host.render_offscreen(4, 1024) {
        Ok(summary) => summary,
        Err(HostError::Render(err)) => {
            eprintln!("skipping GPU host test: no adapter ({err})");
            return;
        }
        Err(other) => panic!("unexpected host error: {other}"),
    };
    assert_eq!(summary.rendered, 2, "{summary:?}");
    assert_eq!(summary.skipped, 0);
    let mut scales: Vec<f32> = summary.windows.iter().map(|w| w.scale).collect();
    scales.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert!((scales[0] - 1.25).abs() < 1e-4, "{scales:?}");
    assert!((scales[1] - 1.5).abs() < 1e-4, "{scales:?}");

    for window in &summary.windows {
        assert_eq!(window.logical_width, 200);
        assert_eq!(window.logical_height, 100);
        let expected_w = (200.0 * window.scale).round() as u32;
        let expected_h = (100.0 * window.scale).round() as u32;
        assert_eq!((window.width, window.height), (expected_w, expected_h), "{window:?}");
        assert!(window.stats.layers_acquired > 0, "effect layers: {:?}", window.stats);
    }
    let shared = host.gpu_shared().expect("shared GPU context").clone();
    let w0 = summary.windows[0].window;
    let w1 = summary.windows[1].window;
    let pool_len;
    {
        let r0 = host.renderer(w0).expect("renderer 0");
        let r1 = host.renderer(w1).expect("renderer 1");
        assert_eq!(r0.gpu_shared().device(), shared.device());
        assert_eq!(r1.gpu_shared().device(), shared.device());
        assert_eq!(r0.gpu_shared().device(), r1.gpu_shared().device());
        assert_eq!(shared.pipeline_set_count(), 1);
        assert_eq!(shared.layer_pool_bytes(), r0.layer_pool_bytes());
        pool_len = shared.layer_pool_len();
        assert!(pool_len <= 8);
    }
    // Shared pool is bounded across repeated renders.
    for _ in 0..3 {
        host.mark_frame_dirty();
        let repeat = host.render_offscreen(4, 1024).expect("repeat render");
        assert_eq!(repeat.rendered, 2);
        assert!(shared.layer_pool_len() <= pool_len.max(2));
        let bytes = host.renderer(w0).unwrap().gpu_shared().layer_pool_bytes();
        assert_eq!(bytes, shared.layer_pool_bytes());
    }

    // Clean frames are skipped (no scene snapshot/upload/present).
    let clean = host.render_offscreen(4, 1024).expect("clean pass");
    assert_eq!(clean.rendered, 0, "{clean:?}");
    assert_eq!(clean.skipped, 2);
    assert!(!host.frame_dirty());
    host.mark_frame_dirty();
    let dirty = host.render_offscreen(4, 1024).expect("dirty pass");
    assert_eq!(dirty.rendered, 2);
    assert!(!host.frame_dirty());

    // Repeated QML reloads reconcile renderers and keep the shared layer pool
    // bounded without growing per-window texture counts.
    let mut previous_textures: Option<Vec<usize>> = None;
    for _ in 0..3 {
        host.load_str(DPR_SHELL).expect("reload shell");
        let summary = host.render_offscreen(4, 1024).expect("reload render");
        assert_eq!(summary.rendered, 2, "{summary:?}");
        assert!(shared.layer_pool_len() <= 8);
        let mut texture_counts: Vec<usize> =
            summary.windows.iter().map(|w| w.stats.textures).collect();
        texture_counts.sort_unstable();
        if let Some(previous) = &previous_textures {
            assert_eq!(&texture_counts, previous, "texture count grew across reloads");
        }
        previous_textures = Some(texture_counts);
    }
}

#[test]
fn headless_window_scene_clip_radius_is_rounded() {
    let screens = vec![ScreenInfo::new("DP-1", 320, 180, 1.0).primary()];
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens);
    host.load_str(
        r##"
        import QtQuick
        import Quickshell
        import Quickshell.Wayland
        ShellRoot {
            PanelWindow {
                implicitWidth: 120; implicitHeight: 80
                color: "transparent"
                Rectangle {
                    x: 10; y: 10; width: 80; height: 60
                    color: "#ff0000"
                    radius: 14
                    clip: true
                }
            }
        }
        "##,
    )
    .expect("rounded clip shell loads");
    let (window, _) = host
        .window_objects()
        .iter()
        .next()
        .map(|(w, o)| (*w, *o))
        .expect("window");
    let (scene, diagnostics) = host.window_scene(window).expect("scene");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let resolved = scene.resolve();
    let clipped = resolved
        .iter()
        .find(|r| matches!(r.kind, NodeKind::Rect { radius, .. } if (*radius - 14.0).abs() < 0.01))
        .expect("rounded rect");
    assert!(clipped.own_rounded_clip);
    assert!((clipped.clip_radius - 14.0).abs() < 0.01);
    let clip = clipped.clip.expect("clip rect");
    assert!((clip.width - 80.0).abs() < 0.01);
    assert!((clip.height - 60.0).abs() < 0.01);
}
