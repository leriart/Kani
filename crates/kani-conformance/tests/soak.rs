use kani_conformance::soak::{
    CONTAINER_SOURCE, RUNTIME_SOURCE, SMALL_ENGINE_SOURCE, SoakConfig, engine_counts,
    parse_vm_hwm_kb, parse_vm_rss_kb, read_self_rss_kb, rss_growth_allowance_kb, run_soak,
};
use kani_conformance::CheckStatus;
use kani_runtime::{Runtime, RuntimeConfig, Screen};
use kani_session::{KabutoConfig, ScreenInfo, Session, WindowRole, kabuto_plan};
use qml_runtime::{Engine, QmlValue};
use kani_wm::{
    FocusState, ProviderEvent, ProviderSnapshot, Screen as WmScreen, StaticProvider, Toplevel,
    WindowManagerService, Windowset, WindowsetProjection,
};

#[test]
fn soak_quick_suite_passes_and_reports_bounded_counts() {
    let config = SoakConfig::quick(100).with_real_fixture_iterations(2);
    let outcome = run_soak(&config);
    assert!(outcome.passed(), "{}", outcome.render_summary());
    for id in [
        "engine-cycle",
        "engine-reload-containers",
        "runtime-cycles",
        "ipc-registry",
        "session-reload",
        "wm-updates",
        "real-fixtures",
    ] {
        let check = outcome
            .report
            .checks
            .iter()
            .find(|check| check.id == id)
            .unwrap_or_else(|| panic!("missing soak check {id}"));
        assert_eq!(check.status, CheckStatus::Pass, "{id}: {}", check.detail);
    }
    let rss = outcome
        .report
        .checks
        .iter()
        .find(|check| check.id == "rss")
        .expect("rss check");
    assert_ne!(rss.status, CheckStatus::Fail, "{}", rss.detail);
    assert!(outcome.report.soak.is_some());
    let json = outcome.to_json();
    let parsed: kani_conformance::SoakOutcome = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.config, outcome.config);
    assert!(parsed.passed());
}

#[test]
fn fresh_engine_cycles_keep_counts_stable() {
    let mut baseline = None;
    for iteration in 0..200 {
        let mut engine = Engine::new();
        let root = engine.load_str(SMALL_ENGINE_SOURCE).unwrap();
        engine.tick(16.0);
        assert_eq!(
            engine.get_property(root, "doubled").unwrap(),
            QmlValue::Number(20.0)
        );
        let counts = engine_counts(&engine);
        assert_eq!(counts.timers, 1);
        assert_eq!(counts.errors, 0);
        assert_eq!(counts.diagnostics, 0);
        match baseline {
            None => baseline = Some(counts),
            Some(expected) => assert_eq!(counts, expected, "iteration {iteration}"),
        }
    }
    assert_eq!(baseline.unwrap().objects, 3);
}

#[test]
fn container_churn_and_destroy_release_bindings() {
    let mut engine = Engine::new();
    let mut root = engine.load_str(CONTAINER_SOURCE).unwrap();
    engine.set_property(root, "loaded", true).unwrap();
    engine.set_property(root, "count", 3).unwrap();
    engine.flush();
    let baseline = engine_counts(&engine);
    assert_eq!(baseline.errors, 0);

    for iteration in 0..100 {
        engine.set_property(root, "loaded", false).unwrap();
        engine.flush();
        engine.set_property(root, "loaded", true).unwrap();
        engine.flush();
        engine.invoke(root, "reloadLoader", Vec::new()).unwrap();
        engine.flush();
        engine.invoke(root, "clearRows", Vec::new()).unwrap();
        for name in ["a", "b"] {
            engine
                .invoke(
                    root,
                    "appendRow",
                    vec![QmlValue::String(name.to_string())],
                )
                .unwrap();
        }
        engine.set_property(root, "count", 0).unwrap();
        engine.flush();
        engine.set_property(root, "count", 3).unwrap();
        engine.flush();
        assert_eq!(engine_counts(&engine), baseline, "iteration {iteration}");
    }

    for iteration in 0..50 {
        assert!(engine.destroy_object(root), "iteration {iteration}");
        let empty = engine_counts(&engine);
        assert_eq!(empty.objects, 0, "iteration {iteration}");
        assert_eq!(empty.bindings, 0, "iteration {iteration}");
        root = engine.load_str(CONTAINER_SOURCE).unwrap();
        engine.set_property(root, "loaded", true).unwrap();
        engine.set_property(root, "count", 3).unwrap();
        engine.flush();
        assert_eq!(engine_counts(&engine), baseline, "iteration {iteration}");
    }
}

#[test]
fn runtime_load_destroy_cycles_return_to_singleton_baseline() {
    let config = RuntimeConfig::isolated().with_screens(vec![
        Screen::new("DP-1", 1920, 1080, 1.0, true),
        Screen::new("HDMI-A-1", 2560, 1440, 1.5, false),
    ]);
    let mut runtime = Runtime::with_config(config);
    let base = engine_counts(runtime.engine());
    let mut load_baseline = None;
    for iteration in 0..100 {
        let root = runtime.load_str(RUNTIME_SOURCE).unwrap();
        runtime.engine_mut().flush();
        assert_eq!(
            runtime.engine().get_property(root, "computed").unwrap(),
            QmlValue::Number(6.0)
        );
        let counts = engine_counts(runtime.engine());
        assert_eq!(counts.errors, 0, "iteration {iteration}");
        match load_baseline {
            None => load_baseline = Some(counts),
            Some(expected) => assert_eq!(counts, expected, "iteration {iteration}"),
        }
        runtime.engine_mut().tick(10.0);
        assert_eq!(
            runtime.engine().get_property(root, "value").unwrap(),
            QmlValue::Number(3.0)
        );
        assert!(runtime.engine_mut().destroy_object(root));
        assert_eq!(engine_counts(runtime.engine()), base, "iteration {iteration}");
    }
    assert!(runtime.process_log().is_empty());
    assert!(runtime.exec_log().is_empty());
}

