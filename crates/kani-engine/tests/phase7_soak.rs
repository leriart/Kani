// SPDX-License-Identifier: AGPL-3.0-only
//! Phase 7 extended deterministic soak: full QML runtime stack with services,
//! IPC socket, media/canvas/effects, headless `wgpu` renderer when available,
//! bounded caches/RSS, FD/thread baselines and no orphan child processes.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use kani_engine::{build_object_scene, RenderError, Renderer};
use kani_runtime::{IpcServer, Runtime, RuntimeConfig, Screen};
use kani_shell::services::upower::{BatteryDevice, BatteryState, UPowerModel};
use kani_shell::services::{PowerProfilesInfo, ServiceEvent, UPowerSnapshot};
use qml_runtime::{ObjectId, QmlValue, Severity};

const ITERATIONS: usize = 48;
const SCENE_WIDTH: u32 = 128;
const SCENE_HEIGHT: u32 = 96;

const PW_DUMP: &str = r#"[
  {"id": 30, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"node.name": "soak_sink", "node.description": "Soak Sink", "media.class": "Audio/Sink", "audio.channels": 2}, "params": {"Props": [{"channelVolumes": [0.5, 0.5], "mute": false}]}}},
  {"id": 31, "type": "PipeWire:Interface:Node", "info": {"state": "suspended", "props": {"node.name": "soak_source", "node.description": "Soak Source", "media.class": "Audio/Source", "audio.channels": 1}, "params": {"Props": [{"channelVolumes": [0.8], "mute": true}]}}},
  {"id": 60, "type": "PipeWire:Interface:Link", "info": {"output-node-id": 31, "input-node-id": 30, "state": "active"}}
]"#;

const SOAK_QML: &str = r##"
import QtQuick
import QtQuick.Effects
import Quickshell
import Quickshell.Io
import Quickshell.Services.Notifications

Item {
    id: root
    width: 128
    height: 96
    property int ticks: 0
    property int version: 7
    property int notifications: 0

    Rectangle {
        id: background
        x: 0
        y: 0
        width: 128
        height: 96
        color: "#102030"
    }
    Text {
        x: 6
        y: 6
        text: "Soak 蟹 漢字"
        color: "#ffffff"
        font.pixelSize: 13
    }
    Canvas {
        x: 8
        y: 32
        width: 44
        height: 32
        onPaint: {
            var ctx = getContext("2d");
            ctx.fillStyle = "#ff0000";
            ctx.fillRect(0, 0, 22, 16);
        }
    }
    Rectangle {
        id: sourceItem
        x: 64
        y: 34
        width: 28
        height: 28
        color: "#00ff00"
        NumberAnimation on opacity {
            from: 1.0
            to: 0.5
            duration: 100
            loops: Animation.Infinite
        }
    }
    MultiEffect {
        x: 64
        y: 34
        width: 28
        height: 28
        source: sourceItem
        blurEnabled: true
        blur: 1.2
    }
    ListModel {
        id: rows
        ListElement { name: "a"; value: 1 }
        ListElement { name: "b"; value: 2 }
    }
    Repeater {
        model: rows
        Item { property string label: name }
    }
    ListView {
        width: 120
        height: 32
        model: rows
        delegate: Component { Item { property string label: name } }
    }
    FileView {
        id: file
        path: "/virtual/state.json"
        preload: true
        watchChanges: true
    }
    Process {
        id: childProcess
        running: true
        command: ["/bin/true"]
    }
    IpcHandler {
        id: ipc
        target: "soak7"
        property int count: 1
        signal changed(int value)
        function ping(): string { return "pong" }
        function bump(): int { count = count + 1; changed(count); return count; }
    }
    NotificationServer {
        id: server
        onNotification: function(notification) { root.notifications += 1; }
    }
    Timer {
        interval: 10
        repeat: true
        running: true
        onTriggered: root.ticks += 1
    }
    function notify() {
        return server.notify({ appName: "soak", summary: "hello", body: "body" });
    }
}
"##;

