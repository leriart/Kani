// SPDX-License-Identifier: AGPL-3.0-only
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use kani_sdk::{
    DiagnosticSource, KaniApp, KaniEvent, LifecycleState, PlanContext, RunMode, ScreenInfo,
    SessionPlan, WindowConfig, WindowRole, WindowSnapshot,
};

mod common;
use common::{versioned_qml, TempShell};

#[test]
fn screens_window_plan_frames_and_reload_reconciliation() {
    let shell = TempShell::new("plan");
    shell.write_shell(versioned_qml(1, "#202020"));

    let screens = vec![
        ScreenInfo::new("DP-1", 800, 600, 1.0).primary(),
        ScreenInfo::new("DP-2", 1600, 900, 1.5),
    ];
    let frame_log = Arc::new(Mutex::new(Vec::new()));
    let frame_clone = frame_log.clone();

    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_screens(screens.clone())
        .with_plan_hook(|ctx: &PlanContext<'_>| {
            let mut plan = SessionPlan::new();
            for screen in ctx.screens {
                plan.push(
                    WindowConfig::for_role(WindowRole::Bar)
                        .with_screen(&screen.name)
                        .with_instance("bar")
                        .with_namespace("panel")
                        .with_size(screen.width, 30)
                        .with_visible(true),
                );
                if ctx.generation == 2 {
                    plan.push(
                        WindowConfig::for_role(WindowRole::Dock)
                            .with_screen(&screen.name)
                            .with_instance("dock")
                            .with_namespace("dock")
                            .with_size(screen.width, 48)
                            .with_visible(true),
                    );
                }
            }
            plan
        })
        .with_frame_callback(move |event| {
            frame_clone.lock().unwrap().push((
                event.info.window_id.map(|id| id.raw()),
                event.info.surface_id.map(|id| id.0),
                event.info.key.as_ref().map(|key| key.instance.clone()),
                event.info.width,
                event.info.height,
                event.info.scale,
                event.scene.len() > 0,
            ));
        })
        .build();

    app.load().unwrap();
    app.start().unwrap();
    assert_eq!(app.state(), LifecycleState::Running);
    assert_eq!(app.screens().len(), 2);

    let snapshots = app.window_snapshots();
    assert_eq!(snapshots.len(), 2);
    for snapshot in &snapshots {
        assert!(snapshot.window_id.is_some());
        assert!(snapshot.surface_id.is_some());
        assert_eq!(snapshot.key.as_ref().unwrap().role, WindowRole::Bar);
        assert!(snapshot.visible);
    }
    let dp1 = snapshots
        .iter()
        .find(|snapshot| snapshot.key.as_ref().unwrap().screen.as_deref() == Some("DP-1"))
        .unwrap();
    let dp2 = snapshots
        .iter()
        .find(|snapshot| snapshot.key.as_ref().unwrap().screen.as_deref() == Some("DP-2"))
        .unwrap();
    assert_eq!((dp1.width, dp1.height), (800, 30));
    assert!((dp1.scale - 1.0).abs() < 1e-6);
    assert_eq!((dp2.width, dp2.height), (1600, 30));
    assert!((dp2.scale - 1.5).abs() < 1e-6);

    let bar_ids: BTreeMap<String, (u64, u64)> = snapshots
        .iter()
        .map(|snapshot| {
            (
                snapshot.key.as_ref().unwrap().screen.clone().unwrap(),
                (
                    snapshot.window_id.unwrap().raw(),
                    snapshot.surface_id.unwrap().0,
                ),
            )
        })
        .collect();

    let report = app.step(16.0).unwrap();
    assert_eq!(report.frames.len(), 2);
    let frames = frame_log.lock().unwrap().clone();
    assert_eq!(frames.len(), 2);
    for (window_id, surface_id, instance, width, height, scale, has_scene) in &frames {
        assert!(window_id.is_some());
        assert!(surface_id.is_some());
        assert_eq!(instance.as_deref(), Some("bar"));
        assert!(*width >= 800);
        assert_eq!(*height, 30);
        assert!(*scale >= 1.0);
        assert!(*has_scene);
    }

    // Generation 2 adds a dock per screen; existing bar windows keep ids and surfaces.
    app.reload().expect("reload gen 2");
    assert_eq!(app.generation(), 2);
    let snapshots = app.window_snapshots();
    assert_eq!(snapshots.len(), 4);
    for snapshot in &snapshots {
        if snapshot.key.as_ref().unwrap().role == WindowRole::Bar {
            let screen = snapshot.key.as_ref().unwrap().screen.clone().unwrap();
            assert_eq!(
                bar_ids.get(&screen).copied(),
                Some((
                    snapshot.window_id.unwrap().raw(),
                    snapshot.surface_id.unwrap().0
                ))
            );
        } else {
            assert_eq!(snapshot.key.as_ref().unwrap().role, WindowRole::Dock);
            assert_eq!(snapshot.height, 48);
        }
    }
    let stats = app.session_stats().unwrap();
    assert_eq!(stats.surfaces_created, 4);
    assert_eq!(stats.surfaces_destroyed, 0);
    let report = app.step(16.0).unwrap();
    assert_eq!(report.frames.len(), 4);

    // Generation 3 removes the docks again, closing their surfaces without leaks.
    app.reload().expect("reload gen 3");
    assert_eq!(app.generation(), 3);
    let snapshots = app.window_snapshots();
    assert_eq!(snapshots.len(), 2);
    assert!(snapshots.iter().all(|snapshot| {
        snapshot.key.as_ref().unwrap().role == WindowRole::Bar
    }));
    let stats = app.session_stats().unwrap();
    assert_eq!(stats.surfaces_created, 4);
    assert_eq!(stats.surfaces_destroyed, 2);
    let live = app.session().unwrap().windows().count() as u64;
    assert_eq!(stats.surfaces_created, stats.surfaces_destroyed + live);
    let report = app.step(16.0).unwrap();
    assert_eq!(report.frames.len(), 2);

    let events = app.take_events();
    let plan_events: Vec<u64> = events
        .iter()
        .filter_map(|event| match event {
            KaniEvent::WindowPlanApplied { generation, windows } => {
                assert!(!windows.is_empty());
                Some(*generation)
            }
            _ => None,
        })
        .collect();
    assert!(plan_events.contains(&1));
    assert!(plan_events.contains(&2));
    assert!(plan_events.contains(&3));
    assert!(events
        .iter()
        .any(|event| matches!(event, KaniEvent::Reloaded { generation: 2, .. })));
    assert!(events
        .iter()
        .any(|event| matches!(event, KaniEvent::Reloaded { generation: 3, .. })));

    app.stop().unwrap();
    assert_eq!(app.state(), LifecycleState::Stopped);
    assert!(app.window_snapshots().is_empty());
}

