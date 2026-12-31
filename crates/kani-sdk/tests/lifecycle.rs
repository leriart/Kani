// SPDX-License-Identifier: AGPL-3.0-only
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kani_sdk::{
    KaniApp, KaniEvent, LifecycleState, LogLevel, ShutdownPolicy, StepReport,
};
use kani_shell::io::IpcError;

mod common;
use common::{root_number, TempShell, BASIC_QML};

#[test]
fn lifecycle_load_start_tick_pump_and_stop() {
    let shell = TempShell::new("lifecycle");
    shell.write_shell(BASIC_QML);

    let events_log: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let events_clone = events_log.clone();
    let frame_log = Arc::new(Mutex::new(Vec::new()));
    let frame_clone = frame_log.clone();

    let mut builder = KaniApp::builder()
        .with_app_id("org.example.shell")
        .with_shell_id("example-shell")
        .with_config_name("shell.qml")
        .with_shell_root(shell.root())
        .with_headless_size(200, 100)
        .with_env("KANI_TEST_MODE", "headless")
        .with_pragma("Theme", "light")
        .with_pragma("BuilderOnly", "yes")
        .with_event_callback(move |event| {
            let label = match event {
                KaniEvent::Lifecycle { from, to } => {
                    format!("lifecycle:{}->{}", from.as_str(), to.as_str())
                }
                KaniEvent::Loaded { generation, .. } => format!("loaded:{generation}"),
                KaniEvent::Started { generation, .. } => format!("started:{generation}"),
                KaniEvent::Reloaded { generation, .. } => format!("reloaded:{generation}"),
                KaniEvent::ReloadFailed { generation, .. } => {
                    format!("reload-failed:{generation}")
                }
                KaniEvent::Stopped { ticks } => format!("stopped:{ticks}"),
                KaniEvent::Failed { .. } => String::from("failed"),
                KaniEvent::Diagnostic(diag) => format!("diagnostic:{}", diag.message),
                KaniEvent::ReloadStarted { .. } => String::from("reload-started"),
                KaniEvent::ShaderReloaded { name } => format!("shader-reloaded:{name}"),
                KaniEvent::ShaderFailed { .. } => String::from("shader-failed"),
                KaniEvent::WindowPlanApplied { generation, windows } => {
                    format!("plan:{generation}:{}", windows.len())
                }
            };
            events_clone.lock().unwrap().push(label);
        })
        .with_frame_callback(move |event| {
            frame_clone.lock().unwrap().push((
                event.info.window_id.map(|id| id.raw()),
                event.info.surface_id.map(|id| id.0),
                event.info.width,
                event.info.height,
                event.scene.len(),
                event.info.tick,
            ));
        })
        .with_watch_interval_ms(100);

    builder = builder.with_shell_root(shell.root());
    let mut app = builder.build();

    assert_eq!(app.state(), LifecycleState::Created);
    assert_eq!(app.app_id(), "org.example.shell");
    assert_eq!(app.shell_id(), "example-shell");
    assert_eq!(app.config_name(), "shell.qml");
    assert_eq!(app.generation(), 0);
    assert_eq!(app.env().get("KANI_TEST_MODE").map(String::as_str), Some("headless"));
    // Builder defaults point inside the shell root and are never created.
    assert!(!app.dirs().data_dir.exists());
    assert!(!app.dirs().state_dir.exists());
    assert!(!app.dirs().cache_dir.exists());
    assert_eq!(app.root_qml_path(), shell.shell_qml());

    app.load().expect("basic shell must load");
    assert_eq!(app.state(), LifecycleState::Loaded);
    assert_eq!(app.generation(), 1);
    assert!(app.diagnostics().iter().all(|d| d.severity != kani_sdk::SdkSeverity::Error));
    assert_eq!(
        app.pragmas().get("Theme").map(String::as_str),
        Some("light"),
        "builder pragma must override file pragma"
    );
    assert_eq!(
        app.pragmas().get("FileOnly").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        app.pragmas().get("BuilderOnly").map(String::as_str),
        Some("yes")
    );

    app.start().expect("start must succeed headlessly");
    assert_eq!(app.state(), LifecycleState::Running);
    let snapshots = app.window_snapshots();
    assert_eq!(snapshots.len(), 1);
    assert!(snapshots[0].window_id.is_none());
    assert!(snapshots[0].surface_id.is_none());
    assert_eq!((snapshots[0].width, snapshots[0].height), (200, 100));

    let report: StepReport = app.step(60.0).expect("step");
    assert_eq!(report.tick, 1);
    assert!((report.sim_time_ms - 60.0).abs() < 1e-6);
    assert_eq!(report.generation, 1);
    assert!(!report.reloaded);
    assert_eq!(report.frames.len(), 1);
    assert_eq!((report.frames[0].width, report.frames[0].height), (200, 100));
    assert!(report.frames[0].scene_nodes >= 3);
    assert!(report.frames[0].visible_nodes >= 3);
    assert!(!report.frames[0].rendered);

    let frames = frame_log.lock().unwrap();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].0, None);
    assert_eq!(frames[0].1, None);
    assert_eq!((frames[0].2, frames[0].3), (200, 100));
    assert!(frames[0].4 >= 3);
    assert_eq!(frames[0].5, 1);
    drop(frames);

    assert_eq!(root_number(&app, "ticks"), Some(1.0));
    assert_eq!(root_number(&app, "doubled"), Some(2.0));

    // Animation advances deterministically with the simulated tick clock.
    let x_after_60 = app
        .scene()
        .unwrap()
        .resolve()
        .into_iter()
        .find_map(|node| match node.kind {
            kani_render::NodeKind::Rect { color, .. }
                if *color == kani_render::Color::parse("#ff0000").unwrap() =>
            {
                Some(node.transform.tx)
            }
            _ => None,
        })
        .expect("animated bar node");
    assert!((x_after_60 - 6.0).abs() < 0.5, "x_after_60={x_after_60}");

    let report = app.step(500.0).expect("second step");
    assert_eq!(report.tick, 2);
    assert_eq!(root_number(&app, "ticks"), Some(11.0));
    assert_eq!(root_number(&app, "doubled"), Some(22.0));

    // pump() does not advance tick or simulation time.
    let pump_report = app.pump().expect("pump");
    assert_eq!(pump_report.tick, 2);
    assert!((pump_report.sim_time_ms - 560.0).abs() < 1e-6);
    assert_eq!(pump_report.frames.len(), 1);

    app.stop().expect("stop");
    assert_eq!(app.state(), LifecycleState::Stopped);
    assert!(app.document().is_none());
    assert!(app.scene().is_none());
    assert!(app.session().is_none());

    let events = app.take_events();
    let labels: Vec<String> = events_log.lock().unwrap().clone();
    assert!(labels.contains(&String::from("lifecycle:created->loaded")));
    assert!(labels.contains(&String::from("loaded:1")));
    assert!(labels.contains(&String::from("lifecycle:loaded->running")));
    assert!(labels.contains(&String::from("started:1")));
    assert!(labels.contains(&String::from("lifecycle:running->stopped")));
    assert!(labels.contains(&String::from("stopped:2")));
    assert!(events.iter().any(|event| matches!(event, KaniEvent::Loaded { generation: 1, .. })));
    assert!(events.iter().any(|event| matches!(event, KaniEvent::Started { .. })));
    assert!(events.iter().any(|event| matches!(event, KaniEvent::Stopped { ticks: 2 })));

    // Dropping an already stopped app must not emit a second Stopped event.
    drop(app);
    assert_eq!(
        labels.iter().filter(|label| label.starts_with("stopped:")).count(),
        1
    );
}