#[test]
fn session_reload_cycles_and_shutdown_do_not_leak_slots() {
    let screens = vec![
        ScreenInfo::new("DP-1", 1920, 1080, 1.0).primary(),
        ScreenInfo::new("HDMI-A-1", 2560, 1440, 1.5),
    ];
    let plan = kabuto_plan(&screens, &KabutoConfig::default());
    let mut session = Session::headless();
    session.set_screens(screens);
    session.apply_plan(&plan).unwrap();
    let windows = session.windows().count();
    let surfaces = session.backend().state().surfaces().count();
    let slots = session.backend().state().pool().slots().count();
    let in_use = session.backend().state().pool().in_use_count();
    assert_eq!(windows, 12);
    assert_eq!(surfaces, 12);
    let _ = session.drain_actions();

    for iteration in 0..100u32 {
        let mut updated = plan.clone();
        for config in &mut updated.windows {
            if config.role == WindowRole::Bar {
                config.size = Some((1920, 40 + iteration % 5));
            }
        }
        session.apply_plan(&updated).unwrap();
        let actions = session.drain_actions();
        assert!(!actions.iter().any(|action| matches!(
            action,
            kani_wayland::Action::CreateSurface { .. }
                | kani_wayland::Action::DestroySurface { .. }
        )));
        let state = session.backend().state();
        assert_eq!(session.windows().count(), windows);
        assert_eq!(state.surfaces().count(), surfaces);
        assert_eq!(state.pool().slots().count(), slots);
        assert_eq!(state.pool().in_use_count(), in_use);
    }
    session.shutdown().unwrap();
    assert_eq!(session.windows().count(), 0);
    assert_eq!(session.popup_count(), 0);
    assert_eq!(session.stats().surfaces_created, session.stats().surfaces_destroyed);
}

fn wm_snapshot() -> ProviderSnapshot {
    let mut one = Windowset::new("1", "one")
        .with_coordinates(vec![0])
        .with_active(true)
        .with_capabilities(true, true, true, true);
    one.projection = Some("proj:a".to_string());
    let mut two = Windowset::new("2", "two")
        .with_coordinates(vec![1])
        .with_capabilities(true, true, true, true);
    two.projection = Some("proj:a".to_string());
    ProviderSnapshot {
        screens: vec![
            WmScreen::new("DP-1", 1920, 1080).primary(true),
            WmScreen::new("HDMI-A-1", 2560, 1440).with_scale(1.5),
        ],
        projections: vec![WindowsetProjection::new("proj:a", vec!["DP-1".to_string()])],
        windowsets: vec![one, two],
        windows: vec![Toplevel::new("w1", "Window").with_workspace("1")],
        focus: FocusState {
            focused_screen: None,
            focused_workspace: Some("1".to_string()),
            focused_window: Some("w1".to_string()),
        },
    }
}

#[test]
fn wm_updates_and_listener_churn_stay_bounded() {
    let mut service = WindowManagerService::with_provider(Box::new(StaticProvider::new(
        wm_snapshot(),
    )));
    let baseline = (
        service.screens().len(),
        service.windowsets().len(),
        service.projections().len(),
        service.windows().len(),
    );
    for iteration in 0..200 {
        service
            .apply_provider_event(ProviderEvent::WorkspaceActive {
                id: "2".to_string(),
                active: iteration % 2 == 0,
            })
            .unwrap();
        let window = Toplevel::new("tmp", format!("Temp {iteration}"))
            .with_workspace("2")
            .with_geometry(iteration as i32 % 16, 0, 320, 240);
        service
            .apply_provider_event(ProviderEvent::WindowUpsert { window })
            .unwrap();
        service
            .apply_provider_event(ProviderEvent::WindowRemove {
                id: "tmp".to_string(),
            })
            .unwrap();
        service
            .apply_provider_event(ProviderEvent::FocusChanged {
                focus: FocusState {
                    focused_screen: None,
                    focused_workspace: Some("2".to_string()),
                    focused_window: Some("w1".to_string()),
                },
            })
            .unwrap();
        assert_eq!(
            (
                service.screens().len(),
                service.windowsets().len(),
                service.projections().len(),
                service.windows().len(),
            ),
            baseline,
            "iteration {iteration}"
        );
        assert!(service.degraded().is_none());
    }
    for _ in 0..100 {
        let id = service.subscribe(|_| {});
        assert!(service.unsubscribe(id));
    }
    assert!(service.layout(kani_wm::LayoutAxis::Horizontal).is_some());
    assert!(service.layout(kani_wm::LayoutAxis::Vertical).is_some());
}

#[test]
fn rss_helpers_parse_synthetic_and_live_status() {
    let status = "Name:\tkani\nVmHWM:\t 20480 kB\nVmRSS:\t 12288 kB\nThreads:\t4\n";
    assert_eq!(parse_vm_rss_kb(status), Some(12_288));
    assert_eq!(parse_vm_hwm_kb(status), Some(20_480));
    assert_eq!(parse_vm_rss_kb("VmRSS:\tnot-a-number kB\n"), None);
    assert_eq!(parse_vm_rss_kb(""), None);
    assert!(rss_growth_allowance_kb(0) >= 64 * 1024);
    assert!(rss_growth_allowance_kb(16 * 1024 * 1024) >= 8 * 1024 * 1024);

    if cfg!(target_os = "linux") {
        match read_self_rss_kb() {
            Some(rss) => assert!(rss > 0),
            None => eprintln!("skipping live /proc/self/status assertion: unavailable"),
        }
    }
}
