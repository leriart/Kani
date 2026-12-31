// SPDX-License-Identifier: AGPL-3.0-only
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use kani_wm::diff::{diff_states, ProjectionField, ToplevelField, WindowsetField};
use kani_wm::model::{
    DegradationCode, FocusState, LayoutAxis, Screen, ScreenProjection, Toplevel, Windowset,
    WindowsetProjection, WmState, WorkspaceLayout,
};
use kani_wm::provider::{
    ProviderCapabilities, ProviderEvent, ProviderKind, ProviderSnapshot, WmCommand, WmProvider,
};
use kani_wm::providers::StaticProvider;
use kani_wm::registry::{ProviderRegistry, WmEnvironment};
use kani_wm::service::{ServiceEvent, WindowManagerService};
use kani_wm::WmError;

fn demo_snapshot() -> ProviderSnapshot {
    let mut ws1 = Windowset::new("1", "one")
        .with_coordinates(vec![0])
        .with_active(true)
        .with_capabilities(true, true, true, true);
    ws1.projection = Some("proj:a".to_string());
    let mut ws2 = Windowset::new("2", "two")
        .with_coordinates(vec![1])
        .with_capabilities(true, true, true, true);
    ws2.projection = Some("proj:a".to_string());
    let mut ws3 = Windowset::new("3", "three")
        .with_coordinates(vec![2])
        .with_capabilities(true, false, false, true);
    ws3.projection = Some("proj:b".to_string());
    let mut ws4 = Windowset::new("4", "four")
        .with_coordinates(vec![0])
        .with_active(true)
        .with_capabilities(true, false, false, false);
    ws4.projection = Some("proj:c".to_string());

    let mut w1 = Toplevel::new("w1", "Window One")
        .with_app_id("app.one")
        .with_geometry(10, 20, 800, 600)
        .with_workspace("1");
    w1.focused = true;
    let w2 = Toplevel::new("w2", "Window Two")
        .with_app_id("app.two")
        .with_workspace("4")
        .with_screen("HDMI-A-1");

    ProviderSnapshot {
        screens: vec![
            Screen::new("DP-1", 1920, 1080).with_scale(1.0).primary(true),
            Screen::new("HDMI-A-1", 2560, 1440).with_scale(1.5),
        ],
        projections: vec![
            WindowsetProjection::new("proj:a", vec!["DP-1".to_string()]),
            WindowsetProjection::new("proj:b", vec!["DP-1".to_string()]),
            WindowsetProjection::new("proj:c", vec!["HDMI-A-1".to_string()]),
        ],
        windowsets: vec![ws1, ws2, ws3, ws4],
        windows: vec![w1, w2],
        focus: FocusState {
            focused_screen: None,
            focused_workspace: Some("1".to_string()),
            focused_window: Some("w1".to_string()),
        },
    }
}

