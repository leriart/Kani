// SPDX-License-Identifier: AGPL-3.0-only
use kani_wm::model::{Screen, WindowsetProjection};
use kani_wm::provider::{ProviderEvent, ProviderKind, WmCommand, WmProvider};
use kani_wm::providers::ext_workspace::{
    ExtWorkspaceAdapter, ExtWorkspaceCaps, ExtWorkspaceEvent, ExtWorkspaceFlags,
    ExtWorkspaceProvider, EXT_WORKSPACE_CAPABILITY_ACTIVATE, EXT_WORKSPACE_CAPABILITY_ASSIGN,
    EXT_WORKSPACE_CAPABILITY_DEACTIVATE, EXT_WORKSPACE_CAPABILITY_REMOVE,
    EXT_WORKSPACE_GROUP_CAPABILITY_CREATE, EXT_WORKSPACE_STATE_ACTIVE, EXT_WORKSPACE_STATE_HIDDEN,
    EXT_WORKSPACE_STATE_URGENT,
};
use kani_wm::service::WindowManagerService;
use kani_wm::WmError;

fn screens() -> Vec<Screen> {
    vec![
        Screen::from_session_fields("DP-1", 1920, 1080, 1.0, true),
        Screen::from_session_fields("HDMI-A-1", 2560, 1440, 1.5, false),
    ]
}

fn commit_events(prefix: &mut Vec<ExtWorkspaceEvent>) {
    prefix.push(ExtWorkspaceEvent::GroupCreated { handle: 1 });
    prefix.push(ExtWorkspaceEvent::GroupCapabilities {
        handle: 1,
        bits: EXT_WORKSPACE_GROUP_CAPABILITY_CREATE,
    });
    prefix.push(ExtWorkspaceEvent::GroupOutputEnter {
        handle: 1,
        output: "DP-1".into(),
    });
    prefix.push(ExtWorkspaceEvent::WorkspaceCreated { handle: 10 });
    prefix.push(ExtWorkspaceEvent::WorkspaceId {
        handle: 10,
        id: "ws-a".into(),
    });
    prefix.push(ExtWorkspaceEvent::WorkspaceName {
        handle: 10,
        name: "A".into(),
    });
    prefix.push(ExtWorkspaceEvent::WorkspaceCoordinates {
        handle: 10,
        coordinates: vec![0],
    });
    prefix.push(ExtWorkspaceEvent::WorkspaceState {
        handle: 10,
        bits: EXT_WORKSPACE_STATE_ACTIVE,
    });
    prefix.push(ExtWorkspaceEvent::WorkspaceCapabilities {
        handle: 10,
        bits: EXT_WORKSPACE_CAPABILITY_ACTIVATE | EXT_WORKSPACE_CAPABILITY_ASSIGN,
    });
    prefix.push(ExtWorkspaceEvent::GroupWorkspaceEnter {
        group: 1,
        workspace: 10,
    });
    prefix.push(ExtWorkspaceEvent::Done);
}

fn setup_adapter() -> ExtWorkspaceAdapter {
    let mut adapter = ExtWorkspaceAdapter::new(screens());
    let mut events = Vec::new();
    commit_events(&mut events);
    for event in events {
        adapter.apply_event(event).unwrap();
    }
    adapter
}

fn setup_provider() -> ExtWorkspaceProvider {
    let mut provider = ExtWorkspaceProvider::new(screens());
    let mut events = Vec::new();
    commit_events(&mut events);
    for event in events {
        provider.push_event(event).unwrap();
    }
    // Drain the snapshot event from the initial commit.
    provider.poll_events().unwrap();
    provider
}

#[test]
fn decodes_protocol_flag_and_capability_bits() {
    assert_eq!(
        ExtWorkspaceFlags::from_bits(
            EXT_WORKSPACE_STATE_ACTIVE | EXT_WORKSPACE_STATE_URGENT | EXT_WORKSPACE_STATE_HIDDEN
        ),
        ExtWorkspaceFlags {
            active: true,
            urgent: true,
            hidden: true
        }
    );
    assert_eq!(ExtWorkspaceFlags::from_bits(0), ExtWorkspaceFlags::default());
    assert_eq!(
        ExtWorkspaceCaps::from_bits(
            EXT_WORKSPACE_CAPABILITY_ACTIVATE
                | EXT_WORKSPACE_CAPABILITY_DEACTIVATE
                | EXT_WORKSPACE_CAPABILITY_REMOVE
                | EXT_WORKSPACE_CAPABILITY_ASSIGN
        ),
        ExtWorkspaceCaps {
            activate: true,
            deactivate: true,
            remove: true,
            assign: true
        }
    );
}

