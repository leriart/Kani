// SPDX-License-Identifier: AGPL-3.0-only
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use kani_sdk::{
    FakeWatcher, KaniApp, KaniEvent, LifecycleState, NativeService, Scene, ServiceContext,
};

mod common;
use common::{root_number, versioned_qml, TempShell, BASIC_QML};

struct DropService {
    log: Arc<Mutex<Vec<String>>>,
    alive: Arc<AtomicUsize>,
}

impl DropService {
    fn new(log: Arc<Mutex<Vec<String>>>, alive: Arc<AtomicUsize>) -> Self {
        alive.fetch_add(1, Ordering::SeqCst);
        Self { log, alive }
    }
}

impl Drop for DropService {
    fn drop(&mut self) {
        self.alive.fetch_sub(1, Ordering::SeqCst);
    }
}

impl NativeService for DropService {
    fn name(&self) -> &str {
        "drop-service"
    }

    fn attach(&mut self, _ctx: &mut ServiceContext<'_>) -> Result<(), String> {
        self.log.lock().unwrap().push(String::from("attach"));
        Ok(())
    }

    fn on_shutdown(&mut self, _ctx: &mut ServiceContext<'_>) {
        self.log.lock().unwrap().push(String::from("shutdown"));
    }
}

#[test]
fn multiple_concurrent_apps_are_isolated_and_drop_cleanly() {
    let shell_a = TempShell::new("concurrent-a");
    shell_a.write_shell(BASIC_QML);
    let shell_b = TempShell::new("concurrent-b");
    shell_b.write_shell(BASIC_QML);

    let alive_a = Arc::new(AtomicUsize::new(0));
    let alive_b = Arc::new(AtomicUsize::new(0));
    let log_a = Arc::new(Mutex::new(Vec::new()));
    let log_b = Arc::new(Mutex::new(Vec::new()));

    let mut app_a = KaniApp::builder()
        .with_shell_root(shell_a.root())
        .with_headless_size(100, 50)
        .with_env("APP", "a")
        .with_service(DropService::new(log_a.clone(), alive_a.clone()))
        .build();
    let mut app_b = KaniApp::builder()
        .with_shell_root(shell_b.root())
        .with_headless_size(200, 100)
        .with_env("APP", "b")
        .with_pragma("Theme", "custom")
        .with_service(DropService::new(log_b.clone(), alive_b.clone()))
        .build();

    app_a.start().unwrap();
    app_b.start().unwrap();
    assert_eq!(app_a.env().get("APP").map(String::as_str), Some("a"));
    assert_eq!(app_b.env().get("APP").map(String::as_str), Some("b"));
    assert_eq!(app_a.pragmas().get("Theme").map(String::as_str), Some("dark"));
    assert_eq!(app_b.pragmas().get("Theme").map(String::as_str), Some("custom"));

    app_a.step(60.0).unwrap();
    assert_eq!(root_number(&app_a, "ticks"), Some(1.0));
    assert_eq!(root_number(&app_b, "ticks"), Some(0.0));

    app_b.step(120.0).unwrap();
    assert_eq!(root_number(&app_b, "ticks"), Some(2.0));
    assert_eq!(root_number(&app_a, "ticks"), Some(1.0));
    assert_eq!(app_a.tick(), 1);
    assert_eq!(app_b.tick(), 1);
    assert_eq!(app_a.window_snapshots()[0].width, 100);
    assert_eq!(app_b.window_snapshots()[0].width, 200);

    app_a.stop().unwrap();
    assert_eq!(app_a.state(), LifecycleState::Stopped);
    assert_eq!(app_b.state(), LifecycleState::Running);
    app_b.step(60.0).unwrap();
    assert_eq!(root_number(&app_b, "ticks"), Some(3.0));

    assert_eq!(alive_a.load(Ordering::SeqCst), 1);
    assert_eq!(alive_b.load(Ordering::SeqCst), 1);
    drop(app_a);
    assert_eq!(alive_a.load(Ordering::SeqCst), 0);
    assert_eq!(alive_b.load(Ordering::SeqCst), 1);
    drop(app_b);
    assert_eq!(alive_b.load(Ordering::SeqCst), 0);
    assert_eq!(
        log_a.lock().unwrap().iter().filter(|entry| entry.as_str() == "shutdown").count(),
        1
    );
    assert_eq!(
        log_b.lock().unwrap().iter().filter(|entry| entry.as_str() == "shutdown").count(),
        1
    );
}