fn layout_screens() -> Vec<Screen> {
    vec![
        Screen {
            name: "DP-1".into(),
            width: 1920,
            height: 1080,
            scale: 1.0,
            primary: true,
            x: 0,
            y: 0,
        },
        Screen {
            name: "DP-2".into(),
            width: 1280,
            height: 720,
            scale: 1.25,
            primary: false,
            x: -1280,
            y: 0,
        },
        Screen {
            name: "HDMI-A-1".into(),
            width: 2560,
            height: 1440,
            scale: 1.5,
            primary: false,
            x: 1920,
            y: -200,
        },
        Screen {
            name: "eDP-1".into(),
            width: 2560,
            height: 1600,
            scale: 2.0,
            primary: false,
            x: 0,
            y: 1080,
        },
    ]
}

fn temp_root() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kani-engine-p7-soak-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn count_fds() -> usize {
    std::fs::read_dir("/proc/self/fd")
        .map(|entries| entries.count())
        .unwrap_or(0)
}

fn count_threads() -> usize {
    std::fs::read_dir("/proc/self/task")
        .map(|entries| entries.count())
        .unwrap_or(0)
}

fn count_children() -> usize {
    let mut total = 0usize;
    if let Ok(tasks) = std::fs::read_dir("/proc/self/task") {
        for task in tasks.flatten() {
            if let Ok(text) = std::fs::read_to_string(task.path().join("children")) {
                total += text.split_whitespace().count();
            }
        }
    }
    total
}

fn wait_until(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if condition() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn find_id(runtime: &Runtime, name: &str) -> ObjectId {
    runtime
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            runtime
                .engine()
                .object(*id)
                .and_then(|object| object.id_name.as_deref())
                == Some(name)
        })
        .unwrap_or_else(|| panic!("id {name} not found"))
}

fn upower_snapshot() -> UPowerSnapshot {
    let mut model = UPowerModel::new();
    model.service_available = true;
    model.on_battery = true;
    let mut device = BatteryDevice::new("/org/freedesktop/UPower/devices/battery_BAT0");
    device.model = "Soak Cell".into();
    device.percentage = 72.0;
    device.state = BatteryState::Discharging;
    device.is_present = true;
    device.capacity = 91.0;
    device.time_to_empty_s = 3600;
    model.update_device(device);
    model.set_display_device("/org/freedesktop/UPower/devices/battery_BAT0");
    UPowerSnapshot {
        model,
        power_profiles: PowerProfilesInfo {
            available: true,
            active_profile: "balanced".into(),
            profiles: vec!["balanced".into(), "performance".into()],
            degradation_reason: String::new(),
            holds: Vec::new(),
        },
    }
}