#[test]
fn adapter_defers_changes_until_done() {
    let mut adapter = ExtWorkspaceAdapter::new(screens());
    let mut events = Vec::new();
    commit_events(&mut events);
    // Apply everything except the trailing Done.
    for event in events.drain(..events.len() - 1) {
        assert!(!adapter.apply_event(event).unwrap());
    }
    assert!(adapter.snapshot().windowsets.is_empty());
    assert!(adapter.snapshot().projections.is_empty());
    assert!(adapter.apply_event(ExtWorkspaceEvent::Done).unwrap());

    let snapshot = adapter.snapshot();
    assert_eq!(snapshot.screens.len(), 2);
    assert_eq!(snapshot.projections.len(), 1);
    assert_eq!(snapshot.projections[0], WindowsetProjection {
        id: "group:1".into(),
        screens: vec!["DP-1".into()],
        windowsets: vec![],
    });
    assert_eq!(snapshot.windowsets.len(), 1);
    let ws = &snapshot.windowsets[0];
    assert_eq!(ws.id, "ws-a");
    assert_eq!(ws.name, "A");
    assert_eq!(ws.coordinates, vec![0]);
    assert!(ws.active && !ws.urgent && ws.should_display);
    assert_eq!(ws.projection.as_deref(), Some("group:1"));
    assert!(ws.can_activate);
    assert!(!ws.can_deactivate && !ws.can_remove);
    assert!(ws.can_set_projection);
    assert_eq!(snapshot.focus.focused_workspace.as_deref(), Some("ws-a"));
    assert_eq!(snapshot.focus.focused_screen.as_deref(), Some("DP-1"));
    assert!(snapshot.focus.focused_window.is_none());
    assert!(snapshot.windows.is_empty());

    // Pending changes before the next Done are invisible, then visible.
    adapter
        .apply_event(ExtWorkspaceEvent::WorkspaceState {
            handle: 10,
            bits: EXT_WORKSPACE_STATE_URGENT | EXT_WORKSPACE_STATE_HIDDEN,
        })
        .unwrap();
    assert!(adapter.snapshot().windowsets[0].active);
    assert!(adapter.snapshot().windowsets[0].should_display);
    adapter.apply_event(ExtWorkspaceEvent::Done).unwrap();
    let snapshot = adapter.snapshot();
    let ws = &snapshot.windowsets[0];
    assert!(!ws.active && ws.urgent && !ws.should_display);

    // Removal is also deferred to Done.
    adapter
        .apply_event(ExtWorkspaceEvent::WorkspaceRemoved { handle: 10 })
        .unwrap();
    assert_eq!(adapter.snapshot().windowsets.len(), 1);
    adapter.apply_event(ExtWorkspaceEvent::Done).unwrap();
    assert!(adapter.snapshot().windowsets.is_empty());
    assert!(adapter.snapshot().focus.focused_workspace.is_none());
}

