// SPDX-License-Identifier: AGPL-3.0-only
//! Frame-pacing proof for the headless host loop: idle shells must not
//! present or rebuild scenes, while visual changes, animations, input,
//! IPC and reloads must keep working.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use kani_host::HeadlessShell;
use kani_render::NodeKind;
use kani_runtime::serde_json::{json, Value as JsonValue};
use kani_runtime::RuntimeConfig;
use kani_session::ScreenInfo;
use kani_wayland::{CompositorEvent, FocusTarget, KeyState, BTN_LEFT};

fn screens() -> Vec<ScreenInfo> {
    vec![ScreenInfo::new("DP-1", 1920, 1080, 1.0).primary()]
}

const STATIC: &str = r##"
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
        Rectangle { x: 4; y: 4; width: 10; height: 10; color: "#ff0000" }
    }
}
"##;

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
        Rectangle { width: 10 + count; height: 10; color: "#ff0000" }
    }
}
"##;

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

const CLICKABLE: &str = r##"
import QtQuick
import Quickshell
import Quickshell.Wayland
ShellRoot {
    PanelWindow {
        id: panel
        implicitWidth: 240
        implicitHeight: 120
        color: "#101010"
        anchors { top: true; left: true; right: true }
        property int clicks: 0
        Rectangle {
            id: box
            x: 10; y: 10; width: 20; height: 20
            color: panel.clicks > 0 ? "#0000ff" : "#ff0000"
        }
        MouseArea {
            anchors.fill: parent
            onClicked: panel.clicks++
        }
    }
}
"##;

fn load(source: &str) -> HeadlessShell {
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens());
    host.load_str(source).expect("shell loads");
    host
}

fn rect_colors(host: &HeadlessShell, window: kani_session::WindowId) -> Vec<String> {
    let (scene, _) = host.window_scene(window).expect("window scene");
    scene
        .resolve()
        .iter()
        .filter_map(|node| match &node.kind {
            NodeKind::Rect { color, .. } => Some(format!("{color:?}")),
            _ => None,
        })
        .collect()
}

#[test]
fn idle_ticks_do_not_present() {
    let mut host = load(STATIC);
    host.tick_dirty(16.0);
    let after_first = host.report().frames_presented;
    assert_eq!(after_first, 1, "first dirty tick presents the one window");
    for _ in 0..100 {
        host.tick_dirty(16.0);
    }
    assert_eq!(
        host.report().frames_presented,
        after_first,
        "100 idle ticks must not present anything (was: present every tick)"
    );
    assert_eq!(host.report().ticks, 101);
}

#[test]
fn timer_fire_presents_exactly_when_due() {
    let mut host = load(TIMER);
    host.tick_dirty(16.0);
    let after_first = host.report().frames_presented;
    // 100ms of ticks: the 1s timer is not due, nothing presents.
    for _ in 0..6 {
        host.tick_dirty(16.0);
    }
    assert_eq!(host.report().frames_presented, after_first);
    // Crossing the deadline fires the timer once and presents once.
    host.tick_dirty(1000.0);
    let after_fire = host.report().frames_presented;
    assert_eq!(
        after_fire,
        after_first + 1,
        "timer fire must present exactly the dirty window"
    );
    // Back to idle: no further presents until the next fire.
    for _ in 0..10 {
        host.tick_dirty(16.0);
    }
    assert_eq!(host.report().frames_presented, after_fire);
}

#[test]
fn animation_keeps_presenting_every_tick() {
    let mut host = load(ANIM);
    host.tick_dirty(16.0);
    let mut last = host.report().frames_presented;
    for _ in 0..30 {
        host.tick_dirty(16.0);
        let now = host.report().frames_presented;
        assert!(now > last, "animating shell must present every tick");
        last = now;
    }
}

#[test]
fn input_click_marks_dirty_and_presents() {
    let mut host = load(CLICKABLE);
    host.tick_dirty(16.0);
    let after_first = host.report().frames_presented;
    let (window, panel) = host
        .window_objects()
        .iter()
        .next()
        .map(|(w, o)| (*w, *o))
        .expect("one window");
    let surface = host
        .session()
        .window(window)
        .and_then(|record| record.surface)
        .expect("mapped surface");
    let colors_before = rect_colors(&host, window);

    host.send_input_event(CompositorEvent::PointerEnter {
        target: FocusTarget::Surface(surface),
        x: 15.0,
        y: 15.0,
    });
    host.send_input_event(CompositorEvent::PointerMotion { x: 15.0, y: 15.0 });
    host.send_input_event(CompositorEvent::PointerButton {
        button: BTN_LEFT,
        state: KeyState::Pressed,
        time: 1,
        serial: 1,
    });
    host.send_input_event(CompositorEvent::PointerButton {
        button: BTN_LEFT,
        state: KeyState::Released,
        time: 2,
        serial: 2,
    });
    host.send_input_event(CompositorEvent::PointerFrame);

    let clicks = host
        .runtime()
        .engine()
        .get_property(panel, "clicks")
        .expect("clicks property")
        .as_f64()
        .unwrap_or(-1.0);
    assert_eq!(clicks, 1.0, "click must reach the MouseArea handler");

    host.tick_dirty(16.0);
    assert!(
        host.report().frames_presented > after_first,
        "input-driven change must present on the next tick"
    );
    let colors_after = rect_colors(&host, window);
    assert_ne!(
        colors_before, colors_after,
        "updated scene must reflect the click (blue box)"
    );
    assert!(
        colors_after.iter().any(|c| c.contains("b: 1.0")),
        "blue box must appear in updated scene: {colors_after:?}"
    );
}