#[test]
fn layout_projection_horizontal_and_vertical() {
    let workspaces = vec![
        Windowset::new("a", "A").with_coordinates(vec![0]),
        Windowset::new("b", "B").with_coordinates(vec![1]),
        Windowset::new("c", "C").with_coordinates(vec![2]),
    ];
    let horizontal = WorkspaceLayout::project(LayoutAxis::Horizontal, &workspaces);
    assert_eq!(horizontal.axis, LayoutAxis::Horizontal);
    assert_eq!(horizontal.rows, 1);
    assert_eq!(horizontal.columns, 3);
    let cells: Vec<(u32, u32)> = horizontal
        .cells
        .iter()
        .map(|cell| (cell.row, cell.column))
        .collect();
    assert_eq!(cells, vec![(0, 0), (0, 1), (0, 2)]);

    let vertical = WorkspaceLayout::project(LayoutAxis::Vertical, &workspaces);
    assert_eq!(vertical.rows, 3);
    assert_eq!(vertical.columns, 1);
    let cells: Vec<(u32, u32)> = vertical
        .cells
        .iter()
        .map(|cell| (cell.row, cell.column))
        .collect();
    assert_eq!(cells, vec![(0, 0), (1, 0), (2, 0)]);

    // 2D coordinates with negative origin normalize to zero.
    let grid = vec![
        Windowset::new("g1", "G1").with_coordinates(vec![-1, -2]),
        Windowset::new("g2", "G2").with_coordinates(vec![0, -2]),
        Windowset::new("g3", "G3").with_coordinates(vec![-1, 0]),
    ];
    let layout = WorkspaceLayout::project(LayoutAxis::Horizontal, &grid);
    assert_eq!(layout.rows, 3);
    assert_eq!(layout.columns, 2);
    assert_eq!(
        layout.cell("g1").map(|c| (c.row, c.column)),
        Some((0, 0))
    );
    assert_eq!(
        layout.cell("g2").map(|c| (c.row, c.column)),
        Some((0, 1))
    );
    assert_eq!(
        layout.cell("g3").map(|c| (c.row, c.column)),
        Some((2, 0))
    );

    let empty = WorkspaceLayout::project(LayoutAxis::Horizontal, &[]);
    assert_eq!((empty.rows, empty.columns, empty.cells.len()), (0, 0, 0));
}

#[test]
fn service_normalizes_projections_screen_projections_and_layouts() {
    let service = WindowManagerService::with_provider(Box::new(StaticProvider::new(
        demo_snapshot(),
    )));
    let state = service.state();
    assert_eq!(state.provider, Some(ProviderKind::Static));
    assert!(state.degraded.is_none());
    assert_eq!(
        state.screens.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        vec!["DP-1", "HDMI-A-1"]
    );
    assert_eq!(
        state.windowsets.iter().map(|ws| ws.id.as_str()).collect::<Vec<_>>(),
        vec!["1", "4", "2", "3"]
    );
    assert_eq!(state.projections.len(), 3);
    assert_eq!(
        service.projection("proj:a").unwrap().windowsets,
        vec!["1", "2"]
    );
    assert_eq!(
        service.projection("proj:b").unwrap().windowsets,
        vec!["3"]
    );
    assert_eq!(
        service.projection("proj:c").unwrap().windowsets,
        vec!["4"]
    );
    // ScreenProjection aggregates both projections covering DP-1.
    assert_eq!(
        service.screen_projection("DP-1").unwrap().windowsets,
        vec!["1", "2", "3"]
    );
    assert_eq!(
        service.screen_projection("HDMI-A-1").unwrap().windowsets,
        vec!["4"]
    );
    // Toplevel screen inferred from workspace projection.
    assert_eq!(service.window("w1").unwrap().screen.as_deref(), Some("DP-1"));
    assert_eq!(service.focus().focused_screen.as_deref(), Some("DP-1"));
    assert_eq!(service.focus().focused_workspace.as_deref(), Some("1"));
    assert_eq!(service.focus().focused_window.as_deref(), Some("w1"));
    let horizontal = service.layout(LayoutAxis::Horizontal).unwrap();
    assert_eq!((horizontal.rows, horizontal.columns), (1, 3));
    let vertical = service.layout(LayoutAxis::Vertical).unwrap();
    assert_eq!((vertical.rows, vertical.columns), (3, 1));
    assert_eq!(service.capabilities(), ProviderCapabilities::all());
}