#[test]
fn default_plan_creates_one_window_per_screen_and_handles_hidden_windows() {
    let shell = TempShell::new("default-plan");
    shell.write_shell(versioned_qml(1, "#101010"));
    let screens = vec![
        ScreenInfo::new("HDMI-A-1", 640, 480, 1.0).primary(),
        ScreenInfo::new("HDMI-A-2", 1280, 720, 1.25),
    ];
    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_screens(screens)
        .build();
    app.load().unwrap();
    app.start().unwrap();
    let snapshots: Vec<WindowSnapshot> = app.window_snapshots();
    assert_eq!(snapshots.len(), 2);
    assert!(snapshots
        .iter()
        .all(|snapshot| snapshot.key.as_ref().unwrap().role == WindowRole::Utility));
    assert_eq!(snapshots[0].width, 640);
    assert_eq!(snapshots[1].width, 1280);
    assert!((snapshots[1].scale - 1.25).abs() < 1e-6);
    let report = app.step(0.0).unwrap();
    assert_eq!(report.frames.len(), 2);
}

#[test]
fn wayland_mode_requires_display_and_never_connects_in_tests() {
    assert!(KaniApp::wayland_support_compiled());
    let shell = TempShell::new("wayland");
    shell.write_shell(versioned_qml(1, "#101010"));
    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_mode(RunMode::Wayland)
        .with_wayland_display("")
        .build();
    app.load().expect("load is headless even in Wayland mode");
    assert_eq!(app.state(), LifecycleState::Loaded);
    let err = app.start().expect_err("no display must fail before connecting");
    assert!(matches!(err, kani_sdk::SdkError::NoWaylandDisplay));
    assert_eq!(app.state(), LifecycleState::Failed);
    assert!(!app.wayland_connected());
    assert!(app.diagnostics().iter().any(|diag| {
        diag.source == DiagnosticSource::Host
            && diag.severity == kani_sdk::SdkSeverity::Error
            && diag.message.contains("Wayland")
    }));
    let events = app.take_events();
    assert!(events
        .iter()
        .any(|event| matches!(event, KaniEvent::Failed { .. })));
}
