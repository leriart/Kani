// SPDX-License-Identifier: AGPL-3.0-only
//! Phase 7 reload/hot-reload leak and error-recovery tests.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use kani_runtime::{IpcServer, Runtime, RuntimeConfig, Screen};
use qml_runtime::{Engine, ObjectId, QmlValue, Severity};

static PROCESS_GUARD: Mutex<()> = Mutex::new(());
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "kani-phase7-{tag}-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn process_guard() -> std::sync::MutexGuard<'static, ()> {
    PROCESS_GUARD.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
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

fn number(engine: &Engine, object: ObjectId, name: &str) -> f64 {
    engine
        .get_property(object, name)
        .unwrap_or_else(|error| panic!("property {name}: {error}"))
        .as_f64()
        .unwrap_or_else(|| panic!("property {name} is not numeric"))
}

fn text(engine: &Engine, object: ObjectId, name: &str) -> String {
    engine
        .get_property(object, name)
        .unwrap_or_else(|error| panic!("property {name}: {error}"))
        .to_js_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Baseline {
    objects: usize,
    bindings: usize,
    scopes: usize,
    async_jobs: usize,
    timers: usize,
    handlers: usize,
    functions: usize,
    properties: usize,
    signals: usize,
    clients: usize,
    subscriptions: usize,
    pending_events: usize,
}

fn baseline(runtime: &Runtime) -> Baseline {
    let engine = runtime.engine();
    let timers = engine
        .object_ids()
        .into_iter()
        .filter(|id| engine.type_name(*id) == Some("Timer"))
        .count();
    let ipc = runtime.ipc_stats();
    Baseline {
        objects: engine.object_ids().len(),
        bindings: engine.bindings().len(),
        scopes: engine.scope_count(),
        async_jobs: engine.pending_async_jobs(),
        timers,
        handlers: ipc.handlers,
        functions: ipc.functions,
        properties: ipc.properties,
        signals: ipc.signals,
        clients: ipc.clients,
        subscriptions: ipc.subscriptions,
        pending_events: ipc.pending_events,
    }
}

const RICH_QML: &str = r##"
import QtQuick
import QtQuick.Controls
import QtQuick.Effects
import Qt5Compat.GraphicalEffects
import QtMultimedia
import Quickshell
import Quickshell.Io
import Quickshell.Services.Notifications
import Quickshell.Services.UPower
import Quickshell.Services.Pipewire
import Quickshell.Services.SystemTray
import Quickshell.Services.Mpris

ShellRoot {
    id: root
    property bool loaded: true
    property int count: 3
    property int ticks: 0
    property int notifications: 0
    property string lastLabel: ""

    ListModel {
        id: rows
        ListElement { name: "a"; value: 1 }
        ListElement { name: "b"; value: 2 }
    }
    Repeater {
        id: repeater
        model: rows
        Item { property string label: name }
    }
    Loader {
        id: loader
        active: root.loaded
        sourceComponent: Component {
            Item {
                property int marker: 1
                Component.onCompleted: root.ticks += 1
            }
        }
    }
    ListView {
        width: 120
        height: 60
        model: rows
        delegate: Component { Item { property string label: name } }
    }
    GridView {
        width: 120
        height: 60
        model: rows
        delegate: Component { Item { property string label: name } }
    }
    Canvas {
        id: canvas
        width: 24
        height: 24
        onPaint: {
            var ctx = getContext("2d");
            ctx.fillStyle = "#ff0000";
            ctx.fillRect(0, 0, 12, 12);
        }
    }
    Rectangle {
        id: sourceItem
        width: 24
        height: 24
        color: "#00ff00"
    }
    ColorOverlay { source: sourceItem; color: "#0000ff" }
    DropShadow { source: sourceItem; radius: 2; samples: 4 }
    MultiEffect { source: sourceItem; blurEnabled: true }
    MediaPlayer {
        id: player
        loops: 1
    }
    AudioOutput { id: output; volume: 0.5 }
    SoundEffect { id: sound; loops: 1; volume: 0.2 }
    AudioInput { id: mic }
    VideoOutput { id: videoOut; width: 24; height: 24 }
    VideoFrameRelay { id: relay; source: player; sink: videoOut }
    AnimatedImage { id: animated }
    FileView {
        id: file
        path: "/virtual/state.json"
        preload: true
        watchChanges: true
        JsonAdapter {
            id: adapter
            property bool enabled: false
        }
    }
    Process {
        id: dryProcess
        command: ["kani-phase7-dry-run"]
    }
    IpcHandler {
        id: ipc
        target: "phase7"
        property int count: 2
        signal changed(int value)
        function ping(): string { return "pong" }
        function increment(step: int): int { count = count + step; changed(count); return count; }
    }
    NotificationServer {
        id: server
        onNotification: function(notification) { root.notifications += 1; }
    }
    Variants {
        id: variants
        model: Quickshell.screens
        delegate: Item {
            required property var modelData
            property string screenName: modelData.name
        }
    }
    Timer {
        interval: 16
        repeat: true
        running: true
        onTriggered: root.ticks += 1
    }
    function appendRow(name) { rows.append({ name: name, value: rows.count }); }
    function clearRows() { rows.clear(); }
    function reloadLoader() { loader.reload(); }
    function notify() {
        return server.notify({ appName: "phase7", summary: "hello", body: "body" });
    }
}
"##;

fn rich_config(config: RuntimeConfig) -> RuntimeConfig {
    let config = config
        .with_screens(vec![
            Screen { name: "DP-1".into(), x: 0, y: 0, ..Screen::new("DP-1", 1920, 1080, 1.0, true) },
            Screen { name: "HDMI-A-1".into(), x: -1280, y: 0, ..Screen::new("HDMI-A-1", 1280, 720, 1.25, false) },
        ])
        .with_file("/virtual/state.json", r#"{"enabled": true}"#);
    config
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

#[test]
fn rich_reload_cycles_release_objects_bindings_scopes_media_and_ipc() {
    let _guard = process_guard();
    let mut runtime = Runtime::with_config(rich_config(RuntimeConfig::isolated()));
    let mut root = runtime.load_str(RICH_QML).unwrap();
    runtime.engine_mut().flush();
    runtime.engine_mut().tick(20.0);
    runtime.ipc_sync();

    // Exercise the full object graph before measuring the loaded baseline.
    runtime.engine_mut().set_property(root, "loaded", false).unwrap();
    runtime.engine_mut().flush();
    runtime.engine_mut().set_property(root, "loaded", true).unwrap();
    runtime.engine_mut().flush();
    runtime.engine_mut().invoke(root, "appendRow", vec![QmlValue::String("c".into())]).unwrap();
    runtime.engine_mut().invoke(root, "clearRows", vec![]).unwrap();
    runtime.engine_mut().invoke(root, "reloadLoader", vec![]).unwrap();
    runtime.engine_mut().flush();
    let adapter = find_id(&runtime, "adapter");
    assert!(runtime
        .engine()
        .get_property(adapter, "enabled")
        .unwrap()
        .is_truthy());
    assert_eq!(text(runtime.engine(), find_id(&runtime, "ipc"), "target"), "phase7");
    assert_eq!(runtime.ipc_stats().handlers, 1);

    let mut media_slot = number(
        runtime.engine(),
        find_id(&runtime, "player"),
        "__kaniFrameSlot",
    );
    assert!(media_slot > 0.0);

    runtime.ipc_sync();
    let loaded = baseline(&runtime);
    assert_eq!(loaded.handlers, 1);
    assert!(loaded.objects > 20, "rich fixture should create many objects: {loaded:?}");
    assert!(loaded.scopes > 0);
    assert_eq!(runtime.diagnostics().iter().filter(|d| d.severity == Severity::Error).count(), 0,
        "{:?}", runtime.diagnostics());

    // Notify before reload: notification objects must not outlive the server.
    let notification_id = runtime.engine_mut().invoke(root, "notify", vec![]).unwrap();
    assert_eq!(notification_id, QmlValue::Number(1.0));
    runtime.engine_mut().flush();
    assert_eq!(
        number(runtime.engine(), root, "notifications"),
        1.0
    );


    let threads_after_load = count_threads();
    let fds_after_load = count_fds();

    for iteration in 0..40u64 {
        // Attach a client subscription and make it stale across reload.
        let client = 1000 + iteration;
        assert!(runtime.ipc_connect_client(client));
        let sub = runtime.ipc_subscribe(client, "phase7", "changed").unwrap();
        runtime.ipc_call("phase7", "increment", &[kani_runtime::serde_json::json!(1)]).unwrap();
        assert!(runtime.ipc_stats().pending_events >= 1);
        assert!(sub > 0);

        root = runtime
            .reload_str(RICH_QML)
            .unwrap_or_else(|error| panic!("iteration {iteration}: reload failed: {error}"));
        runtime.engine_mut().flush();
        runtime.engine_mut().tick(16.0);
        runtime.ipc_sync();

        assert_eq!(text(runtime.engine(), find_id(&runtime, "ipc"), "target"), "phase7");
        assert_eq!(
            runtime
                .ipc_call("phase7", "ping", &[])
                .unwrap(),
            kani_runtime::serde_json::json!("pong"),
            "iteration {iteration}"
        );
        let active_after_reload = runtime.ipc_stats();
        assert_eq!(active_after_reload.handlers, 1, "iteration {iteration}: {active_after_reload:?}");
        assert_eq!(active_after_reload.subscriptions, 0, "iteration {iteration}: old subs detached");
        assert_eq!(active_after_reload.pending_events, 0, "iteration {iteration}: old events dropped");
        // The client connection itself is separate from the handler lifecycle
        // and is cleaned up here to keep the baseline bounded.
        runtime.ipc_disconnect_client(client);

        let new_slot = number(
            runtime.engine(),
            find_id(&runtime, "player"),
            "__kaniFrameSlot",
        );
        assert!(new_slot > 0.0);
        assert!(
            kani_runtime::state::live_frame(media_slot as u64).is_none(),
            "iteration {iteration}: old media frame slot survived reload"
        );
        media_slot = new_slot;

        // Exercise the new generation too, so leaked containers accumulate
        // over time if they are not released on document replacement.
        runtime.engine_mut().set_property(root, "loaded", false).unwrap();
        runtime.engine_mut().flush();
        runtime.engine_mut().set_property(root, "loaded", true).unwrap();
        runtime.engine_mut().flush();
        runtime.engine_mut().invoke(root, "reloadLoader", vec![]).unwrap();
        runtime.engine_mut().invoke(root, "appendRow", vec![QmlValue::String("x".into())]).unwrap();
        runtime.engine_mut().invoke(root, "clearRows", vec![]).unwrap();
        runtime.engine_mut().flush();

        let current = baseline(&runtime);
        assert_eq!(
            current, loaded,
            "iteration {iteration}: leaked state after reload\nloaded={loaded:?}\ncurrent={current:?}"
        );
    }

    // Clean unload of the final generation returns to the singleton baseline.
    runtime.unload_root();
    runtime.engine_mut().flush();
    let empty = baseline(&runtime);
    assert_eq!(empty.handlers, 0);
    assert_eq!(empty.subscriptions, 0);
    assert_eq!(empty.pending_events, 0);
    assert!(empty.objects < loaded.objects);
    assert!(kani_runtime::state::live_frame(media_slot as u64).is_none());

    let threads_after_reloads = count_threads();
    let fds_after_reloads = count_fds();
    assert!(
        threads_after_reloads <= threads_after_load + 2,
        "thread count drifted across reloads: {threads_after_load} -> {threads_after_reloads}"
    );
    assert!(
        fds_after_reloads <= fds_after_load + 4,
        "FD count drifted across reloads: {fds_after_load} -> {fds_after_reloads}"
    );

    drop(runtime);
    assert!(wait_until(Duration::from_secs(2), || {
        count_threads() <= threads_after_load
    }), "background threads did not exit after runtime drop: {} -> {}", threads_after_load, count_threads());
    assert!(
        count_fds() <= fds_after_load + 2,
        "FD count drifted after runtime drop: {fds_after_load} -> {}",
        count_fds()
    );
}

#[test]
fn runtime_reload_recovers_from_corrupt_source_without_losing_generation() {
    let _guard = process_guard();
    let mut runtime = Runtime::with_config(rich_config(RuntimeConfig::isolated()));
    let root = runtime.load_str(RICH_QML).unwrap();
    runtime.engine_mut().flush();
    let baseline_objects = runtime.engine().object_ids().len();
    let baseline_bindings = runtime.engine().bindings().len();
    let baseline_scopes = runtime.engine().scope_count();

    let bad_sources = [
        "import QtQuick\nItem { width: 10",
        "import QtQuick\nItem { property var x: [",
        "import QtQuick\nItem { text: \"unterminated",
        "import QtQuick\nItem { enum E { A = [1 } }",
        "import QtQuick\nItem { x: /unterminated\n}",
        "import QtQuick\n\0\0\0",
        "import \"unterminated",
        "not qml at all {{{{{{",
        "",
    ];
    for (index, bad) in bad_sources.iter().enumerate() {
        assert!(
            runtime.reload_str(bad).is_err(),
            "bad source {index} unexpectedly loaded"
        );
        runtime.engine_mut().flush();
        // reload_str is transactional: failed parse/load leaves the previous
        // generation's root and bindings intact.
        assert_eq!(runtime.root(), Some(root), "bad source {index}");
        assert_eq!(runtime.engine().object_ids().len(), baseline_objects, "bad source {index}");
        assert_eq!(runtime.engine().bindings().len(), baseline_bindings, "bad source {index}");
        assert_eq!(runtime.engine().scope_count(), baseline_scopes, "bad source {index}");
        assert_eq!(
            runtime.engine().get_property(root, "loaded").unwrap(),
            QmlValue::Bool(true)
        );
    }

    // A valid reload after repeated failures still fully replaces the root.
    let new_root = runtime.reload_str(RICH_QML).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(runtime.root(), Some(new_root));
    assert_eq!(runtime.engine().object_ids().len(), baseline_objects);
    assert_eq!(runtime.engine().bindings().len(), baseline_bindings);
    assert_eq!(runtime.engine().scope_count(), baseline_scopes);
}

fn proc_pid_gone(pid: u32) -> bool {
    !std::path::Path::new(&format!("/proc/{pid}")).exists()
}

#[test]
fn reload_terminates_real_child_and_spawn_failure_is_clean() {
    let _guard = process_guard();
    let mut config = RuntimeConfig::isolated().with_real_processes(true);
    config.screens = Some(vec![Screen::new("DP-1", 800, 600, 1.0, true)]);
    let mut runtime = Runtime::with_config(config);
    let singleton_baseline = runtime.engine().object_ids().len();
    let source = r#"
        import QtQuick
        import Quickshell.Io
        QtObject {
            id: root
            property int started: 0
            property int exited: 0
            property string errorText: ""
            Process {
                id: sleeper
                running: true
                command: ["/bin/sh", "-c", "sleep 30"]
                onStarted: root.started += 1
                onExited: function(code, status) { root.exited += 1; }
            }
            Process {
                id: missing
                command: ["/definitely/not/a/real/kani-phase7-binary"]
                stderr: StdioCollector {
                    onStreamFinished: root.errorText = text
                }
                onExited: root.exited += 1
            }
            function runMissing() { missing.running = true; }
        }
    "#;
    let root = runtime.load_str(source).unwrap();
    runtime.engine_mut().flush();
    let sleeper = find_id(&runtime, "sleeper");
    let process_id = |runtime: &Runtime, object: ObjectId| -> f64 {
        runtime
            .engine()
            .get_property(object, "processId")
            .ok()
            .and_then(|value| value.as_f64())
            .unwrap_or(0.0)
    };
    assert!(
        wait_until(Duration::from_secs(3), || process_id(&runtime, sleeper) > 0.0),
        "sleeper did not start"
    );
    let pid = process_id(&runtime, sleeper) as u32;
    assert!(std::path::Path::new(&format!("/proc/{pid}")).exists());

    // Nonexistent executable must fail cleanly and report an exit, not panic.
    runtime.engine_mut().invoke(root, "runMissing", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert!(
        wait_until(Duration::from_secs(3), || {
            number(runtime.engine(), root, "exited") >= 1.0
        }),
        "spawn failure did not emit exited"
    );
    assert!(!runtime.diagnostics().iter().any(|d| d.message.contains("panicked")));

    // Reloading/destroying the root kills and reaps the real child process.
    let new_root = runtime.reload_str(source).unwrap();
    runtime.engine_mut().flush();
    assert_ne!(new_root, root);
    assert!(
        wait_until(Duration::from_secs(3), || proc_pid_gone(pid)),
        "child process {pid} still alive or zombie after reload"
    );
    assert!(
        !runtime
            .engine()
            .object_ids()
            .iter()
            .any(|id| runtime.engine().type_name(*id) == Some("Process")
                && process_id(&runtime, *id) == pid as f64),
        "old process object survived reload"
    );

    runtime.unload_root();
    runtime.engine_mut().flush();
    assert_eq!(runtime.engine().object_ids().len(), singleton_baseline);
}

#[test]
fn socket_ipc_reloads_keep_socket_clean_and_release_fds_threads() {
    let _guard = process_guard();
    let temp = TempDir::new("ipc-reload");
    let socket_path = temp.path().join("quickshell/by-id/phase7/ipc.sock");
    let fds_before = count_fds();
    let threads_before = count_threads();

    for cycle in 0..12 {
        let mut runtime = Runtime::with_config(rich_config(RuntimeConfig::isolated()));
        runtime.load_str(RICH_QML).unwrap();
        let server = IpcServer::bind(&socket_path, "phase7").unwrap();
        runtime.attach_ipc_server(server.clone());
        runtime.ipc_sync();
        assert!(socket_path.exists(), "cycle {cycle}: socket missing");

        // Malformed requests/JSON lines must not kill the server or panic.
        {
            use std::io::Write;
            let mut stream = std::os::unix::net::UnixStream::connect(&socket_path).unwrap();
            stream.write_all(b"{not json}\n").unwrap();
            stream.write_all(b"[\"unexpected\"]\n").unwrap();
            stream.write_all(b"\n").unwrap();
            stream.flush().unwrap();
            // Invalid hello produces a controlled error response, then EOF.
            let mut buf = String::new();
            use std::io::Read;
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let _ = stream.read_to_string(&mut buf);
            assert!(buf.contains("hello") || buf.is_empty(), "cycle {cycle}: {buf:?}");
        }

        for _ in 0..3 {
            runtime.reload_str(RICH_QML).unwrap();
            runtime.poll_ipc();
            runtime.engine_mut().flush();
        }
        runtime.reload_str("import QtQuick\nItem { broken").unwrap_err();
        assert_eq!(runtime.ipc_stats().handlers, 1);
        assert_eq!(runtime.ipc_stats().subscriptions, 0);

        // Client disconnect and server shutdown must unlink the socket on the
        // last handle and join worker threads.
        runtime.shutdown_ipc_server();
        server.shutdown();
        drop(server);
        drop(runtime);
        assert!(
            wait_until(Duration::from_secs(2), || !socket_path.exists()),
            "cycle {cycle}: socket file not removed"
        );
    }

    assert!(
        wait_until(Duration::from_secs(3), || count_threads() <= threads_before),
        "IPC server threads leaked: {threads_before} -> {}",
        count_threads()
    );
    assert!(
        count_fds() <= fds_before + 2,
        "IPC server FDs leaked: {fds_before} -> {}",
        count_fds()
    );
}

#[test]
fn fileview_watch_reload_cycles_release_watch_state_and_fds() {
    let _guard = process_guard();
    let temp = TempDir::new("fileview-reload");
    let watched_path = temp.path().join("watched.txt");
    std::fs::write(&watched_path, "one").unwrap();
    let fds_before = count_fds();
    let threads_before = count_threads();
    let source = format!(
        r#"
        import QtQuick
        import Quickshell.Io
        QtObject {{
            id: root
            property int changes: 0
            property int loaded: 0
            FileView {{
                id: file
                path: "{}"
                preload: true
                watchChanges: true
                onLoaded: root.loaded += 1
                onFileChanged: root.changes += 1
                onLoadFailed: root.loaded += 0
            }}
            function write(value) {{ file.setText(value); }}
        }}
        "#,
        watched_path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"")
    );
    let mut config = RuntimeConfig::isolated().with_write_root(temp.path());
    config.allow_real_reads = true;
    let mut runtime = Runtime::with_config(config);
    for iteration in 0..25 {
        let root = runtime.load_str(&source).unwrap();
        runtime.engine_mut().flush();
        assert!(
            wait_until(Duration::from_secs(2), || {
                runtime.engine().get_property(root, "loaded").ok()
                    == Some(QmlValue::Number(1.0))
            }),
            "iteration {iteration}: FileView did not load"
        );
        std::fs::write(&watched_path, format!("value-{iteration}")).unwrap();
        runtime.engine_mut().flush();
        // Reload before waiting for the watcher; stale watch entries must be
        // dropped instead of accumulating per generation.
    }
    runtime.unload_root();
    runtime.engine_mut().flush();
    assert!(
        wait_until(Duration::from_secs(2), || count_threads() <= threads_before + 1),
        "FileView watcher threads leaked: {threads_before} -> {}",
        count_threads()
    );
    drop(runtime);
    assert!(
        wait_until(Duration::from_secs(2), || count_threads() <= threads_before),
        "FileView watcher thread survived runtime drop: {threads_before} -> {}",
        count_threads()
    );
    assert!(
        count_fds() <= fds_before + 2,
        "FileView leaked FDs: {fds_before} -> {}",
        count_fds()
    );
}