#[test]
fn service_events_emit_diff_and_notify_listeners() {
    let events: Rc<RefCell<Vec<ServiceEvent>>> = Rc::new(RefCell::new(Vec::new()));
    let collected = events.clone();
    let mut service = WindowManagerService::with_provider(Box::new(StaticProvider::new(
        demo_snapshot(),
    )));
    let listener_id = service.subscribe(move |event| collected.borrow_mut().push(event.clone()));
    let revision = service.revision();

    service
        .apply_provider_event(ProviderEvent::WorkspaceActive {
            id: "2".to_string(),
            active: true,
        })
        .unwrap();
    assert_eq!(service.windowset("2").unwrap().active, true);
    assert!(service.revision() > revision);
    {
        let captured = events.borrow();
        assert_eq!(captured.len(), 1);
        match &captured[0] {
            ServiceEvent::StateChanged { diff, .. } => {
                assert!(diff.active_changed);
                assert!(diff.layout_changed);
                let change = diff.windowset_change("2").unwrap();
                assert_eq!(change.fields, vec![WindowsetField::Active]);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    // No-op event does not notify or bump revision.
    let before = service.revision();
    let noop = service
        .apply_provider_event(ProviderEvent::WorkspaceActive {
            id: "2".to_string(),
            active: true,
        })
        .unwrap();
    assert!(noop.is_empty());
    assert_eq!(service.revision(), before);
    assert_eq!(events.borrow().len(), 1);

    // Name change.
    let diff = service
        .apply_provider_event(ProviderEvent::WorkspaceName {
            id: "2".to_string(),
            name: "renamed".to_string(),
        })
        .unwrap();
    assert_eq!(
        diff.windowset_change("2").unwrap().fields,
        vec![WindowsetField::Name]
    );

    // Focus change.
    let diff = service
        .apply_provider_event(ProviderEvent::FocusChanged {
            focus: FocusState {
                focused_screen: Some("HDMI-A-1".to_string()),
                focused_workspace: Some("4".to_string()),
                focused_window: Some("w2".to_string()),
            },
        })
        .unwrap();
    assert!(diff.focus_changed);
    assert_eq!(service.focus().focused_screen.as_deref(), Some("HDMI-A-1"));

    // Toplevel update.
    let mut w1 = service.window("w1").unwrap().clone();
    w1.title = "Changed".to_string();
    w1.x += 5;
    let diff = service
        .apply_provider_event(ProviderEvent::WindowUpsert { window: w1 })
        .unwrap();
    assert_eq!(
        diff.window_change("w1").unwrap().fields,
        vec![ToplevelField::Title, ToplevelField::Geometry]
    );

    // Window added/removed.
    let w3 = Toplevel::new("w3", "Window Three").with_workspace("2");
    let diff = service
        .apply_provider_event(ProviderEvent::WindowUpsert { window: w3 })
        .unwrap();
    assert_eq!(diff.windows_added, vec!["w3"]);
    let diff = service
        .apply_provider_event(ProviderEvent::WindowRemove {
            id: "w3".to_string(),
        })
        .unwrap();
    assert_eq!(diff.windows_removed, vec!["w3"]);

    // Projection membership changed when workspace moves to another screen.
    let diff = service
        .apply_provider_event(ProviderEvent::WorkspaceUpsert {
            workspace: {
                let mut ws = service.windowset("3").unwrap().clone();
                ws.projection = Some("proj:c".to_string());
                ws
            },
        })
        .unwrap();
    assert!(diff
        .projections_changed
        .iter()
        .any(|change| change.id == "proj:b"
            && change.fields.contains(&ProjectionField::Windowsets)));
    assert!(diff
        .projections_changed
        .iter()
        .any(|change| change.id == "proj:c"
            && change.fields.contains(&ProjectionField::Windowsets)));
    assert!(diff
        .screen_projections_changed
        .contains(&"DP-1".to_string()));
    assert!(diff
        .screen_projections_changed
        .contains(&"HDMI-A-1".to_string()));
    assert_eq!(
        service.screen_projection("DP-1").unwrap().windowsets,
        vec!["1", "2"]
    );
    assert_eq!(
        service.screen_projection("HDMI-A-1").unwrap().windowsets,
        vec!["4", "3"]
    );

    // Unsubscribe stops notifications.
    let count_before = events.borrow().len();
    assert!(service.unsubscribe(listener_id));
    assert!(!service.unsubscribe(listener_id));
    service
        .apply_provider_event(ProviderEvent::ScreenUpsert {
            screen: Screen::new("DP-2", 1280, 720),
        })
        .unwrap();
    assert_eq!(events.borrow().len(), count_before);
    assert_eq!(service.revision(), before + 7);
}

#[test]
fn diff_detects_all_collections_and_fields() {
    let mut old = WmState::default();
    old.provider = Some(ProviderKind::Static);
    old.screens = vec![Screen::new("DP-1", 1920, 1080)];
    old.windowsets = vec![Windowset::new("1", "one")
        .with_coordinates(vec![0])
        .with_active(true)
        .with_projection("p")
        .with_capabilities(true, false, false, true)];
    old.projections = vec![WindowsetProjection::new("p", vec!["DP-1".to_string()])];
    old.screen_projections = vec![ScreenProjection::new("DP-1", vec!["1".to_string()])];
    old.windows = vec![Toplevel::new("w1", "W1").with_workspace("1")];
    old.focus = FocusState {
        focused_screen: Some("DP-1".to_string()),
        focused_workspace: Some("1".to_string()),
        focused_window: Some("w1".to_string()),
    };
    old.layouts = vec![WorkspaceLayout::project(LayoutAxis::Horizontal, &old.windowsets)];

    let mut new = old.clone();
    new.provider = Some(ProviderKind::Hyprland);
    new.screens[0].width = 2560;
    new.screens.push(Screen::new("HDMI-A-1", 2560, 1440));
    new.windowsets[0].urgent = true;
    new.windowsets[0].projection = Some("q".to_string());
    new.windowsets[0].can_remove = true;
    new.windowsets.push(Windowset::new("2", "two"));
    new.projections[0].screens.push("DP-1".to_string());
    new.projections.push(WindowsetProjection::new("q", vec!["DP-1".to_string()]));
    new.screen_projections.push(ScreenProjection::new("HDMI-A-1", vec![]));
    new.windows[0].fullscreen = true;
    new.windows.push(Toplevel::new("w2", "W2"));
    new.focus.focused_window = Some("w2".to_string());
    new.layouts[0].rows = 2;
    new.degraded = Some(kani_wm::model::Degradation::new(
        DegradationCode::PartialState,
        "partial",
    ));

    let diff = diff_states(&old, &new);
    assert!(!diff.is_empty() && diff.has_changes());
    assert!(diff.provider_changed);
    assert_eq!(diff.screens_updated, vec!["DP-1"]);
    assert_eq!(diff.screens_added, vec!["HDMI-A-1"]);
    assert_eq!(diff.windowsets_added, vec!["2"]);
    let ws_change = diff.windowset_change("1").unwrap();
    assert_eq!(
        ws_change.fields,
        vec![
            WindowsetField::Projection,
            WindowsetField::Urgent,
            WindowsetField::CanRemove
        ]
    );
    assert_eq!(
        diff.projections_changed[0].fields,
        vec![ProjectionField::Screens]
    );
    assert_eq!(diff.projections_added, vec!["q"]);
    assert_eq!(diff.window_change("w1").unwrap().fields, vec![ToplevelField::Fullscreen]);
    assert_eq!(diff.windows_added, vec!["w2"]);
    assert!(diff.focus_changed);
    assert!(diff.layout_changed);
    assert!(diff.degraded_changed);
    assert!(!diff.active_changed);

    // Removing everything reports removals.
    let empty = WmState::default();
    let remove_diff = diff_states(&old, &empty);
    assert!(remove_diff.screens_removed.contains(&"DP-1".to_string()));
    assert!(remove_diff.windowsets_removed.contains(&"1".to_string()));
    assert!(remove_diff.projections_removed.contains(&"p".to_string()));
    assert!(remove_diff.windows_removed.contains(&"w1".to_string()));
    assert!(remove_diff.provider_changed);
}

#[test]
fn service_commands_validate_and_dispatch() {
    let provider = StaticProvider::new(demo_snapshot());
    let mut service = WindowManagerService::with_provider(Box::new(provider));

    // Direct service methods route commands to the provider.
    service.activate("1").unwrap();
    service.deactivate("1").unwrap();
    service.remove("1").unwrap();
    service.set_projection("1", "proj:c").unwrap();
    service.set_projection_for_screen("1", "DP-1").unwrap();
    service.create_workspace("new", Some("proj:c")).unwrap();
    service.rename_workspace("1", "uno").unwrap();
    // Capability / lookup failures.
    assert!(matches!(
        service.activate("missing"),
        Err(WmError::NotFound(_))
    ));
    assert!(matches!(
        service.set_projection("4", "proj:a"),
        Err(WmError::Unsupported(_))
    ));
    assert!(matches!(
        service.set_projection("1", "missing"),
        Err(WmError::NotFound(_))
    ));
    assert!(matches!(
        service.set_projection_for_screen("1", "NOPE-1"),
        Err(WmError::NotFound(_))
    ));
    assert!(matches!(
        service.create_workspace("  ", None),
        Err(WmError::InvalidState(_))
    ));
    assert!(matches!(
        service.create_workspace("x", Some("missing")),
        Err(WmError::NotFound(_))
    ));
    assert!(matches!(
        service.rename_workspace("1", ""),
        Err(WmError::InvalidState(_))
    ));
    service.dispatch_command(&WmCommand::Activate {
        workspace: "2".to_string(),
    }).unwrap();
}

#[test]
fn service_records_dispatched_commands_and_capabilities() {
    let provider = Rc::new(RefCell::new(None::<Vec<WmCommand>>));
    struct RecordingProvider {
        inner: StaticProvider,
        log: Rc<RefCell<Option<Vec<WmCommand>>>>,
    }
    impl WmProvider for RecordingProvider {
        fn kind(&self) -> ProviderKind {
            ProviderKind::Static
        }
        fn capabilities(&self) -> ProviderCapabilities {
            self.inner.capabilities()
        }
        fn snapshot(&mut self) -> kani_wm::Result<ProviderSnapshot> {
            self.inner.snapshot()
        }
        fn poll_events(&mut self) -> kani_wm::Result<Vec<ProviderEvent>> {
            self.inner.poll_events()
        }
        fn dispatch(&mut self, command: &WmCommand) -> kani_wm::Result<()> {
            self.inner.dispatch(command)?;
            self.log.borrow_mut().as_mut().unwrap().push(command.clone());
            Ok(())
        }
    }
    *provider.borrow_mut() = Some(Vec::new());
    let recording = RecordingProvider {
        inner: StaticProvider::new(demo_snapshot()),
        log: provider.clone(),
    };
    let mut service = WindowManagerService::with_provider(Box::new(recording));
    service.activate("1").unwrap();
    service.deactivate("1").unwrap();
    service.remove("1").unwrap();
    service.set_projection("1", "proj:c").unwrap();
    service.set_projection_for_screen("1", "DP-1").unwrap();
    service.create_workspace("new", Some("proj:c")).unwrap();
    service.rename_workspace("1", "uno").unwrap();

    let log = provider.borrow().clone().unwrap();
    assert_eq!(
        log,
        vec![
            WmCommand::Activate { workspace: "1".into() },
            WmCommand::Deactivate { workspace: "1".into() },
            WmCommand::Remove { workspace: "1".into() },
            WmCommand::AssignProjection {
                workspace: "1".into(),
                projection: "proj:c".into()
            },
            // proj:a is the first projection covering DP-1.
            WmCommand::AssignProjection {
                workspace: "1".into(),
                projection: "proj:a".into()
            },
            WmCommand::Create {
                name: "new".into(),
                projection: Some("proj:c".into())
            },
            WmCommand::Rename {
                workspace: "1".into(),
                name: "uno".into()
            },
        ]
    );

    // Capabilities without create/rename reject those methods.
    let limited = StaticProvider::new(demo_snapshot()).with_capabilities(ProviderCapabilities::default());
    let mut limited_service = WindowManagerService::with_provider(Box::new(limited));
    assert!(matches!(
        limited_service.create_workspace("x", None),
        Err(WmError::Unsupported(_))
    ));
    assert!(matches!(
        limited_service.rename_workspace("1", "x"),
        Err(WmError::Unsupported(_))
    ));
}

#[test]
fn service_without_provider_is_degraded_and_clears_on_clear() {
    let mut service = WindowManagerService::new();
    assert_eq!(service.state().provider, None);
    assert_eq!(
        service.degraded().unwrap().code,
        DegradationCode::NoProvider
    );
    assert!(matches!(
        service.activate("1"),
        Err(WmError::Unavailable(_))
    ));
    assert!(matches!(
        service.refresh(),
        Err(WmError::Unavailable(_))
    ));
    assert!(matches!(service.pump(), Err(WmError::Unavailable(_))));

    let events: Rc<RefCell<Vec<ServiceEvent>>> = Rc::new(RefCell::new(Vec::new()));
    let collected = events.clone();
    let listener = service.subscribe(move |event| collected.borrow_mut().push(event.clone()));
    service.set_provider(Box::new(StaticProvider::new(demo_snapshot())));
    assert!(service.degraded().is_none());
    assert_eq!(service.state().provider, Some(ProviderKind::Static));
    assert!(events
        .borrow()
        .iter()
        .any(|event| matches!(event, ServiceEvent::ProviderChanged { .. })));
    service.clear_provider();
    assert_eq!(service.windowsets().len(), 0);
    assert_eq!(
        service.degraded().unwrap().code,
        DegradationCode::NoProvider
    );
    assert!(service.unsubscribe(listener));
    assert!(events.borrow().len() >= 2);
}

#[test]
fn service_degrades_on_snapshot_and_poll_errors_and_recovers() {
    // Initial snapshot failure keeps the service degraded but attached.
    let mut provider = StaticProvider::new(demo_snapshot());
    provider.fail_next_snapshot(WmError::Io("initial socket failure".into()));
    let mut service = WindowManagerService::with_provider(Box::new(provider));
    assert_eq!(service.state().provider, Some(ProviderKind::Static));
    assert_eq!(
        service.degraded().unwrap().code,
        DegradationCode::ProviderUnavailable
    );
    assert!(service.degraded().unwrap().message.contains("initial socket failure"));
    assert!(service.windowsets().is_empty());

    service.refresh().unwrap();
    assert!(service.degraded().is_none());
    assert_eq!(service.windowsets().len(), 4);

    // Poll failure degrades and notifies Error.
    let events: Rc<RefCell<Vec<ServiceEvent>>> = Rc::new(RefCell::new(Vec::new()));
    let collected = events.clone();
    service.subscribe(move |event| collected.borrow_mut().push(event.clone()));
    // Wrap failure injection requires downcast-free access: replace via a
    // new provider with the same snapshot and queue a failing poll.
    let mut failing = StaticProvider::new(demo_snapshot());
    failing.fail_next_poll(WmError::Protocol("bad event".into()));
    service.set_provider(Box::new(failing));
    assert!(matches!(service.pump(), Err(WmError::Protocol(_))));
    assert_eq!(
        service.degraded().unwrap().code,
        DegradationCode::ProtocolError
    );
    assert!(events
        .borrow()
        .iter()
        .any(|event| matches!(event, ServiceEvent::Error { .. })));
    let diff = service.pump().unwrap();
    assert!(diff.degraded_changed);
    assert!(service.degraded().is_none());

    // ResyncRequired fetches a fresh snapshot.
    let mut snapshot = demo_snapshot();
    snapshot.windowsets.retain(|ws| ws.id == "1");
    service.set_provider(Box::new(StaticProvider::new(snapshot)));
    assert_eq!(service.windowsets().len(), 1);

    // Direct snapshot replacement.
    let diff = service.apply_snapshot(demo_snapshot());
    assert_eq!(diff.windowsets_added.len(), 3);
    assert_eq!(service.windowset("2").unwrap().name, "two");
}

#[test]
fn resync_required_polls_snapshot() {
    let mut first = ProviderSnapshot::default();
    first.screens.push(Screen::new("DP-1", 1920, 1080));
    first
        .windowsets
        .push(Windowset::new("9", "nine").with_coordinates(vec![0]));
    let mut second = ProviderSnapshot::default();
    second.screens.push(Screen::new("DP-1", 1920, 1080));
    second
        .windowsets
        .push(Windowset::new("10", "ten").with_coordinates(vec![0]));

    struct ResyncProvider {
        phase: u8,
        first: ProviderSnapshot,
        second: ProviderSnapshot,
    }
    impl WmProvider for ResyncProvider {
        fn kind(&self) -> ProviderKind {
            ProviderKind::Static
        }
        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities::all()
        }
        fn snapshot(&mut self) -> kani_wm::Result<ProviderSnapshot> {
            Ok(if self.phase == 0 {
                self.first.clone()
            } else {
                self.second.clone()
            })
        }
        fn poll_events(&mut self) -> kani_wm::Result<Vec<ProviderEvent>> {
            if self.phase == 0 {
                self.phase = 1;
                Ok(vec![ProviderEvent::ResyncRequired])
            } else {
                Ok(Vec::new())
            }
        }
        fn dispatch(&mut self, _command: &WmCommand) -> kani_wm::Result<()> {
            Ok(())
        }
    }
    let mut service = WindowManagerService::with_provider(Box::new(ResyncProvider {
        phase: 0,
        first,
        second,
    }));
    assert_eq!(service.windowset("9").unwrap().name, "nine");
    let diff = service.pump().unwrap();
    assert_eq!(diff.windowsets_removed, vec!["9"]);
    assert_eq!(diff.windowsets_added, vec!["10"]);
    assert!(service.windowset("9").is_none());
    assert_eq!(service.windowset("10").unwrap().name, "ten");
    assert!(service.pump().unwrap().is_empty());
}

#[test]
fn registry_detection_and_injected_routing() {
    let hypr = WmEnvironment::from_pairs([
        ("HYPRLAND_INSTANCE_SIGNATURE", "sig42"),
        ("XDG_RUNTIME_DIR", "/run/user/1000"),
    ]);
    let hypr_request = Path::new("/run/user/1000/hypr/sig42/.socket.sock");
    let hypr_event = Path::new("/run/user/1000/hypr/sig42/.socket2.sock");
    assert_eq!(
        hypr.detect_with_probe(&|path| path == hypr_request || path == hypr_event),
        Some(ProviderKind::Hyprland)
    );
    assert_eq!(
        hypr.detect_with_probe(&|path| path == hypr_request),
        None
    );
    assert_eq!(
        hypr.hyprland_paths()[0].request_socket,
        hypr_request.to_path_buf()
    );

    let niri = WmEnvironment::from_pairs([("NIRI_SOCKET", "/tmp/niri.sock")]);
    assert_eq!(
        niri.detect_with_probe(&|path| path == Path::new("/tmp/niri.sock")),
        Some(ProviderKind::Niri)
    );
    let sway = WmEnvironment::from_pairs([
        ("SWAYSOCK", "/tmp/sway.sock"),
        ("I3SOCK", "/tmp/i3.sock"),
    ]);
    assert_eq!(sway.i3_socket_path().unwrap(), Path::new("/tmp/sway.sock"));
    assert_eq!(
        sway.detect_with_probe(&|path| path == Path::new("/tmp/sway.sock")),
        Some(ProviderKind::I3)
    );
    let i3_only = WmEnvironment::from_pairs([("I3SOCK", "/tmp/i3.sock")]);
    assert_eq!(
        i3_only.detect_with_probe(&|path| path == Path::new("/tmp/i3.sock")),
        Some(ProviderKind::I3)
    );

    // Priority: Hyprland > niri > i3 > ext-workspace.
    let all = WmEnvironment::from_pairs([
        ("HYPRLAND_INSTANCE_SIGNATURE", "sig"),
        ("XDG_RUNTIME_DIR", "/run"),
        ("NIRI_SOCKET", "/tmp/n"),
        ("SWAYSOCK", "/tmp/s"),
        ("KANI_WM_EXT_WORKSPACE", "1"),
    ]);
    let all_probe = |path: &Path| {
        path.starts_with("/run/hypr/sig")
            || path == Path::new("/tmp/n")
            || path == Path::new("/tmp/s")
    };
    assert_eq!(all.detect_with_probe(&all_probe), Some(ProviderKind::Hyprland));
    let no_hypr = WmEnvironment {
        hyprland_instance_signature: None,
        ..all.clone()
    };
    assert_eq!(no_hypr.detect_with_probe(&all_probe), Some(ProviderKind::Niri));
    let no_niri = WmEnvironment {
        niri_socket: None,
        ..no_hypr.clone()
    };
    assert_eq!(no_niri.detect_with_probe(&all_probe), Some(ProviderKind::I3));
    let no_socks = WmEnvironment {
        sway_sock: None,
        i3_sock: None,
        ..no_niri.clone()
    };
    assert_eq!(
        no_socks.detect_with_probe(&all_probe),
        Some(ProviderKind::ExtWorkspace)
    );

    // Explicit override and disable.
    let forced = WmEnvironment::from_pairs([("KANI_WM_PROVIDER", "niri")]);
    assert_eq!(forced.detect_with_probe(&|_| false), Some(ProviderKind::Niri));
    let disabled = WmEnvironment::from_pairs([
        ("KANI_WM_PROVIDER", "none"),
        ("NIRI_SOCKET", "/tmp/n"),
    ]);
    assert_eq!(
        disabled.detect_with_probe(&|_| true),
        None
    );

    // Route through an injected fake provider factory (no live socket).
    let mut registry = ProviderRegistry::new();
    registry.register(ProviderKind::I3, |_env| {
        Ok(Box::new(
            StaticProvider::new(demo_snapshot()).with_kind(ProviderKind::I3),
        ))
    });
    assert!(registry.contains(ProviderKind::I3));
    assert_eq!(registry.kinds(), vec![ProviderKind::I3]);
    let routed = registry.route_with_probe(&sway, &|path| {
        path == Path::new("/tmp/sway.sock")
    });
    let routed = routed.expect("detected").expect("factory ok");
    assert_eq!(routed.kind(), ProviderKind::I3);

    let service = registry.service_with_probe(&sway, &|path| {
        path == Path::new("/tmp/sway.sock")
    });
    assert_eq!(service.state().provider, Some(ProviderKind::I3));
    assert!(service.degraded().is_none());
    assert_eq!(service.windowsets().len(), 4);

    // Detected but unregistered provider degrades with an explanation.
    let service = registry.service_with_probe(&niri, &|path| {
        path == Path::new("/tmp/niri.sock")
    });
    assert_eq!(service.state().provider, None);
    assert_eq!(
        service.degraded().unwrap().code,
        DegradationCode::ProviderUnavailable
    );
    assert!(service.degraded().unwrap().message.contains("not registered"));

    // No detection => NoProvider degradation.
    let none = registry.service_with_probe(&WmEnvironment::default(), &|_| false);
    assert_eq!(
        none.degraded().unwrap().code,
        DegradationCode::NoProvider
    );

    // Default registry contains live providers but does not connect on construction.
    let defaults = ProviderRegistry::with_defaults();
    assert!(defaults.contains(ProviderKind::Hyprland));
    assert!(defaults.contains(ProviderKind::I3));
    assert!(defaults.contains(ProviderKind::Niri));
    assert!(defaults.contains(ProviderKind::ExtWorkspace));
}