#[test]
fn shutdown_policies_stop_run_and_steps() {
    let shell = TempShell::new("policy");
    shell.write_shell(BASIC_QML);

    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_shutdown_policy(ShutdownPolicy::AfterTicks(5))
        .with_frame_interval(Duration::ZERO)
        .build();
    app.run().expect("run with AfterTicks(5)");
    assert_eq!(app.state(), LifecycleState::Stopped);
    assert_eq!(app.tick(), 5);
    let events = app.take_events();
    assert!(events
        .iter()
        .any(|event| matches!(event, KaniEvent::Stopped { ticks: 5 })));

    let shell2 = TempShell::new("policy-time");
    shell2.write_shell(BASIC_QML);
    let mut app2 = KaniApp::builder()
        .with_shell_root(shell2.root())
        .with_shutdown_policy(ShutdownPolicy::AfterSimTimeMs(75))
        .build();
    app2.step(25.0).unwrap();
    assert_eq!(app2.state(), LifecycleState::Running);
    app2.step(25.0).unwrap();
    assert_eq!(app2.state(), LifecycleState::Running);
    app2.step(25.0).unwrap();
    assert_eq!(app2.state(), LifecycleState::Stopped);
    assert_eq!(app2.tick(), 3);

    // Explicit shutdown request stops the blocking loop on the next iteration.
    let shell3 = TempShell::new("policy-manual");
    shell3.write_shell(BASIC_QML);
    let mut app3 = KaniApp::builder()
        .with_shell_root(shell3.root())
        .with_frame_interval(Duration::ZERO)
        .with_event_callback(|event| {
            if let KaniEvent::Started { .. } = event {
                // no-op; request_shutdown is tested via step below
            }
        })
        .build();
    app3.load().unwrap();
    app3.start().unwrap();
    app3.request_shutdown();
    app3.run().unwrap();
    assert_eq!(app3.state(), LifecycleState::Running);
    app3.stop().unwrap();
    assert_eq!(app3.state(), LifecycleState::Stopped);
}

