// SPDX-License-Identifier: AGPL-3.0-only
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use kani_sdk::{
    DiagnosticSource, FakeClock, KaniApp, KaniEvent, LifecycleState, ReloadStateHook,
    USER_SHADER_TEMPLATE,
};

mod common;
use common::{root_number, versioned_qml, TempShell};

struct RecordingStateHook {
    captures: Arc<AtomicUsize>,
    restores: Arc<AtomicUsize>,
    snapshots: Arc<Mutex<Vec<String>>>,
}

impl RecordingStateHook {
    fn new(
        captures: Arc<AtomicUsize>,
        restores: Arc<AtomicUsize>,
        snapshots: Arc<Mutex<Vec<String>>>,
    ) -> Self {
        Self {
            captures,
            restores,
            snapshots,
        }
    }
}

impl ReloadStateHook for RecordingStateHook {
    fn capture(&mut self, state: &BTreeMap<String, String>) -> String {
        self.captures.fetch_add(1, Ordering::SeqCst);
        let snapshot = format!(
            "snap:{}",
            state.get("theme").map(String::as_str).unwrap_or("none")
        );
        self.snapshots.lock().unwrap().push(snapshot.clone());
        snapshot
    }

    fn restore(&mut self, state: &mut BTreeMap<String, String>, snapshot: &str) {
        self.restores.fetch_add(1, Ordering::SeqCst);
        state.insert(String::from("hook_restored"), snapshot.to_string());
    }
}

#[test]
fn watcher_reload_with_fake_clock_preserves_state_and_handles_failures() {
    let shell = TempShell::new("reload");
    shell.write_shell(&versioned_qml(1, "#112233"));

    let clock = FakeClock::new(0);
    let captures = Arc::new(AtomicUsize::new(0));
    let restores = Arc::new(AtomicUsize::new(0));
    let snapshots = Arc::new(Mutex::new(Vec::new()));

    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_clock(clock.clone())
        .with_watch_interval_ms(100)
        .with_state_hook(Box::new(RecordingStateHook::new(
            captures.clone(),
            restores.clone(),
            snapshots.clone(),
        )))
        .build();
    app.persistent_state_mut()
        .insert(String::from("theme"), String::from("dark"));

    app.start().unwrap();
    assert_eq!(app.generation(), 1);
    assert_eq!(root_number(&app, "version"), Some(1.0));

    // Establish watcher baseline at t=0.
    app.step(10.0).unwrap();
    assert_eq!(app.generation(), 1);

    // Edit the shell file; before the poll interval nothing happens.
    shell.write_shell(&versioned_qml(2, "#445566"));
    clock.advance(50);
    let report = app.step(10.0).unwrap();
    assert!(!report.reloaded);
    assert_eq!(app.generation(), 1);
    assert_eq!(root_number(&app, "version"), Some(1.0));

    // Crossing the poll interval triggers generation 2.
    clock.advance(50);
    let report = app.step(10.0).unwrap();
    assert!(report.reloaded);
    assert_eq!(report.generation, 2);
    assert_eq!(app.generation(), 2);
    assert_eq!(app.state(), LifecycleState::Running);
    assert_eq!(root_number(&app, "version"), Some(2.0));
    assert_eq!(
        app.persistent_state().get("theme").map(String::as_str),
        Some("dark")
    );
    assert_eq!(
        app.persistent_state().get("hook_restored").map(String::as_str),
        Some("snap:dark")
    );
    assert_eq!(captures.load(Ordering::SeqCst), 1);
    assert_eq!(restores.load(Ordering::SeqCst), 1);
    assert_eq!(snapshots.lock().unwrap().as_slice(), ["snap:dark"]);
    let root_color = app
        .scene()
        .unwrap()
        .resolve()
        .into_iter()
        .find_map(|node| match node.kind {
            kani_render::NodeKind::Rect { color, .. } => Some(color),
            _ => None,
        })
        .unwrap();
    assert_eq!(*root_color, kani_render::Color::parse("#445566").unwrap());

    let events = app.take_events();
    assert!(events.iter().any(|event| matches!(
        event,
        KaniEvent::ReloadStarted { generation: 2, .. }
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        KaniEvent::Reloaded { generation: 2, .. }
    )));

    // Broken edit: reload fails, old generation/document stays alive.
    shell.write_shell("import QtQuick\nRectangle { width: 10\n");
    clock.advance(100);
    let report = app.step(10.0).unwrap();
    assert!(!report.reloaded);
    assert_eq!(app.generation(), 2);
    assert_eq!(app.state(), LifecycleState::Running);
    assert_eq!(root_number(&app, "version"), Some(2.0));
    assert!(app.last_reload_error().is_some());
    assert_eq!(captures.load(Ordering::SeqCst), 2);
    assert_eq!(restores.load(Ordering::SeqCst), 2);
    assert!(app.diagnostics().iter().any(|diag| {
        diag.source == DiagnosticSource::Qml && diag.severity == kani_sdk::SdkSeverity::Error
    }));
    let events = app.take_events();
    assert!(events.iter().any(|event| matches!(
        event,
        KaniEvent::ReloadFailed { generation: 3, .. }
    )));
    assert!(!events
        .iter()
        .any(|event| matches!(event, KaniEvent::Reloaded { generation: 3, .. })));

    // Fix the file: generation 3 succeeds.
    shell.write_shell(&versioned_qml(3, "#778899"));
    clock.advance(100);
    let report = app.step(10.0).unwrap();
    assert!(report.reloaded);
    assert_eq!(app.generation(), 3);
    assert_eq!(root_number(&app, "version"), Some(3.0));
    assert!(app.last_reload_error().is_none());
    assert_eq!(captures.load(Ordering::SeqCst), 3);
    assert_eq!(restores.load(Ordering::SeqCst), 3);

    // Manual reload ignores the clock and compiles the latest file.
    shell.write_shell(&versioned_qml(4, "#aabbcc"));
    assert!(app.reload().unwrap());
    assert_eq!(app.generation(), 4);
    assert_eq!(root_number(&app, "version"), Some(4.0));
    assert_eq!(app.state(), LifecycleState::Running);
}