#[test]
fn dropping_a_running_app_shuts_down_resources_and_emits_stopped() {
    let shell = TempShell::new("drop");
    shell.write_shell(&versioned_qml(1, "#101010"));
    let alive = Arc::new(AtomicUsize::new(0));
    let log = Arc::new(Mutex::new(Vec::new()));
    let events = Arc::new(Mutex::new(Vec::new()));
    let events_clone = events.clone();
    let mut app = Some(
        KaniApp::builder()
            .with_shell_root(shell.root())
            .with_screen(kani_sdk::ScreenInfo::new("TEST-1", 64, 64, 1.0))
            .with_service(DropService::new(log.clone(), alive.clone()))
            .with_event_callback(move |event| events_clone.lock().unwrap().push(event.clone()))
            .build(),
    );
    {
        let app = app.as_mut().unwrap();
        app.start().unwrap();
        app.step(16.0).unwrap();
        let stats = app.session_stats().unwrap();
        assert!(stats.surfaces_created >= 1);
    }
    drop(app.take());
    assert_eq!(alive.load(Ordering::SeqCst), 0);
    assert_eq!(
        log.lock()
            .unwrap()
            .iter()
            .filter(|entry| entry.as_str() == "shutdown")
            .count(),
        1
    );
    let events = events.lock().unwrap().clone();
    assert!(events
        .iter()
        .any(|event| matches!(event, KaniEvent::Stopped { .. })));
    let transitioned_to_stopped = events.iter().any(|event| {
        matches!(
            event,
            KaniEvent::Lifecycle {
                to: LifecycleState::Stopped,
                ..
            }
        )
    });
    assert!(transitioned_to_stopped);
}

#[test]
fn injected_watcher_triggers_reload_without_clock_or_filesystem_change() {
    let shell = TempShell::new("fake-watcher");
    shell.write_shell(&versioned_qml(1, "#111111"));
    let watcher = FakeWatcher::new();
    let handle = watcher.clone();
    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_watcher(watcher)
        .build();
    app.start().unwrap();
    assert_eq!(app.generation(), 1);
    // A clone of the test watcher can inject events while the app owns it.
    handle.trigger(shell.shell_qml());
    let report = app.step(0.0).unwrap();
    assert!(report.reloaded);
    assert_eq!(app.generation(), 2);
    let events = app.take_events();
    assert!(events.iter().any(|event| matches!(
        event,
        KaniEvent::Reloaded { generation: 2, .. }
    )));
}

#[test]
fn optional_offscreen_gpu_render_skips_cleanly_without_adapter() {
    let shell = TempShell::new("gpu");
    shell.write_shell(&versioned_qml(1, "#103050"));
    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_headless_size(64, 64)
        .with_gpu_preview(64, 64)
        .build();
    app.start().unwrap();
    let report = app.step(0.0).unwrap();
    if app.gpu_stats().is_some() {
        assert_eq!(report.frames.len(), 1);
        assert!(report.frames[0].rendered);
        assert!(report.frames[0].stats.is_some());
    } else {
        // Clean skip path: preview disabled with a warning diagnostic.
        assert!(app.diagnostics().iter().any(|diag| {
            diag.source == kani_sdk::DiagnosticSource::Render
                && diag.severity == kani_sdk::SdkSeverity::Warning
        }));
    }

    match app.render_offscreen_rgba(64, 64) {
        Ok(pixels) => {
            assert_eq!(pixels.len(), 64 * 64 * 4);
            assert!(pixels.iter().any(|byte| *byte != 0));
        }
        Err(kani_sdk::SdkError::Render(kani_sdk::RenderError::NoAdapter(message))) => {
            eprintln!("skipping GPU render assertion: no adapter ({message})");
        }
        Err(other) => panic!("unexpected offscreen render error: {other}"),
    }
}

#[test]
fn scene_provider_and_frame_scene_are_available_after_load() {
    let shell = TempShell::new("scene");
    shell.write_shell(BASIC_QML);
    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_scene_hook(|_ctx| {
            let mut scene = Scene::new();
            scene.push_group(None);
            Some(scene)
        })
        .build();
    app.load().unwrap();
    let frames = std::sync::Arc::new(Mutex::new(0usize));
    let frames_clone = frames.clone();
    let _ = frames_clone;
    let report = app.step(0.0).unwrap();
    assert_eq!(report.frames.len(), 1);
    assert_eq!(report.frames[0].scene_nodes, 1);
}