#[test]
fn adapter_tracks_groups_outputs_and_membership() {
    let mut adapter = setup_adapter();
    // Add a second group on HDMI and move workspace 10 into it.
    for event in [
        ExtWorkspaceEvent::GroupCreated { handle: 2 },
        ExtWorkspaceEvent::GroupOutputEnter {
            handle: 2,
            output: "HDMI-A-1".into(),
        },
        ExtWorkspaceEvent::GroupWorkspaceEnter {
            group: 2,
            workspace: 10,
        },
        ExtWorkspaceEvent::WorkspaceCreated { handle: 11 },
        ExtWorkspaceEvent::WorkspaceName {
            handle: 11,
            name: "B".into(),
        },
        ExtWorkspaceEvent::WorkspaceId {
            handle: 11,
            id: "ws-b".into(),
        },
        ExtWorkspaceEvent::WorkspaceCapabilities {
            handle: 11,
            bits: EXT_WORKSPACE_CAPABILITY_ACTIVATE
                | EXT_WORKSPACE_CAPABILITY_DEACTIVATE
                | EXT_WORKSPACE_CAPABILITY_REMOVE
                | EXT_WORKSPACE_CAPABILITY_ASSIGN,
        },
        ExtWorkspaceEvent::GroupWorkspaceEnter {
            group: 2,
            workspace: 11,
        },
        ExtWorkspaceEvent::GroupOutputLeave {
            handle: 1,
            output: "DP-1".into(),
        },
        ExtWorkspaceEvent::Done,
    ] {
        adapter.apply_event(event).unwrap();
    }
    let snapshot = adapter.snapshot();
    assert_eq!(snapshot.projections.len(), 2);
    let group1 = snapshot
        .projections
        .iter()
        .find(|p| p.id == "group:1")
        .unwrap();
    assert!(group1.screens.is_empty());
    let group2 = snapshot
        .projections
        .iter()
        .find(|p| p.id == "group:2")
        .unwrap();
    assert_eq!(group2.screens, vec!["HDMI-A-1"]);
    let ws_a = snapshot.windowsets.iter().find(|ws| ws.id == "ws-a").unwrap();
    assert_eq!(ws_a.projection.as_deref(), Some("group:2"));
    let ws_b = snapshot.windowsets.iter().find(|ws| ws.id == "ws-b").unwrap();
    assert!(ws_b.can_activate && ws_b.can_deactivate && ws_b.can_remove && ws_b.can_set_projection);
    assert_eq!(adapter.group_by_id("group:2").unwrap().workspaces, vec![10, 11]);
    assert_eq!(adapter.workspace_by_id("ws-a").unwrap().handle, 10);

    // Leaving a group clears membership; removing the group clears the rest.
    adapter
        .apply_event(ExtWorkspaceEvent::GroupWorkspaceLeave {
            group: 2,
            workspace: 10,
        })
        .unwrap();
    adapter.apply_event(ExtWorkspaceEvent::Done).unwrap();
    assert!(adapter.workspace_by_id("ws-a").unwrap().group.is_none());
    assert!(adapter.snapshot().windowsets.iter().find(|ws| ws.id == "ws-a").unwrap().projection.is_none());

    adapter
        .apply_event(ExtWorkspaceEvent::GroupRemoved { handle: 2 })
        .unwrap();
    adapter.apply_event(ExtWorkspaceEvent::Done).unwrap();
    assert!(adapter.group_by_id("group:2").is_none());
    assert!(adapter.workspace_by_id("ws-b").unwrap().group.is_none());
    assert!(adapter.snapshot().projections.iter().all(|p| p.id != "group:2"));

    // Finished flag.
    adapter.apply_event(ExtWorkspaceEvent::Finished).unwrap();
    assert!(adapter.is_finished());
}

#[test]
fn provider_commits_snapshot_events_into_service() {
    let provider = ExtWorkspaceProvider::new(screens());
    let mut service = WindowManagerService::with_provider(Box::new(provider));
    assert_eq!(service.state().provider, Some(ProviderKind::ExtWorkspace));
    assert!(service.windowsets().is_empty());

    // We need to drive protocol events into the provider owned by the service;
    // use a fresh provider to collect events and then feed them as snapshots.
    let mut driver = setup_provider();
    for event in [
        ExtWorkspaceEvent::WorkspaceCreated { handle: 11 },
        ExtWorkspaceEvent::WorkspaceId {
            handle: 11,
            id: "ws-b".into(),
        },
        ExtWorkspaceEvent::WorkspaceName {
            handle: 11,
            name: "B".into(),
        },
        ExtWorkspaceEvent::WorkspaceCoordinates {
            handle: 11,
            coordinates: vec![1],
        },
        ExtWorkspaceEvent::WorkspaceCapabilities {
            handle: 11,
            bits: EXT_WORKSPACE_CAPABILITY_ACTIVATE | EXT_WORKSPACE_CAPABILITY_ASSIGN,
        },
        ExtWorkspaceEvent::GroupWorkspaceEnter {
            group: 1,
            workspace: 11,
        },
        ExtWorkspaceEvent::Done,
    ] {
        driver.push_event(event).unwrap();
    }
    let snapshot = driver.snapshot().unwrap();
    let events = driver.poll_events().unwrap();
    assert_eq!(events.len(), 1);
    assert!(matches!(events[0], ProviderEvent::Snapshot { .. }));
    let diff = service.apply_provider_event(events.into_iter().next().unwrap()).unwrap();
    assert_eq!(diff.windowsets_added, vec!["ws-a", "ws-b"]);
    assert_eq!(service.screen_projection("DP-1").unwrap().windowsets, vec!["ws-a", "ws-b"]);
    assert_eq!(service.projection("group:1").unwrap().windowsets, vec!["ws-a", "ws-b"]);
    assert_eq!(service.focus().focused_workspace.as_deref(), Some("ws-a"));
    assert_eq!(service.capabilities().create, true);
    assert_eq!(service.capabilities().rename, false);
    assert_eq!(service.windowsets().len(), snapshot.windowsets.len());

    // sync_screens queues a snapshot event that updates the service screens.
    let mut more = ExtWorkspaceProvider::new(screens());
    let mut events = Vec::new();
    commit_events(&mut events);
    for event in events {
        more.push_event(event).unwrap();
    }
    more.poll_events().unwrap();
    let mut service = WindowManagerService::with_provider(Box::new(more));
    assert_eq!(service.screens().len(), 2);
    let mut new_screens = screens();
    new_screens.push(Screen::new("DP-2", 1280, 720));
    // The service owns the provider, so test sync_screens directly on a
    // provider instead.
    let mut provider = ExtWorkspaceProvider::new(screens());
    provider.sync_screens(new_screens);
    let events = provider.poll_events().unwrap();
    assert_eq!(events.len(), 1);
    match &events[0] {
        ProviderEvent::Snapshot { snapshot } => assert_eq!(snapshot.screens.len(), 3),
        other => panic!("unexpected {other:?}"),
    }
    let diff = service.apply_provider_event(events.into_iter().next().unwrap()).unwrap();
    assert_eq!(diff.screens_added, vec!["DP-2"]);
}

