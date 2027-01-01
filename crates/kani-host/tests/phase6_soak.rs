// SPDX-License-Identifier: AGPL-3.0-only
//! Phase 6 host soak/leak tests: repeated shell reload/churn with effects,
//! Canvas, text and test media frames keeps bindings/objects/textures/FDs and
//! RSS growth bounded; idle dirty-scheduling does not repaint clean windows.

use kani_host::{HeadlessShell, HostError};
use kani_runtime::RuntimeConfig;
use kani_session::ScreenInfo;

const SOAK_SHELL: &str = r##"
import QtQuick
import QtQuick.Effects
import QtMultimedia
import Quickshell
import Quickshell.Wayland

ShellRoot {
    PanelWindow {
        id: bar
        screen: Quickshell.screens[0]
        color: "#101820"
        implicitWidth: 320
        implicitHeight: 180
        anchors { top: true; left: true; right: true }
        WlrLayershell.layer: WlrLayer.Top
        WlrLayershell.namespace: "soak-panel"
        Rectangle {
            id: card
            x: 8; y: 8; width: 140; height: 72
            radius: 12
            color: "#2563eb"
            layer.enabled: true
            layer.effect: MultiEffect {
                blurEnabled: true
                blur: 0.2
                blurMax: 8
                shadowEnabled: true
                shadowOpacity: 0.5
                shadowHorizontalOffset: 3
                shadowVerticalOffset: 3
            }
        }
        Canvas {
            id: canvas
            x: 160; y: 8; width: 64; height: 64
            onPaint: {
                var ctx = getContext("2d");
                ctx.fillStyle = "#f472b6";
                ctx.fillRect(0, 0, 64, 64);
                ctx.fillStyle = "#fbbf24";
                ctx.beginPath();
                ctx.arc(32, 32, 18, 0, Math.PI * 2);
                ctx.fill();
            }
        }
        Text {
            x: 8; y: 92; width: 280; height: 24
            text: "Kani phase 6 soak scene"
            color: "#f8fafc"
            font.pixelSize: 14
        }
        MediaPlayer {
            id: player
            source: "test://soak-video.500"
            autoPlay: true
            loops: -1
            videoOutput: videoOut
        }
        VideoOutput {
            id: videoOut
            x: 8; y: 120; width: 64; height: 48
        }
        VideoFrameRelay {
            id: relay
            x: 80; y: 120; width: 64; height: 48
            source: player
        }
    }
}
"##;

fn fd_count() -> Option<usize> {
    std::fs::read_dir("/proc/self/fd")
        .ok()
        .map(|entries| entries.count())
}

fn rss_bytes() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/statm").ok()?;
    let resident: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
    Some(resident * 4096)
}

#[test]
fn headless_shell_reload_soak_bounds_objects_bindings_textures_and_fds() {
    let screens = vec![ScreenInfo::new("DP-1", 320, 180, 1.0).primary()];
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens);
    let mut baseline_counts: Option<(usize, usize)> = None;
    let mut baseline_textures: Option<(usize, u64, u64)> = None;
    let mut rss_after_warmup = None;
    let mut fd_after_warmup = None;
    for generation in 0..6usize {
        host.load_str(SOAK_SHELL).expect("soak shell loads");
        host.tick(50.0);
        host.runtime_mut().flush();
        let objects = host.runtime().engine().object_ids().len();
        let bindings = host.runtime().engine().bindings().len();
        assert!(objects > 8, "objects={objects}");
        assert!(bindings > 0, "bindings={bindings}");
        if let Some(expected) = baseline_counts {
            assert_eq!((objects, bindings), expected, "generation {generation} drifted");
        } else {
            baseline_counts = Some((objects, bindings));
        }
        let summary = match host.render_offscreen(2, 128) {
            Ok(summary) => summary,
            Err(HostError::Render(err)) => {
                eprintln!("skipping GPU host soak assertions: no adapter ({err})");
                return;
            }
            Err(other) => panic!("unexpected host error: {other}"),
        };
        assert_eq!(summary.rendered, 1, "{summary:?}");
        assert_eq!(summary.skipped, 0);
        let window = &summary.windows[0];
        assert!(window.stats.nodes > 0);
        let tex = (
            window.stats.textures,
            window.stats.texture_bytes,
            window.stats.vram_estimate_bytes,
        );
        if let Some(expected) = baseline_textures {
            assert_eq!(tex, expected, "texture/vram accounting drifted across reloads");
        } else {
            baseline_textures = Some(tex);
        }
        let shared = host.gpu_shared().expect("shared GPU");
        assert_eq!(shared.pipeline_set_count(), 1);
        assert!(shared.layer_pool_len() <= 8);
        assert!(shared.layer_pool_bytes() <= 32 * 1024 * 1024);
        let renderer = host.renderer(window.window).expect("window renderer");
        assert!(renderer.video_texture_count() <= 32);
        assert!(renderer.stats().draw_calls > 0);
        assert!(renderer.stats().layers_acquired > 0);
        // A clean pass must not repaint or upload anything.
        let clean = host.render_offscreen(2, 128).expect("clean render");
        assert_eq!(clean.rendered, 0);
        assert_eq!(clean.skipped, 1);
        if generation == 1 {
            rss_after_warmup = rss_bytes();
            fd_after_warmup = fd_count();
        }
    }
    host.shutdown().expect("shutdown");
    if let (Some(before), Some(after)) = (rss_after_warmup, rss_bytes()) {
        assert!(
            after <= before.saturating_add(128 * 1024 * 1024),
            "reload soak RSS grew excessively: {before} -> {after}"
        );
    }
    if let (Some(before), Some(after)) = (fd_after_warmup, fd_count()) {
        assert!(
            after <= before + 4,
            "reload soak leaked fds: {before} -> {after}"
        );
    }
}


#[test]
fn tick_dirty_skips_idle_clean_windows_and_presents_after_invalidate() {
    let screens = vec![ScreenInfo::new("DP-1", 320, 180, 1.0).primary()];
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens);
    host.load_str(
        r##"
        import QtQuick
        import Quickshell
        import Quickshell.Wayland
        ShellRoot {
            PanelWindow {
                implicitWidth: 160; implicitHeight: 80
                color: "#112233"
                Rectangle { x: 4; y: 4; width: 20; height: 12; color: "#ff0000" }
            }
        }
        "##,
    )
    .expect("static shell loads");
    // The load marks the runtime dirty; the first dirty tick presents once.
    host.tick_dirty(16.0);
    let after_first = host.report().frames_presented;
    assert!(after_first >= 1, "manifest load should present once");
    // Idle ticks must not schedule frame callbacks for clean windows.
    for _ in 0..8 {
        host.tick_dirty(16.0);
    }
    assert_eq!(
        host.report().frames_presented,
        after_first,
        "clean idle ticks must not repaint"
    );
    // Explicit invalidation presents once, then goes clean again.
    let window = *host.window_objects().keys().next().expect("window");
    host.invalidate_window(window).expect("invalidate");
    host.tick_dirty(16.0);
    let after_invalidate = host.report().frames_presented;
    assert!(after_invalidate > after_first);
    for _ in 0..4 {
        host.tick_dirty(16.0);
    }
    assert_eq!(host.report().frames_presented, after_invalidate);
}
