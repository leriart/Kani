// SPDX-License-Identifier: AGPL-3.0-only
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;

use serde_json::{json, Value};

use kani_wm::model::Toplevel;
use kani_wm::provider::{ProviderEvent, ProviderKind, WmCommand, WmProvider};
use kani_wm::providers::niri::{
    encode_requests, map_niri_event, parse_event, parse_reply, snapshot_from_state, NiriEvent,
    NiriOutput, NiriProvider, NiriReply, NiriRequest, NiriResponse, NiriTransport, NiriWindow,
    NiriWindowLayout, NiriWorkspace, NiriWorkspaceReference,
};
use kani_wm::WmError;

const OUTPUTS_REPLY: &str = r#"{"Ok":{"Outputs":{
  "DP-1": {
    "name": "DP-1",
    "make": "Dell Inc.",
    "model": "DELL U2720Q",
    "serial": null,
    "physical_size": null,
    "modes": [],
    "current_mode": 0,
    "is_custom_mode": false,
    "vrr_supported": false,
    "vrr_enabled": false,
    "logical": {"x": 0, "y": 0, "width": 1920, "height": 1080, "scale": 1.0, "transform": "Normal"},
    "max_bpc": null
  },
  "HDMI-A-1": {
    "name": "HDMI-A-1",
    "make": "LG",
    "model": "LG TV",
    "logical": {"x": 1920, "y": 0, "width": 2560, "height": 1440, "scale": 1.5, "transform": "Normal"}
  }
}}}"#;

const WORKSPACES_REPLY: &str = r#"{"Ok":{"Workspaces":[
  {"id": 10, "idx": 1, "name": "web", "output": "DP-1", "is_urgent": false, "is_active": true, "is_focused": true, "active_window_id": 101},
  {"id": 11, "idx": 2, "name": null, "output": "DP-1", "is_urgent": true, "is_active": false, "is_focused": false, "active_window_id": null},
  {"id": 12, "idx": 1, "name": "term", "output": "HDMI-A-1", "is_urgent": false, "is_active": true, "is_focused": false, "active_window_id": 102}
]}}"#;

const WINDOWS_REPLY: &str = r#"{"Ok":{"Windows":[
  {
    "id": 101,
    "title": "Firefox",
    "app_id": "firefox",
    "pid": 2001,
    "workspace_id": 10,
    "is_focused": true,
    "is_floating": false,
    "is_urgent": false,
    "layout": {
      "pos_in_scrolling_layout": [1, 1],
      "tile_size": [900.0, 1040.0],
      "window_size": [900, 1040],
      "tile_pos_in_workspace_view": [10.0, 20.0],
      "window_offset_in_tile": [0.0, 0.0]
    },
    "focus_timestamp": null
  },
  {
    "id": 102,
    "title": "Terminal",
    "app_id": "foot",
    "pid": 2002,
    "workspace_id": 12,
    "is_focused": false,
    "is_floating": true,
    "is_urgent": true,
    "layout": {
      "tile_size": [800.0, 600.0],
      "tile_pos_in_workspace_view": [100.0, 120.0]
    },
    "focus_timestamp": null
  }
]}}"#;

fn demo_inputs() -> (
    BTreeMap<String, NiriOutput>,
    Vec<NiriWorkspace>,
    Vec<NiriWindow>,
) {
    let outputs = match parse_reply(OUTPUTS_REPLY).unwrap().result.unwrap() {
        NiriResponse::Outputs(outputs) => outputs,
        other => panic!("unexpected {other:?}"),
    };
    let workspaces = match parse_reply(WORKSPACES_REPLY).unwrap().result.unwrap() {
        NiriResponse::Workspaces(workspaces) => workspaces,
        other => panic!("unexpected {other:?}"),
    };
    let windows = match parse_reply(WINDOWS_REPLY).unwrap().result.unwrap() {
        NiriResponse::Windows(windows) => windows,
        other => panic!("unexpected {other:?}"),
    };
    (outputs, workspaces, windows)
}