#[test]
fn reload_presents_new_generation_and_goes_idle() {
    let mut host = load(STATIC);
    host.tick_dirty(16.0);
    let window = *host.window_objects().keys().next().expect("window");
    let colors_before = rect_colors(&host, window);
    let after_first = host.report().frames_presented;

    let reloaded = STATIC.replace("#ff0000", "#00ff00");
    host.load_str(&reloaded).expect("reload loads");
    host.tick_dirty(16.0);
    assert!(
        host.report().frames_presented > after_first,
        "reloaded generation must present"
    );
    let window = *host.window_objects().keys().next().expect("window");
    let colors_after = rect_colors(&host, window);
    assert_ne!(colors_before, colors_after, "reload must change the scene");

    let settled = host.report().frames_presented;
    for _ in 0..20 {
        host.tick_dirty(16.0);
    }
    assert_eq!(
        host.report().frames_presented,
        settled,
        "reloaded static shell must go idle again"
    );
}

#[test]
fn offscreen_scene_cache_rebuilds_only_on_change() {
    let mut host = load(STATIC);
    host.tick_dirty(16.0);
    let first = match host.render_offscreen(4, 256) {
        Ok(summary) => summary,
        Err(_) => return, // no GPU adapter in this environment
    };
    if first.rendered == 0 {
        return; // nothing visible to render here
    }
    let built_after_first = host.scenes_built();
    assert!(built_after_first >= 1, "first render must build scenes");

    // No visual change since the first render: the cache must serve the
    // scene without rebuilding or re-uploading it.
    let rendered_again = host.render_offscreen(4, 256).expect("second render");
    assert_eq!(
        host.scenes_built(),
        built_after_first,
        "unchanged revision must not rebuild scenes"
    );
    assert!(
        host.scenes_reused() >= 1,
        "second render must reuse the cached scene"
    );
    assert_eq!(
        rendered_again.rendered, 0,
        "clean cached scene must skip the GPU upload"
    );

    // Explicit invalidation drops the cache; the next render rebuilds.
    host.invalidate_scene_cache();
    let _ = host.render_offscreen(4, 256).expect("third render");
    assert!(
        host.scenes_built() > built_after_first,
        "invalidated cache must rebuild"
    );
}

fn temp_socket(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kani-frame-pacing-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("ipc.sock")
}

#[test]
fn ipc_request_is_served_between_idle_ticks() {
    let mut host = load(STATIC);
    host.tick_dirty(16.0);
    let settled = host.report().frames_presented;
    for _ in 0..5 {
        host.tick_dirty(16.0);
    }
    assert_eq!(host.report().frames_presented, settled);

    let server = kani_runtime::IpcServer::bind(temp_socket("status"), "frame-pacing")
        .expect("ipc server binds");
    host.runtime_mut()
        .runtime_mut()
        .attach_ipc_server(server.clone());

    let path = server.path().to_path_buf();
    let client = std::thread::spawn(move || {
        let mut stream = UnixStream::connect(&path).expect("ipc connect");
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let send = |stream: &mut UnixStream, value: &JsonValue| {
            let mut line = kani_runtime::serde_json::to_string(value).unwrap();
            line.push('\n');
            stream.write_all(line.as_bytes()).unwrap();
        };
        send(
            &mut stream,
            &json!({
                "type": "hello",
                "protocol": kani_runtime::IPC_PROTOCOL,
                "version": kani_runtime::IPC_PROTOCOL_VERSION,
                "capabilities": ["json-lines", "streaming"],
            }),
        );
        let mut hello = String::new();
        reader.read_line(&mut hello).expect("hello reply");
        send(&mut stream, &json!({"type": "request", "id": 7, "op": "status"}));
        let mut line = String::new();
        reader.read_line(&mut line).expect("status reply");
        line
    });

    // Drive idle ticks until the runtime answers (bounded).
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        host.tick_dirty(16.0);
        host.runtime_mut().runtime_mut().poll_ipc();
        if client.is_finished() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let reply = client.join().expect("client thread");
    let value: JsonValue =
        kani_runtime::serde_json::from_str(reply.trim()).expect("json reply");
    assert_eq!(value["type"], "response", "reply: {value}");
    assert_eq!(value["id"], 7);
    assert_eq!(value["ok"], true, "reply: {value}");
    server.shutdown();
}

#[test]
fn kabuto_shell_loads_with_zero_diagnostics_and_idles() {
    let root = PathBuf::from("/home/deck/Documents/GitHub/kabuto-shell/shell.qml");
    if !root.is_file() {
        eprintln!("skipping: Kabuto shell not present");
        return;
    }
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens());
    host.load_file(&root).expect("Kabuto loads");
    let errors: Vec<_> = host
        .runtime()
        .diagnostics()
        .iter()
        .filter(|d| format!("{:?}", d.severity).eq_ignore_ascii_case("error"))
        .collect();
    assert!(
        errors.is_empty(),
        "Kabuto must load with zero error diagnostics, got: {errors:?}"
    );
    // Settle intro animations, then idle ticks must stop presenting.
    for _ in 0..200 {
        host.tick_dirty(16.0);
    }
    let settled = host.report().frames_presented;
    let windows = host.report().session_windows as u64;
    for _ in 0..120 {
        host.tick_dirty(16.0);
    }
    let after_idle = host.report().frames_presented;
    // During ~2s of idle ticks only the 1-per-second clock may present
    // (each fire presents at most every mapped window); per-tick presents
    // would be ~120 * windows.
    let delta = after_idle.saturating_sub(settled);
    assert!(
        delta <= 2 * windows.max(1),
        "idle Kabuto must not present per tick (settled={settled}, after={after_idle}, delta={delta})"
    );
}
