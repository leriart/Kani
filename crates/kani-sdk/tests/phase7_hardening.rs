// SPDX-License-Identifier: AGPL-3.0-only
//! Phase 7 SDK reload/hot-reload leak and error-recovery tests.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kani_sdk::{
    DiagnosticSource, FakeWatcher, IpcHandler, KaniApp, KaniEvent, LifecycleState, NativeService,
    PropertyKind, QmlValue, ServiceContext, TypeMetadata,
};
use kani_session::ScreenInfo;

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
static PROC_GUARD: Mutex<()> = Mutex::new(());

fn proc_guard() -> std::sync::MutexGuard<'static, ()> {
    PROC_GUARD.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct TempShell {
    root: PathBuf,
}

impl TempShell {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "kani-sdk-p7-{tag}-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    fn root(&self) -> &std::path::Path {
        &self.root
    }

    fn shell_qml(&self) -> PathBuf {
        self.root.join("shell.qml")
    }

    fn write_shell(&self, contents: &str) {
        std::fs::write(self.shell_qml(), contents).unwrap();
    }
}

impl Drop for TempShell {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct ReloadService {
    attaches: Arc<AtomicUsize>,
    reloads: Arc<AtomicUsize>,
    shutdowns: Arc<AtomicUsize>,
    log: Arc<Mutex<Vec<String>>>,
}

impl ReloadService {
    fn new() -> Self {
        Self {
            attaches: Arc::new(AtomicUsize::new(0)),
            reloads: Arc::new(AtomicUsize::new(0)),
            shutdowns: Arc::new(AtomicUsize::new(0)),
            log: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl NativeService for ReloadService {
    fn name(&self) -> &str {
        "phase7-service"
    }

    fn types(&self) -> Vec<TypeMetadata> {
        vec![TypeMetadata::new("Phase7ServiceModel")
            .with_property("value", PropertyKind::Int, QmlValue::Number(0.0))]
    }

    fn attach(&mut self, ctx: &mut ServiceContext<'_>) -> Result<(), String> {
        self.attaches.fetch_add(1, Ordering::SeqCst);
        self.log.lock().unwrap().push("attach".into());
        ctx.ipc
            .register(
                IpcHandler::new("phase7-service").with_function("status", &[], "string", |_| {
                    Ok(String::from("ok"))
                }),
            )
            .map_err(|error| error.to_string())
    }

    fn on_tick(&mut self, _ctx: &mut ServiceContext<'_>, _dt_ms: f64) {
        // Keep ticking cheap and deterministic.
    }

    fn on_reload(&mut self, _ctx: &mut ServiceContext<'_>, generation: u64) {
        self.reloads.fetch_add(1, Ordering::SeqCst);
        self.log.lock().unwrap().push(format!("reload:{generation}"));
    }

    fn on_shutdown(&mut self, _ctx: &mut ServiceContext<'_>) {
        self.shutdowns.fetch_add(1, Ordering::SeqCst);
        self.log.lock().unwrap().push("shutdown".into());
    }
}

fn shell_source(version: u32, color: &str) -> String {
    format!(
        r##"
import QtQuick

Rectangle {{
    id: root
    width: 320
    height: 180
    color: "{color}"
    property int version: {version}
    property int ticks: 0
    property int ready: 0

    ListModel {{
        id: rows
        ListElement {{ name: "a" }}
        ListElement {{ name: "b" }}
    }}
    Repeater {{
        id: repeater
        model: rows
        Item {{ property string label: name }}
    }}
    Loader {{
        id: loader
        active: true
        sourceComponent: Component {{
            Item {{
                property int marker: 3
                Component.onCompleted: root.ready += 1
            }}
        }}
    }}
    ListView {{
        width: 120
        height: 60
        model: rows
        delegate: Component {{ Item {{ property string label: name }} }}
    }}
    Rectangle {{
        id: animated
        x: 0
        y: 20
        width: 10
        height: 10
        color: "#ff0000"
        NumberAnimation on x {{
            from: 0
            to: 100
            duration: 500
            loops: Animation.Infinite
        }}
    }}
    Phase7ServiceModel {{
        id: serviceModel
        value: 7
    }}
    Timer {{
        interval: 10
        repeat: true
        running: true
        onTriggered: root.ticks += 1
    }}
    function appendRow(name) {{ rows.append({{ name: name }}); }}
    function clearRows() {{ rows.clear(); }}
    function reloadLoader() {{ loader.reload(); }}
}}
"##
    )
}

fn counts(app: &KaniApp) -> (usize, usize, usize, usize, usize) {
    let engine = app.engine().expect("engine present");
    let timers = engine
        .object_ids()
        .into_iter()
        .filter(|id| engine.type_name(*id) == Some("Timer"))
        .count();
    (
        engine.object_ids().len(),
        engine.bindings().len(),
        engine.scope_count(),
        engine.pending_async_jobs(),
        timers,
    )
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
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if condition() {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn sdk_hot_reload_preserves_resources_and_recovers_from_bad_generations() {
    let _guard = proc_guard();
    let shell = TempShell::new("reload");
    shell.write_shell(&shell_source(1, "#102030"));
    let watcher = FakeWatcher::new();
    let trigger = watcher.clone();
    let service = ReloadService::new();
    let attaches = service.attaches.clone();
    let reloads = service.reloads.clone();
    let shutdowns = service.shutdowns.clone();
    let log = service.log.clone();

    let screens = vec![
        ScreenInfo::new("DP-1", 320, 180, 1.0).primary(),
        ScreenInfo::new("DP-2", 640, 360, 1.5),
    ];
    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_screens(screens)
        .with_watcher(watcher)
        .with_service(service)
        .with_ipc_handler(
            IpcHandler::new("phase7-builder").with_function("ping", &[], "string", |_| {
                Ok(String::from("pong"))
            }),
        )
        .build();

    let fds_before = count_fds();
    let threads_before = count_threads();
    app.start().unwrap();
    assert_eq!(app.state(), LifecycleState::Running);
    assert_eq!(app.generation(), 1);
    let engine = app.engine().unwrap();
    let root = engine.root().unwrap();
    assert_eq!(
        engine.get_property(root, "version").unwrap(),
        QmlValue::Number(1.0)
    );
    assert_eq!(engine.get_property(root, "ready").unwrap(), QmlValue::Number(1.0));

    let loaded = counts(&app);
    let ipc_handlers = app.ipc().targets().len();
    assert_eq!(ipc_handlers, 2, "builder + service handlers");
    assert_eq!(app.ipc().targets().len(), 2);
    assert_eq!(app.call_ipc("phase7-builder", "ping", &[]).unwrap(), "pong");
    assert_eq!(app.call_ipc("phase7-service", "status", &[]).unwrap(), "ok");

    let first_windows = app.window_snapshots();
    assert_eq!(first_windows.len(), 2);
    let window_ids: Vec<_> = first_windows.iter().map(|w| (w.window_id, w.surface_id)).collect();
    let created_before = app.session_stats().unwrap().surfaces_created;
    assert_eq!(created_before, 2);
    assert_eq!(attaches.load(Ordering::SeqCst), 1);
    assert_eq!(app.take_events().len() > 0, true);

    let mut expected_generation = 1u64;
    let mut expected_reloads = 0usize;
    for iteration in 2..=70u32 {
        // Every 5th generation is corrupt: the previous generation must stay
        // alive and the failed generation must not advance counters/resources.
        if iteration % 5 == 0 {
            shell.write_shell("import QtQuick\nRectangle { width: 10\n");
            let generation = app.generation();
            assert_eq!(generation, expected_generation);
            let version_before = {
                let engine = app.engine().unwrap();
                let root = engine.root().unwrap();
                engine.get_property(root, "version").unwrap()
            };
            let reloads_before = reloads.load(Ordering::SeqCst);
            trigger.trigger(shell.shell_qml());
            let report = app.step(10.0).unwrap();
            assert!(!report.reloaded, "corrupt generation {iteration}");
            assert_eq!(app.state(), LifecycleState::Running);
            assert_eq!(app.generation(), generation);
            assert!(app.last_reload_error().is_some());
            assert_eq!(reloads.load(Ordering::SeqCst), reloads_before);
            let engine = app.engine().unwrap();
            let root = engine.root().unwrap();
            assert_eq!(
                engine.get_property(root, "version").unwrap(),
                version_before,
                "corrupt reload dropped the previous document"
            );
            let events = app.take_events();
            assert!(events.iter().any(|event| matches!(
                event,
                KaniEvent::ReloadFailed { generation: failed, .. } if *failed == generation + 1
            )));
            assert!(!events.iter().any(|event| matches!(
                event,
                KaniEvent::Reloaded { generation: ok, .. } if *ok == generation + 1
            )));
            assert_eq!(app.ipc().targets().len(), 2);
            continue;
        }

        let color = format!("#{:02x}{:02x}{:02x}", iteration % 256, (iteration * 3) % 256, 0x40);
        shell.write_shell(&shell_source(iteration, &color));
        trigger.trigger(shell.shell_qml());
        let report = app.step(10.0).unwrap();
        assert!(report.reloaded, "generation {iteration}");
        expected_generation += 1;
        expected_reloads += 1;
        assert_eq!(app.generation(), expected_generation);
        assert_eq!(app.state(), LifecycleState::Running);
        assert!(app.last_reload_error().is_none());
        assert_eq!(report.frames.len(), 2);

        let engine = app.engine().unwrap();
        let root = engine.root().unwrap();
        assert_eq!(
            engine.get_property(root, "version").unwrap(),
            QmlValue::Number(iteration as f64)
        );
        assert_eq!(engine.get_property(root, "ready").unwrap(), QmlValue::Number(1.0));
        // Tick the new generation so its timer/animation state advances too.
        // (The watcher was consumed during the reload step; a pump keeps the
        // deterministic tick count stable.)
        let _ = app.pump().unwrap();
        assert_eq!(counts(&app).0, loaded.0, "iteration {iteration}: objects drifted");
        assert_eq!(counts(&app), loaded, "iteration {iteration}: counts drifted");

        assert_eq!(app.call_ipc("phase7-builder", "ping", &[]).unwrap(), "pong");
        assert_eq!(app.call_ipc("phase7-service", "status", &[]).unwrap(), "ok");
        assert_eq!(app.ipc().targets().len(), 2);
        let windows = app.window_snapshots();
        assert_eq!(windows.len(), 2);
        assert_eq!(
            windows.iter().map(|w| (w.window_id, w.surface_id)).collect::<Vec<_>>(),
            window_ids
        );
        let stats = app.session_stats().unwrap();
        assert_eq!(stats.surfaces_created, created_before);
        assert_eq!(stats.surfaces_destroyed, 0);
        let events = app.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            KaniEvent::Reloaded { generation, .. } if *generation == expected_generation
        )));
        assert_eq!(reloads.load(Ordering::SeqCst), expected_reloads);
    }

    assert_eq!(attaches.load(Ordering::SeqCst), 1);
    assert_eq!(shutdowns.load(Ordering::SeqCst), 0);
    assert!(log.lock().unwrap().iter().any(|entry| entry.starts_with("reload:")));
    assert!(count_threads() <= threads_before + 1, "threads leaked: {threads_before} -> {}", count_threads());
    assert!(count_fds() <= fds_before + 2, "FDs leaked: {fds_before} -> {}", count_fds());

    app.stop().unwrap();
    assert_eq!(app.state(), LifecycleState::Stopped);
    assert_eq!(shutdowns.load(Ordering::SeqCst), 1);
    assert!(app.document().is_none());
    drop(app);
    assert_eq!(shutdowns.load(Ordering::SeqCst), 1, "shutdown must be idempotent");
    assert!(wait_until(Duration::from_secs(2), || count_threads() <= threads_before));
    assert!(count_fds() <= fds_before + 2);
}

#[test]
fn sdk_failed_start_and_repeated_failed_reloads_report_diagnostics_without_panicking() {
    let _guard = proc_guard();
    let shell = TempShell::new("failures");
    shell.write_shell("import QtQuick\nRectangle { width: 10");
    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_diagnostic_hook(|_| {})
        .build();
    let error = app.load().expect_err("invalid QML must fail");
    assert!(matches!(error, kani_sdk::SdkError::Load(_)));
    assert_eq!(app.state(), LifecycleState::Failed);
    assert!(app.last_error().is_some());
    assert!(app.diagnostics().iter().any(|diag| {
        diag.source == DiagnosticSource::Qml && diag.severity == kani_sdk::SdkSeverity::Error
    }));
    assert!(app.start().is_err());
    // Recovery: fixing the file and calling load/start again works.
    shell.write_shell("import QtQuick\nRectangle { width: 20; height: 20; color: \"#223344\" }\n");
    app.load().expect("fixed shell loads");
    app.start().expect("fixed shell starts");
    assert_eq!(app.state(), LifecycleState::Running);
}

#[test]
fn sdk_missing_shell_and_empty_wayland_fail_cleanly() {
    let _guard = proc_guard();
    let shell = TempShell::new("missing");
    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_mode(kani_sdk::RunMode::Wayland)
        .with_wayland_display("")
        .build();
    // Missing shell fails at load before any Wayland attempt.
    assert!(app.load().is_err());
    assert_eq!(app.state(), LifecycleState::Failed);

    shell.write_shell("import QtQuick\nRectangle { width: 20; height: 20; color: \"#101010\" }\n");
    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_mode(kani_sdk::RunMode::Wayland)
        .with_wayland_display("")
        .build();
    let err = app.start().expect_err("Wayland mode without display must fail cleanly");
    assert!(matches!(err, kani_sdk::SdkError::NoWaylandDisplay));
    assert_eq!(app.state(), LifecycleState::Failed);
    assert!(app.session().is_none(), "failed start must not leak a session");
}