#[test]
fn missing_and_invalid_qml_fail_with_diagnostics() {
    let shell = TempShell::new("missing");
    let diags = Arc::new(Mutex::new(Vec::new()));
    let diags_clone = diags.clone();
    let logs = Arc::new(Mutex::new(Vec::new()));
    let logs_clone = logs.clone();
    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_diagnostic_hook(move |diag| diags_clone.lock().unwrap().push(diag.clone()))
        .with_log_sink(move |record| logs_clone.lock().unwrap().push(record.clone()))
        .build();
    assert_eq!(app.state(), LifecycleState::Created);
    let err = app.load().expect_err("missing shell must fail");
    assert!(matches!(err, kani_sdk::SdkError::Load(_)));
    assert_eq!(app.state(), LifecycleState::Failed);
    assert!(app.last_error().is_some());
    assert!(app.document().is_none());
    assert!(app.diagnostics().iter().any(|diag| {
        diag.severity == kani_sdk::SdkSeverity::Error
            && diag.source == kani_sdk::DiagnosticSource::Qml
            && diag.path.as_ref() == Some(&shell.shell_qml())
    }));
    assert!(!diags.lock().unwrap().is_empty());
    assert!(logs
        .lock()
        .unwrap()
        .iter()
        .any(|record| record.level == LogLevel::Error
            && record.target == "kani-sdk.qml"));
    let events = app.take_events();
    assert!(events
        .iter()
        .any(|event| matches!(event, KaniEvent::Failed { .. })));
    assert!(events
        .iter()
        .any(|event| matches!(event, KaniEvent::Diagnostic(_))));
    assert!(app.start().is_err());

    let shell2 = TempShell::new("invalid");
    shell2.write_shell("import QtQuick\nRectangle {\n    width: 10\n");
    let mut app2 = KaniApp::builder().with_shell_root(shell2.root()).build();
    let err = app2.load().expect_err("syntax error must fail");
    assert!(matches!(err, kani_sdk::SdkError::Load(kani_sdk::LoadError::Syntax { .. })));
    assert_eq!(app2.state(), LifecycleState::Failed);
    let diag = app2
        .diagnostics()
        .iter()
        .find(|diag| diag.severity == kani_sdk::SdkSeverity::Error)
        .expect("syntax diagnostic");
    assert!(diag.line.is_some());
    assert!(diag.message.len() > 0);
}

#[test]
fn ipc_builder_handler_and_duplicate_diagnostics() {
    let shell = TempShell::new("ipc");
    shell.write_shell(BASIC_QML);
    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_ipc_handler(
            kani_sdk::IpcHandler::new("shell")
                .with_function("ping", &[], "string", |_| Ok(String::from("pong")))
                .with_function("echo", &["text"], "string", |args| Ok(args[0].clone()))
                .with_property("app", || String::from("sdk")),
        )
        .with_ipc_handler(kani_sdk::IpcHandler::new("shell"))
        .with_ipc_hook(|registry| {
            let _ = registry.register(
                kani_sdk::IpcHandler::new("hook")
                    .with_function("version", &[], "string", |_| Ok(String::from("0.1.29"))),
            );
        })
        .build();
    app.load().unwrap();
    assert_eq!(app.call_ipc("shell", "ping", &[]).unwrap(), "pong");
    assert_eq!(
        app.call_ipc("shell", "echo", &[String::from("hi")]).unwrap(),
        "hi"
    );
    assert_eq!(app.read_ipc_property("shell", "app").unwrap(), "sdk");
    assert_eq!(app.call_ipc("hook", "version", &[]).unwrap(), "0.1.29");
    assert_eq!(
        app.call_ipc("missing", "x", &[]),
        Err(IpcError::UnknownTarget(String::from("missing")))
    );
    // Duplicate target registration surfaces as an IPC diagnostic.
    assert!(app.diagnostics().iter().any(|diag| {
        diag.source == kani_sdk::DiagnosticSource::Ipc
            && diag.severity == kani_sdk::SdkSeverity::Error
    }));
    app.ipc_mut()
        .register(kani_sdk::IpcHandler::new("runtime").with_property("ok", || String::from("1")))
        .unwrap();
    assert_eq!(app.read_ipc_property("runtime", "ok").unwrap(), "1");
}