#[test]
fn provider_queues_validated_commands_for_wayland_glue() {
    let mut provider = setup_provider();
    assert_eq!(provider.kind(), ProviderKind::ExtWorkspace);
    assert!(provider.capabilities().activate);
    assert!(provider.capabilities().deactivate);
    assert!(provider.capabilities().remove);
    assert!(provider.capabilities().rename == false);
    assert!(provider.capabilities().toplevels == false);

    provider
        .dispatch(&WmCommand::Activate { workspace: "ws-a".into() })
        .unwrap();
    // ws-a lacks deactivate/remove capabilities.
    assert!(matches!(
        provider.dispatch(&WmCommand::Deactivate { workspace: "ws-a".into() }),
        Err(WmError::Unsupported(_))
    ));
    assert!(matches!(
        provider.dispatch(&WmCommand::Remove { workspace: "ws-a".into() }),
        Err(WmError::Unsupported(_))
    ));
    provider
        .dispatch(&WmCommand::AssignProjection {
            workspace: "ws-a".into(),
            projection: "group:1".into(),
        })
        .unwrap();
    provider
        .dispatch(&WmCommand::Create {
            name: "C".into(),
            projection: Some("group:1".into()),
        })
        .unwrap();
    assert!(matches!(
        provider.dispatch(&WmCommand::Create {
            name: "C".into(),
            projection: Some("group:404".into()),
        }),
        Err(WmError::NotFound(_))
    ));
    assert!(matches!(
        provider.dispatch(&WmCommand::Create {
            name: "  ".into(),
            projection: None,
        }),
        Err(WmError::InvalidState(_))
    ));
    assert!(matches!(
        provider.dispatch(&WmCommand::Rename {
            workspace: "ws-a".into(),
            name: "Z".into(),
        }),
        Err(WmError::Unsupported(_))
    ));
    assert!(matches!(
        provider.dispatch(&WmCommand::Activate { workspace: "nope".into() }),
        Err(WmError::NotFound(_))
    ));
    assert_eq!(
        provider.queued_commands(),
        &[
            WmCommand::Activate { workspace: "ws-a".into() },
            WmCommand::AssignProjection {
                workspace: "ws-a".into(),
                projection: "group:1".into(),
            },
            WmCommand::Create {
                name: "C".into(),
                projection: Some("group:1".into()),
            },
        ]
    );
    let drained = provider.take_commands();
    assert_eq!(drained.len(), 3);
    assert!(provider.queued_commands().is_empty());

    // Without any group capable of creation, Create fails as unsupported.
    let mut provider = ExtWorkspaceProvider::new(Vec::new());
    assert!(matches!(
        provider.dispatch(&WmCommand::Create {
            name: "C".into(),
            projection: None,
        }),
        Err(WmError::Unsupported(_))
    ));
}

#[test]
fn service_validates_create_and_rejects_rename_for_ext_workspace() {
    let provider = setup_provider();
    let mut service = WindowManagerService::with_provider(Box::new(provider));
    // Initial snapshot is already committed in the provider.
    assert_eq!(service.windowsets().len(), 1);

    service
        .create_workspace("D", Some("group:1"))
        .unwrap();
    assert!(matches!(
        service.create_workspace("D", Some("group:404")),
        Err(WmError::NotFound(_))
    ));
    service.create_workspace("D", None).unwrap();
    assert!(matches!(
        service.rename_workspace("ws-a", "Z"),
        Err(WmError::Unsupported(_))
    ));
    service.activate("ws-a").unwrap();
    assert!(matches!(
        service.deactivate("ws-a"),
        Err(WmError::Unsupported(_))
    ));
    assert!(matches!(
        service.remove("ws-a"),
        Err(WmError::Unsupported(_))
    ));
}