fn demo_state() -> kani_wm::ProviderSnapshot {
    let (outputs, workspaces, windows) = demo_inputs();
    snapshot_from_state(&outputs, &workspaces, &windows)
}

#[test]
fn encodes_and_parses_json_protocol() {
    assert_eq!(NiriRequest::Workspaces.encode(), "\"Workspaces\"");
    assert_eq!(NiriRequest::Outputs.encode(), "\"Outputs\"");
    assert_eq!(NiriRequest::Windows.encode(), "\"Windows\"");
    assert_eq!(NiriRequest::Version.encode(), "\"Version\"");
    assert_eq!(NiriRequest::EventStream.encode_line(), "\"EventStream\"\n");

    let cases = [
        (
            NiriRequest::ActionFocusWorkspace {
                reference: NiriWorkspaceReference::Id(10),
                skip_animation: false,
            },
            json!({"Action":{"FocusWorkspace":{"reference":{"Id":10},"skip_animation":false}}}),
        ),
        (
            NiriRequest::ActionFocusWorkspace {
                reference: NiriWorkspaceReference::Index(2),
                skip_animation: true,
            },
            json!({"Action":{"FocusWorkspace":{"reference":{"Index":2},"skip_animation":true}}}),
        ),
        (
            NiriRequest::ActionFocusWorkspace {
                reference: NiriWorkspaceReference::Name("web".into()),
                skip_animation: false,
            },
            json!({"Action":{"FocusWorkspace":{"reference":{"Name":"web"},"skip_animation":false}}}),
        ),
        (
            NiriRequest::ActionSetWorkspaceName {
                reference: Some(NiriWorkspaceReference::Id(10)),
                name: "renamed".into(),
            },
            json!({"Action":{"SetWorkspaceName":{"name":"renamed","workspace":{"Id":10}}}}),
        ),
        (
            NiriRequest::ActionMoveWorkspaceToMonitor {
                reference: Some(NiriWorkspaceReference::Id(10)),
                output: "HDMI-A-1".into(),
            },
            json!({"Action":{"MoveWorkspaceToMonitor":{"output":"HDMI-A-1","reference":{"Id":10}}}}),
        ),
        (
            NiriRequest::ActionCloseWindow { id: Some(101) },
            json!({"Action":{"CloseWindow":{"id":101}}}),
        ),
        (
            NiriRequest::ActionFocusWindow { id: 102 },
            json!({"Action":{"FocusWindow":{"id":102}}}),
        ),
    ];
    for (request, expected) in cases {
        let encoded: Value = serde_json::from_str(&request.encode()).unwrap();
        assert_eq!(encoded, expected);
        assert_eq!(request.encode_line(), format!("{}\n", request.encode()));
    }

    let reply = parse_reply(r#"{"Ok":"Handled"}"#).unwrap();
    assert_eq!(
        reply,
        NiriReply {
            result: Ok(NiriResponse::Handled)
        }
    );
    let reply = parse_reply(r#"{"Ok":{"Version":"25.05"}}"#).unwrap();
    assert_eq!(reply.result, Ok(NiriResponse::Version("25.05".into())));
    let reply = parse_reply(r#"{"Err":"no such workspace"}"#).unwrap();
    assert_eq!(reply.result, Err("no such workspace".to_string()));
    assert!(parse_reply("not json").is_err());
    assert!(parse_reply("[]").is_err());
    assert!(parse_reply("{}").is_err());

    let (outputs, workspaces, windows) = demo_inputs();
    assert_eq!(outputs.len(), 2);
    let dp = outputs.get("DP-1").unwrap();
    assert_eq!(dp.logical.as_ref().unwrap().width, 1920);
    assert_eq!(dp.logical.as_ref().unwrap().scale, 1.0);
    assert_eq!(workspaces.len(), 3);
    assert_eq!(workspaces[0].name.as_deref(), Some("web"));
    assert!(workspaces[0].is_focused);
    assert_eq!(windows.len(), 2);
    assert_eq!(windows[0].layout.as_ref().unwrap().tile_size, Some((900.0, 1040.0)));
}

#[test]
fn parses_event_stream_lines() {
    let workspaces_changed = parse_event(
        r#"{"WorkspacesChanged":{"workspaces":[{"id":20,"idx":1,"name":"one","output":"DP-1","is_urgent":false,"is_active":true,"is_focused":true,"active_window_id":null}]}}"#,
    )
    .unwrap();
    match workspaces_changed {
        NiriEvent::WorkspacesChanged { workspaces } => {
            assert_eq!(workspaces.len(), 1);
            assert_eq!(workspaces[0].id, 20);
        }
        other => panic!("unexpected {other:?}"),
    }

    assert_eq!(
        parse_event(r#"{"WorkspaceUrgencyChanged":{"id":11,"urgent":false}}"#).unwrap(),
        NiriEvent::WorkspaceUrgencyChanged { id: 11, urgent: false }
    );
    assert_eq!(
        parse_event(r#"{"WorkspaceActivated":{"id":12,"focused":true}}"#).unwrap(),
        NiriEvent::WorkspaceActivated { id: 12, focused: true }
    );
    assert_eq!(
        parse_event(
            r#"{"WorkspaceActiveWindowChanged":{"workspace_id":10,"active_window_id":101}}"#
        )
        .unwrap(),
        NiriEvent::WorkspaceActiveWindowChanged {
            workspace_id: 10,
            active_window_id: Some(101)
        }
    );
    assert_eq!(
        parse_event(r#"{"WindowClosed":{"id":101}}"#).unwrap(),
        NiriEvent::WindowClosed { id: 101 }
    );
    assert_eq!(
        parse_event(r#"{"WindowFocusChanged":{"id":102}}"#).unwrap(),
        NiriEvent::WindowFocusChanged { id: Some(102) }
    );
    assert_eq!(
        parse_event(r#"{"WindowFocusChanged":{"id":null}}"#).unwrap(),
        NiriEvent::WindowFocusChanged { id: None }
    );
    assert_eq!(
        parse_event(r#"{"WindowUrgencyChanged":{"id":101,"urgent":true}}"#).unwrap(),
        NiriEvent::WindowUrgencyChanged { id: 101, urgent: true }
    );

    let layouts = parse_event(
        r#"{"WindowLayoutsChanged":{"changes":[[102,{"tile_size":[640.0,480.0],"tile_pos_in_workspace_view":[5.0,6.0]}]]}}"#,
    )
    .unwrap();
    match layouts {
        NiriEvent::WindowLayoutsChanged { changes } => {
            assert_eq!(changes.len(), 1);
            assert_eq!(changes[0].0, 102);
            assert_eq!(changes[0].1.tile_size, Some((640.0, 480.0)));
            assert_eq!(changes[0].1.tile_pos_in_workspace_view, Some((5.0, 6.0)));
        }
        other => panic!("unexpected {other:?}"),
    }

    let opened = parse_event(
        r#"{"WindowOpenedOrChanged":{"window":{"id":103,"title":"Editor","app_id":"zed","pid":3,"workspace_id":10,"is_focused":true,"is_floating":false,"is_urgent":false,"layout":{"tile_size":[500.0,400.0],"tile_pos_in_workspace_view":[0.0,0.0]}}}}"#,
    )
    .unwrap();
    assert!(matches!(
        opened,
        NiriEvent::WindowOpenedOrChanged { window } if window.id == 103 && window.is_focused
    ));

    let windows_changed = parse_event(
        r#"{"WindowsChanged":{"windows":[{"id":1,"title":null,"app_id":null,"pid":null,"workspace_id":null,"is_focused":false,"is_floating":false,"is_urgent":false}]}}"#,
    )
    .unwrap();
    assert!(matches!(
        windows_changed,
        NiriEvent::WindowsChanged { windows } if windows.len() == 1
    ));

    assert_eq!(
        parse_event(r#"{"OverviewOpenedOrClosed":{"is_open":true}}"#).unwrap(),
        NiriEvent::Other {
            variant: "OverviewOpenedOrClosed".into()
        }
    );
    assert!(parse_event("not json").is_err());
    assert!(parse_event("[]").is_err());
    assert!(parse_event(r#"{"WorkspaceActivated":{"id":"bad"}}"#).is_err());
}

#[test]
fn maps_outputs_workspaces_windows_and_focus() {
    let snapshot = demo_state();
    assert_eq!(snapshot.screens.len(), 2);
    assert_eq!(snapshot.screens[0].name, "DP-1");
    assert_eq!(snapshot.screens[0].description, "Dell Inc. DELL U2720Q");
    assert_eq!((snapshot.screens[0].width, snapshot.screens[0].height), (1920, 1080));
    assert_eq!(snapshot.screens[1].name, "HDMI-A-1");
    assert_eq!(snapshot.screens[1].scale, 1.5);
    assert_eq!((snapshot.screens[1].x, snapshot.screens[1].y), (1920, 0));

    assert_eq!(snapshot.projections.len(), 2);
    assert_eq!(snapshot.projections[0].id, "output:DP-1");
    assert_eq!(snapshot.projections[1].id, "output:HDMI-A-1");

    assert_eq!(snapshot.windowsets.len(), 3);
    let ws10 = snapshot.windowsets.iter().find(|ws| ws.id == "10").unwrap();
    assert_eq!(ws10.name, "web");
    assert_eq!(ws10.coordinates, vec![1]);
    assert!(ws10.active);
    assert_eq!(ws10.projection.as_deref(), Some("output:DP-1"));
    assert!(ws10.can_activate && ws10.can_set_projection && !ws10.can_remove);
    let ws11 = snapshot.windowsets.iter().find(|ws| ws.id == "11").unwrap();
    assert_eq!(ws11.name, "2");
    assert!(!ws11.active && ws11.urgent);
    let ws12 = snapshot.windowsets.iter().find(|ws| ws.id == "12").unwrap();
    assert_eq!(ws12.name, "term");
    assert!(ws12.active);

    let firefox = snapshot.windows.iter().find(|w| w.id == "101").unwrap();
    assert_eq!(firefox.title, "Firefox");
    assert_eq!(firefox.app_id, "firefox");
    assert_eq!(firefox.pid, Some(2001));
    assert_eq!(firefox.workspace.as_deref(), Some("10"));
    assert_eq!(firefox.screen.as_deref(), Some("DP-1"));
    assert_eq!((firefox.x, firefox.y, firefox.width, firefox.height), (10, 20, 900, 1040));
    assert!(firefox.focused && !firefox.floating && !firefox.urgent);
    let terminal = snapshot.windows.iter().find(|w| w.id == "102").unwrap();
    assert_eq!(terminal.screen.as_deref(), Some("HDMI-A-1"));
    assert!(terminal.floating && terminal.urgent && !terminal.focused);
    assert_eq!((terminal.x, terminal.y, terminal.width, terminal.height), (100, 120, 800, 600));

    assert_eq!(snapshot.focus.focused_workspace.as_deref(), Some("10"));
    assert_eq!(snapshot.focus.focused_screen.as_deref(), Some("DP-1"));
    assert_eq!(snapshot.focus.focused_window.as_deref(), Some("101"));
}

#[test]
fn maps_niri_events_to_provider_events() {
    let mut state = demo_state();

    // Focus workspace 11 on DP-1: deactivates 10, focus moves.
    let events = map_niri_event(
        &mut state,
        &NiriEvent::WorkspaceActivated {
            id: 11,
            focused: true,
        },
    );
    assert!(events.iter().any(|event| matches!(
        event,
        ProviderEvent::WorkspaceUpsert { workspace } if workspace.id == "10" && !workspace.active
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        ProviderEvent::WorkspaceUpsert { workspace } if workspace.id == "11" && workspace.active
    )));
    assert!(events
        .iter()
        .any(|event| matches!(event, ProviderEvent::FocusChanged { .. })));
    assert_eq!(state.focus.focused_workspace.as_deref(), Some("11"));
    assert_eq!(state.focus.focused_screen.as_deref(), Some("DP-1"));
    assert!(state.windowsets.iter().find(|ws| ws.id == "12").unwrap().active);

    // Activating an output without focus keeps focused_workspace.
    let events = map_niri_event(
        &mut state,
        &NiriEvent::WorkspaceActivated {
            id: 12,
            focused: false,
        },
    );
    assert!(!events
        .iter()
        .any(|event| matches!(event, ProviderEvent::FocusChanged { .. })));
    assert_eq!(state.focus.focused_workspace.as_deref(), Some("11"));

    let events = map_niri_event(
        &mut state,
        &NiriEvent::WorkspaceUrgencyChanged { id: 10, urgent: true },
    );
    assert!(events.iter().any(|event| matches!(
        event,
        ProviderEvent::WorkspaceUpsert { workspace } if workspace.id == "10" && workspace.urgent
    )));

    // Unknown workspace needs resync.
    assert_eq!(
        map_niri_event(
            &mut state,
            &NiriEvent::WorkspaceUrgencyChanged { id: 999, urgent: true }
        ),
        vec![ProviderEvent::ResyncRequired]
    );

    // Window focus change updates focused flags.
    let events = map_niri_event(
        &mut state,
        &NiriEvent::WindowFocusChanged { id: Some(102) },
    );
    assert!(events.iter().any(|event| matches!(
        event,
        ProviderEvent::WindowUpsert { window } if window.id == "102" && window.focused
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        ProviderEvent::WindowUpsert { window } if window.id == "101" && !window.focused
    )));
    assert_eq!(state.focus.focused_window.as_deref(), Some("102"));

    // Clearing focus.
    map_niri_event(&mut state, &NiriEvent::WindowFocusChanged { id: None });
    assert!(state.focus.focused_window.is_none());
    assert!(state.windows.iter().all(|window| !window.focused));

    // Open/update a window.
    let window = NiriWindow {
        id: 103,
        title: Some("Editor".into()),
        app_id: Some("zed".into()),
        pid: Some(3003),
        workspace_id: Some(10),
        is_focused: true,
        is_floating: false,
        is_urgent: false,
        layout: Some(NiriWindowLayout {
            tile_size: Some((500.0, 400.0)),
            tile_pos_in_workspace_view: Some((7.0, 8.0)),
            ..NiriWindowLayout::default()
        }),
    };
    let events = map_niri_event(
        &mut state,
        &NiriEvent::WindowOpenedOrChanged { window: window.clone() },
    );
    assert!(events.iter().any(|event| matches!(
        event,
        ProviderEvent::WindowUpsert { window } if window.id == "103"
    )));
    assert!(events
        .iter()
        .any(|event| matches!(event, ProviderEvent::FocusChanged { .. })));
    let saved = state.windows.iter().find(|w| w.id == "103").unwrap();
    assert_eq!(saved.screen.as_deref(), Some("DP-1"));
    assert_eq!((saved.x, saved.y, saved.width, saved.height), (7, 8, 500, 400));
    assert!(saved.focused);
    assert!(state.windows.iter().find(|w| w.id == "101").unwrap().focused == false);
    assert_eq!(state.focus.focused_window.as_deref(), Some("103"));

    // Layout changes move windows.
    let events = map_niri_event(
        &mut state,
        &NiriEvent::WindowLayoutsChanged {
            changes: vec![(
                103,
                NiriWindowLayout {
                    tile_size: Some((640.0, 480.0)),
                    tile_pos_in_workspace_view: Some((12.0, 14.0)),
                    ..NiriWindowLayout::default()
                },
            )],
        },
    );
    assert!(events.iter().any(|event| matches!(
        event,
        ProviderEvent::WindowUpsert { window } if window.id == "103" && window.width == 640 && window.height == 480
    )));
    let saved = state.windows.iter().find(|w| w.id == "103").unwrap();
    assert_eq!((saved.x, saved.y), (12, 14));

    // Urgency.
    let events = map_niri_event(
        &mut state,
        &NiriEvent::WindowUrgencyChanged { id: 101, urgent: true },
    );
    assert!(events.iter().any(|event| matches!(
        event,
        ProviderEvent::WindowUpsert { window } if window.id == "101" && window.urgent
    )));
    assert_eq!(
        map_niri_event(
            &mut state,
            &NiriEvent::WindowUrgencyChanged { id: 999, urgent: true }
        ),
        vec![ProviderEvent::ResyncRequired]
    );

    // Close focused window clears focus.
    let events = map_niri_event(&mut state, &NiriEvent::WindowClosed { id: 103 });
    assert!(events
        .iter()
        .any(|event| matches!(event, ProviderEvent::WindowRemove { id } if id == "103")));
    assert!(state.focus.focused_window.is_none());

    // Full replacement events.
    let events = map_niri_event(
        &mut state,
        &NiriEvent::WorkspacesChanged {
            workspaces: vec![NiriWorkspace {
                id: 20,
                idx: 1,
                name: Some("solo".into()),
                output: Some("DP-1".into()),
                is_urgent: false,
                is_active: true,
                is_focused: true,
                active_window_id: None,
            }],
        },
    );
    assert!(matches!(
        events.first(),
        Some(ProviderEvent::WorkspacesReplaced { .. })
    ));
    assert_eq!(state.windowsets.len(), 1);
    assert_eq!(state.windowsets[0].id, "20");
    assert_eq!(state.focus.focused_workspace.as_deref(), Some("20"));

    let events = map_niri_event(
        &mut state,
        &NiriEvent::WindowsChanged {
            windows: vec![NiriWindow {
                id: 50,
                title: Some("Solo".into()),
                app_id: Some("app".into()),
                pid: None,
                workspace_id: Some(20),
                is_focused: true,
                is_floating: false,
                is_urgent: false,
                layout: None,
            }],
        },
    );
    assert!(matches!(
        events.first(),
        Some(ProviderEvent::WindowsReplaced { .. })
    ));
    assert_eq!(state.windows.len(), 1);
    assert_eq!(state.focus.focused_window.as_deref(), Some("50"));

    // WorkspaceActiveWindowChanged and Other are ignored.
    assert!(map_niri_event(
        &mut state,
        &NiriEvent::WorkspaceActiveWindowChanged {
            workspace_id: 20,
            active_window_id: Some(50)
        }
    )
    .is_empty());
    assert!(map_niri_event(
        &mut state,
        &NiriEvent::Other { variant: "ConfigLoaded".into() }
    )
    .is_empty());
}

#[test]
fn encodes_niri_commands() {
    let state = demo_state();
    let requests = encode_requests(
        &state,
        &WmCommand::Activate { workspace: "10".into() },
    )
    .unwrap();
    assert_eq!(
        requests,
        vec![NiriRequest::ActionFocusWorkspace {
            reference: NiriWorkspaceReference::Id(10),
            skip_animation: false
        }]
    );
    let requests = encode_requests(
        &state,
        &WmCommand::AssignProjection {
            workspace: "10".into(),
            projection: "output:HDMI-A-1".into(),
        },
    )
    .unwrap();
    assert_eq!(
        requests,
        vec![NiriRequest::ActionMoveWorkspaceToMonitor {
            reference: Some(NiriWorkspaceReference::Id(10)),
            output: "HDMI-A-1".into()
        }]
    );
    let requests = encode_requests(
        &state,
        &WmCommand::Rename {
            workspace: "10".into(),
            name: "renamed".into(),
        },
    )
    .unwrap();
    assert_eq!(
        requests,
        vec![NiriRequest::ActionSetWorkspaceName {
            reference: Some(NiriWorkspaceReference::Id(10)),
            name: "renamed".into()
        }]
    );
    // Non-numeric unknown workspace falls back to a name reference.
    let requests = encode_requests(
        &state,
        &WmCommand::Activate { workspace: "web".into() },
    )
    .unwrap();
    assert_eq!(
        requests,
        vec![NiriRequest::ActionFocusWorkspace {
            reference: NiriWorkspaceReference::Name("web".into()),
            skip_animation: false
        }]
    );
    assert!(matches!(
        encode_requests(&state, &WmCommand::Deactivate { workspace: "10".into() }),
        Err(WmError::Unsupported(_))
    ));
    assert!(matches!(
        encode_requests(&state, &WmCommand::Remove { workspace: "10".into() }),
        Err(WmError::Unsupported(_))
    ));
    assert!(matches!(
        encode_requests(
            &state,
            &WmCommand::Create {
                name: "x".into(),
                projection: None
            }
        ),
        Err(WmError::Unsupported(_))
    ));
}

struct MockNiri {
    log: Rc<RefCell<Vec<String>>>,
    events: VecDeque<String>,
    seen_requests: Rc<RefCell<Vec<String>>>,
    reject_action: bool,
}

impl NiriTransport for MockNiri {
    fn request(&mut self, request: &str) -> kani_wm::Result<String> {
        self.log.borrow_mut().push(request.to_string());
        self.seen_requests.borrow_mut().push(request.to_string());
        Ok(match request {
            "\"Workspaces\"" => WORKSPACES_REPLY.to_string(),
            "\"Windows\"" => WINDOWS_REPLY.to_string(),
            "\"Outputs\"" => OUTPUTS_REPLY.to_string(),
            "\"Version\"" => r#"{"Ok":{"Version":"25.05"}}"#.to_string(),
            other if other.contains("\"Action\"") => {
                if self.reject_action {
                    r#"{"Err":"action failed"}"#.to_string()
                } else {
                    r#"{"Ok":"Handled"}"#.to_string()
                }
            }
            other => {
                return Err(WmError::Io(format!("unexpected request {other}")));
            }
        })
    }

    fn poll_event(&mut self) -> kani_wm::Result<Option<String>> {
        Ok(self.events.pop_front())
    }
}

#[test]
fn provider_with_mock_transport_snapshot_poll_and_dispatch() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut events = VecDeque::new();
    events.push_back(
        r#"{"WorkspaceActivated":{"id":11,"focused":true}}"#.to_string(),
    );
    events.push_back(
        r#"{"WindowClosed":{"id":101}}"#.to_string(),
    );
    let mock = MockNiri {
        log: log.clone(),
        events,
        seen_requests: seen.clone(),
        reject_action: false,
    };
    let mut provider = NiriProvider::from_transport(Box::new(mock));
    assert_eq!(provider.kind(), ProviderKind::Niri);
    assert!(provider.capabilities().activate);
    assert!(provider.capabilities().set_projection);
    assert!(provider.capabilities().rename);
    assert!(!provider.capabilities().create);
    assert!(!provider.capabilities().remove);

    let snapshot = provider.snapshot().unwrap();
    assert_eq!(snapshot, demo_state());
    assert_eq!(provider.state(), &snapshot);
    assert_eq!(
        seen.borrow().as_slice(),
        &[
            "\"Workspaces\"".to_string(),
            "\"Windows\"".to_string(),
            "\"Outputs\"".to_string()
        ]
    );

    let events = provider.poll_events().unwrap();
    assert!(events.iter().any(|event| matches!(
        event,
        ProviderEvent::FocusChanged { focus } if focus.focused_workspace.as_deref() == Some("11")
    )));
    assert!(events
        .iter()
        .any(|event| matches!(event, ProviderEvent::WindowRemove { id } if id == "101")));
    assert!(provider.state().focus.focused_window.is_none());

    seen.borrow_mut().clear();
    provider
        .dispatch(&WmCommand::Activate { workspace: "10".into() })
        .unwrap();
    provider
        .dispatch(&WmCommand::AssignProjection {
            workspace: "10".into(),
            projection: "output:HDMI-A-1".into(),
        })
        .unwrap();
    provider
        .dispatch(&WmCommand::Rename {
            workspace: "10".into(),
            name: "renamed".into(),
        })
        .unwrap();
    let sent = seen.borrow().clone();
    assert_eq!(sent.len(), 3);
    let expected_first: Value = serde_json::from_str(&sent[0]).unwrap();
    assert_eq!(
        expected_first,
        json!({"Action":{"FocusWorkspace":{"reference":{"Id":10},"skip_animation":false}}})
    );
    let expected_second: Value = serde_json::from_str(&sent[1]).unwrap();
    assert_eq!(
        expected_second,
        json!({"Action":{"MoveWorkspaceToMonitor":{"output":"HDMI-A-1","reference":{"Id":10}}}})
    );
    let expected_third: Value = serde_json::from_str(&sent[2]).unwrap();
    assert_eq!(
        expected_third,
        json!({"Action":{"SetWorkspaceName":{"name":"renamed","workspace":{"Id":10}}}})
    );
}

#[test]
fn provider_surfaces_error_replies_and_unsupported_commands() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut events = VecDeque::new();
    events.push_back(r#"{"WindowFocusChanged":{"id":999}}"#.to_string());
    let mock = MockNiri {
        log,
        events,
        seen_requests: seen,
        reject_action: true,
    };
    let mut provider = NiriProvider::from_transport(Box::new(mock));
    provider.snapshot().unwrap();
    assert_eq!(
        provider.poll_events().unwrap(),
        vec![ProviderEvent::ResyncRequired]
    );
    let error = provider
        .dispatch(&WmCommand::Activate { workspace: "10".into() })
        .unwrap_err();
    assert!(matches!(error, WmError::CommandFailed(_)));
    let error = provider
        .dispatch(&WmCommand::Create {
            name: "new".into(),
            projection: None,
        })
        .unwrap_err();
    assert!(matches!(error, WmError::Unsupported(_)));

    // A provider-visible snapshot change can be applied via set_state.
    let mut state = provider.state().clone();
    state.windows.push(Toplevel::new("extra", "Extra"));
    provider.set_state(state);
    assert_eq!(provider.state().windows.len(), 3);
}

#[test]
fn parses_workspace_replies_and_handles_missing_name() {
    let reply = parse_reply(WORKSPACES_REPLY).unwrap();
    let workspaces = match reply.result.unwrap() {
        NiriResponse::Workspaces(workspaces) => workspaces,
        other => panic!("unexpected {other:?}"),
    };
    let mut outputs = HashMap::new();
    outputs.insert("DP-1".to_string(), NiriOutput {
        name: "DP-1".into(),
        make: String::new(),
        model: String::new(),
        logical: Some(kani_wm::providers::niri::NiriLogicalOutput {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale: 1.0,
        }),
    });
    let _ = outputs;
    let snapshot = snapshot_from_state(&BTreeMap::new(), &workspaces, &[]);
    assert_eq!(snapshot.screens.len(), 0);
    assert_eq!(snapshot.windowsets.len(), 3);
    assert_eq!(
        snapshot.windowsets.iter().find(|ws| ws.id == "11").unwrap().name,
        "2"
    );
}