#[test]
fn full_stack_deterministic_soak_is_bounded_and_orphan_free() {
    let root_dir = temp_root();
    let socket_path = root_dir.join("quickshell/by-id/soak7/ipc.sock");
    let mut fds_baseline = count_fds();
    let mut threads_baseline = count_threads();
    let mut children_baseline = count_children();
    let mut rss_before_kb = kani_runtime::process_rss_kb();

    let mut renderer = match Renderer::new_headless(SCENE_WIDTH, SCENE_HEIGHT) {
        Ok(renderer) => Some(renderer),
        Err(RenderError::NoAdapter(message)) => {
            eprintln!("phase7 soak: renderer skipped, no adapter ({message})");
            None
        }
        Err(other) => panic!("unexpected headless renderer error: {other}"),
    };
    let mut rendered_frames = 0usize;
    let mut scene_nodes_total = 0usize;
    let mut baseline_counts: Option<(usize, usize, usize)> = None;
    let mut max_cached_bytes = 0u64;

    for iteration in 0..ITERATIONS {
        let config = RuntimeConfig::isolated()
            .with_screens(layout_screens())
            .with_file("/virtual/state.json", r#"{"enabled": true, "n": 7}"#)
            .with_pipewire_dump(PW_DUMP)
            .with_allowed_process("/bin/true");
        let mut runtime = Runtime::with_config(config);
        runtime.poll_services();
        let upower = runtime.service_object("UPower").expect("UPower singleton");
        let pipewire = runtime.service_object("Pipewire").expect("Pipewire singleton");
        assert_eq!(
            runtime
                .engine()
                .get_property(pipewire, "ready")
                .map(|value| value.is_truthy())
                .unwrap_or(false),
            true
        );
        // Services snapshots are applied before the baseline so their native
        // model objects are part of the steady-state singletons.
        runtime.inject_service_event(ServiceEvent::UPower(upower_snapshot()));
        runtime.poll_services();
        runtime.engine_mut().flush();
        assert!(
            runtime
                .engine()
                .get_property(upower, "onBattery")
                .map(|value| value.is_truthy())
                .unwrap_or(false)
        );
        let base = (
            runtime.engine().object_ids().len(),
            runtime.engine().bindings().len(),
            runtime.engine().scope_count(),
        );

        runtime.start_ipc_server(&socket_path).expect("bind soak IPC socket");
        let root = runtime.load_str(SOAK_QML).expect("soak QML loads");
        runtime.engine_mut().flush();
        runtime.engine_mut().tick(16.0);
        runtime.ipc_sync();

        let errors: Vec<_> = runtime
            .diagnostics()
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Error)
            .map(|diagnostic| diagnostic.message.clone())
            .collect();
        assert!(errors.is_empty(), "iteration {iteration}: {errors:?}");
        assert_eq!(
            runtime
                .engine()
                .get_property(find_id(&runtime, "file"), "text")
                .unwrap()
                .to_js_string(),
            r#"{"enabled": true, "n": 7}"#
        );
        let notification = runtime.engine_mut().invoke(root, "notify", Vec::new()).unwrap();
        assert_eq!(notification, QmlValue::Number(1.0));
        assert_eq!(
            runtime.ipc_call("soak7", "ping", &[]).unwrap(),
            kani_runtime::serde_json::json!("pong")
        );
        let caller = 5000 + iteration as u64;
        assert!(runtime.ipc_connect_client(caller));
        let sub = runtime.ipc_subscribe(caller, "soak7", "changed").unwrap();
        assert_eq!(
            runtime.ipc_call("soak7", "bump", &[]).unwrap(),
            kani_runtime::serde_json::json!(2)
        );
        assert!(runtime.ipc_take_events(Some(caller)).len() >= 1);
        assert!(runtime.ipc_unsubscribe(sub));
        assert_eq!(runtime.ipc_disconnect_client(caller), 0);
        assert_eq!(runtime.ipc_stats().handlers, 1);
        assert_eq!(runtime.ipc_stats().subscriptions, 0);
        assert_eq!(runtime.ipc_stats().pending_events, 0);
        assert_eq!(runtime.process_log().len(), 1, "dry/real process started once");

        let (scene, scene_diagnostics) =
            build_object_scene(runtime.engine(), root, None);
        assert!(
            scene_diagnostics.iter().all(|diagnostic| !diagnostic.contains("error")),
            "iteration {iteration}: scene diagnostics {scene_diagnostics:?}"
        );
        let nodes = scene.resolve().len();
        assert!(nodes >= 4, "iteration {iteration}: scene only has {nodes} nodes");
        scene_nodes_total += nodes;
        if let Some(renderer) = renderer.as_mut() {
            let pixels = renderer
                .render_to_rgba(&scene)
                .unwrap_or_else(|error| panic!("iteration {iteration}: render failed: {error}"));
            assert_eq!(pixels.len(), (SCENE_WIDTH * SCENE_HEIGHT * 4) as usize);
            assert!(pixels.iter().any(|byte| *byte != 0), "iteration {iteration}: blank frame");
            let config = renderer.cache_config();
            assert!(renderer.layer_pool_len() <= config.layer_pool_max_layers);
            assert!(renderer.layer_pool_bytes() <= config.layer_pool_max_bytes);
            let cached = renderer.cached_bytes();
            max_cached_bytes = max_cached_bytes.max(cached);
            assert!(cached <= 128 * 1024 * 1024, "renderer cache grew to {cached}");
            rendered_frames += 1;
        }

        // Exercise the loaded graph before unloading.
        runtime.engine_mut().invoke(root, "notify", Vec::new()).unwrap();
        runtime.engine_mut().flush();
        runtime.unload_root();
        runtime.engine_mut().flush();
        let after_unload = (
            runtime.engine().object_ids().len(),
            runtime.engine().bindings().len(),
            runtime.engine().scope_count(),
        );
        assert_eq!(after_unload, base, "iteration {iteration}: unload leaked engine state");
        assert_eq!(runtime.ipc_stats().handlers, 0);
        assert_eq!(runtime.ipc_stats().subscriptions, 0);
        let counts_before = &mut baseline_counts;
        match counts_before {
            None => *counts_before = Some(base),
            Some(expected) => assert_eq!(&base, expected, "iteration {iteration}: steady-state drift"),
        }

        // Drop closes the IPC socket and joins runtime threads.
        drop(runtime);
        assert!(
            wait_until(Duration::from_secs(2), || !socket_path.exists()),
            "iteration {iteration}: IPC socket not removed"
        );
        assert!(
            wait_until(Duration::from_secs(2), || count_children() <= children_baseline),
            "iteration {iteration}: orphan/zombie child process(es): {}",
            count_children()
        );
        if iteration == 0 {
            // First iteration also warms up one-time device/renderer threads
            // and lazy allocations; capture steady-state baselines after it.
            fds_baseline = count_fds();
            threads_baseline = count_threads();
            children_baseline = count_children();
            rss_before_kb = kani_runtime::process_rss_kb();
        } else {
            assert!(
                wait_until(Duration::from_secs(2), || count_threads() <= threads_baseline + 1),
                "iteration {iteration}: thread baseline drifted: {threads_baseline} -> {}",
                count_threads()
            );
            assert!(
                count_fds() <= fds_baseline + 3,
                "iteration {iteration}: FD baseline drifted: {fds_baseline} -> {}",
                count_fds()
            );
        }
    }

    // Also exercise the socket server without keeping a runtime attached.
    let standalone = IpcServer::bind(root_dir.join("standalone.sock"), "soak7").unwrap();
    assert!(standalone.path().exists());
    standalone.shutdown();
    drop(standalone);

    if let Some(renderer) = renderer.as_mut() {
        renderer.on_hidden();
        assert_eq!(renderer.image_cache().len(), 0);
        assert_eq!(renderer.image_texture_count(), 0);
        assert_eq!(renderer.layer_pool_len(), 0);
        assert!(renderer.layer_pool_bytes() == 0);
    }

    assert!(
        wait_until(Duration::from_secs(3), || count_threads() <= threads_baseline + 1),
        "thread baseline drifted: {threads_baseline} -> {}",
        count_threads()
    );
    assert!(
        count_fds() <= fds_baseline + 4,
        "FD baseline drifted: {fds_baseline} -> {}",
        count_fds()
    );
    assert!(
        count_children() <= children_baseline,
        "orphan children left: {} (baseline {children_baseline})",
        count_children()
    );

    let rss_after_kb = kani_runtime::process_rss_kb();
    let allowance_kb = rss_before_kb / 2 + 64 * 1024;
    let growth_kb = rss_after_kb.saturating_sub(rss_before_kb);
    assert!(
        growth_kb <= allowance_kb,
        "RSS grew {growth_kb} kB over {ITERATIONS} iterations (before {rss_before_kb}, after {rss_after_kb}, allowance {allowance_kb})"
    );
    eprintln!(
        "phase7 soak: {ITERATIONS} iterations, {rendered_frames} rendered frames, {scene_nodes_total} scene nodes, max renderer cache {max_cached_bytes} B, RSS {rss_before_kb} -> {rss_after_kb} kB (growth {growth_kb} kB, allowance {allowance_kb} kB), threads {threads_baseline}->{}, fds {fds_baseline}->{}, children {children_baseline}->{}",
        count_threads(),
        count_fds(),
        count_children()
    );
    let _ = std::fs::remove_dir_all(&root_dir);
}