#[test]
fn rapid_reload_generations_do_not_leak_surfaces_or_services() {
    let shell = TempShell::new("reload-loop");
    shell.write_shell(&versioned_qml(0, "#010101"));
    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_headless_size(100, 50)
        .with_plan_hook(|_| {
            let mut plan = kani_sdk::SessionPlan::new();
            plan.push(
                kani_sdk::WindowConfig::for_role(kani_sdk::WindowRole::Utility)
                    .with_instance("main")
                    .with_size(100, 50),
            );
            plan
        })
        .build();
    app.start().unwrap();
    let first = app.window_snapshots();
    assert_eq!(first.len(), 1);
    let first_id = first[0].window_id;
    let first_surface = first[0].surface_id;
    assert!(first_id.is_some());
    assert!(first_surface.is_some());

    for version in 1..=25 {
        shell.write_shell(&versioned_qml(version, "#203040"));
        assert!(app.reload().unwrap());
        assert_eq!(app.generation(), version as u64 + 1);
        let snapshots = app.window_snapshots();
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].window_id, first_id);
        assert_eq!(snapshots[0].surface_id, first_surface);
        app.step(5.0).unwrap();
    }
    let stats = app.session_stats().unwrap();
    assert_eq!(stats.surfaces_created, 1);
    assert_eq!(stats.surfaces_destroyed, 0);
    app.stop().unwrap();
    assert_eq!(app.state(), LifecycleState::Stopped);
    assert!(app.session().is_none());
}

#[test]
fn shader_hot_reload_emits_events_and_keeps_last_valid_source() {
    let shell = TempShell::new("shader");
    shell.write_shell(&versioned_qml(1, "#101010"));
    let shader_path = shell.write("pulse.wgsl", USER_SHADER_TEMPLATE);
    let clock = FakeClock::new(0);
    let hook_calls = Arc::new(AtomicUsize::new(0));
    let hook_clone = hook_calls.clone();

    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_clock(clock.clone())
        .with_watch_interval_ms(50)
        .with_shader_file("pulse", &shader_path)
        .with_shader_hook(move |_registry, changed| {
            assert!(!changed.is_empty());
            hook_clone.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .build();
    app.start().unwrap();
    assert!(app.shaders().entry("pulse").unwrap().validated.is_some());
    app.step(10.0).unwrap();

    let updated = format!("{}\n// reloaded", USER_SHADER_TEMPLATE);
    std::fs::write(&shader_path, &updated).unwrap();
    clock.advance(60);
    let report = app.step(10.0).unwrap();
    assert!(!report.reloaded, "shader-only change must not reload QML");
    assert_eq!(app.generation(), 1);
    assert_eq!(hook_calls.load(Ordering::SeqCst), 1);
    assert_eq!(app.shaders().source("pulse").unwrap(), updated);
    let events = app.take_events();
    assert!(events
        .iter()
        .any(|event| matches!(event, KaniEvent::ShaderReloaded { name } if name == "pulse")));

    // Invalid shader keeps the previous valid source and reports ShaderFailed.
    std::fs::write(&shader_path, "this is not wgsl").unwrap();
    clock.advance(60);
    let report = app.step(10.0).unwrap();
    assert!(!report.reloaded);
    assert_eq!(app.shaders().source("pulse").unwrap(), updated);
    let events = app.take_events();
    assert!(events
        .iter()
        .any(|event| matches!(event, KaniEvent::ShaderFailed { path: Some(path), .. } if path == &shader_path)));
    assert!(app.diagnostics().iter().any(|diag| {
        diag.source == DiagnosticSource::Shader
            && diag.severity == kani_sdk::SdkSeverity::Error
    }));
}
