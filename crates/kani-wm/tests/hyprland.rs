// SPDX-License-Identifier: AGPL-3.0-only
use std::collections::{HashMap, VecDeque};
use std::path::Path;

use kani_wm::providers::hyprland::{
    encode_dispatch_commands, encode_event_line, map_hyprland_event, parse_active_window,
    parse_clients, parse_event_line, parse_monitors, parse_workspaces, snapshot_from_json,
    HyprlandEvent, HyprlandPaths, HyprlandProvider, HyprlandTransport,
};
use kani_wm::provider::{ProviderKind, ProviderSnapshot, WmCommand, WmProvider};
use kani_wm::registry::WmEnvironment;
use kani_wm::model::Toplevel;
use kani_wm::WmError;

const MONITORS: &str = r#"[
  {
    "id": 0,
    "name": "DP-1",
    "description": "Dell Inc. DELL U2720Q",
    "width": 3840,
    "height": 2160,
    "refreshRate": 60.0,
    "x": 0,
    "y": 0,
    "activeWorkspace": {"id": 1, "name": "1"},
    "specialWorkspace": {"id": 0, "name": ""},
    "scale": 2.0,
    "focused": true,
    "disabled": false
  },
  {
    "id": 1,
    "name": "HDMI-A-1",
    "description": "LG Electronics LG TV",
    "width": 1920,
    "height": 1080,
    "x": 3840,
    "y": 0,
    "activeWorkspace": {"id": 2, "name": "2"},
    "scale": 1.0,
    "focused": false
  }
]"#;

const WORKSPACES: &str = r#"[
  {
    "id": 1,
    "name": "1",
    "monitor": "DP-1",
    "monitorID": 0,
    "windows": 1,
    "hasfullscreen": false,
    "lastwindow": "0xabc",
    "lastwindowtitle": "Firefox",
    "ispersistent": false
  },
  {
    "id": 2,
    "name": "2",
    "monitor": "HDMI-A-1",
    "monitorID": 1,
    "windows": 1,
    "hasfullscreen": true,
    "lastwindow": "0xdef",
    "lastwindowtitle": "Terminal",
    "ispersistent": false
  },
  {
    "id": 3,
    "name": "3",
    "monitor": "DP-1",
    "monitorID": 0,
    "windows": 0,
    "hasfullscreen": false,
    "lastwindow": "0x0",
    "lastwindowtitle": "",
    "ispersistent": false
  },
  {
    "id": -99,
    "name": "special:magic",
    "monitor": "DP-1",
    "monitorID": 0,
    "windows": 0,
    "hasfullscreen": false,
    "ispersistent": true
  }
]"#;

const CLIENTS: &str = r#"[
  {
    "address": "0xabc",
    "mapped": true,
    "hidden": false,
    "at": [100, 80],
    "size": [1600, 1000],
    "workspace": {"id": 1, "name": "1"},
    "floating": false,
    "monitor": 0,
    "class": "firefox",
    "title": "Firefox",
    "initialClass": "firefox",
    "initialTitle": "Firefox",
    "pid": 1234,
    "fullscreen": 0,
    "focusHistoryID": 0
  },
  {
    "address": "0xdef",
    "mapped": true,
    "hidden": false,
    "at": [3900, 50],
    "size": [800, 600],
    "workspace": {"id": 2, "name": "2"},
    "floating": true,
    "monitor": 1,
    "class": "foot",
    "title": "Terminal",
    "initialClass": "foot",
    "initialTitle": "foot",
    "pid": 5678,
    "fullscreen": 2,
    "focusHistoryID": 1
  },
  {
    "address": "0x999",
    "mapped": false,
    "hidden": true,
    "at": [0, 0],
    "size": [10, 10],
    "workspace": {"id": 3, "name": "3"},
    "class": "hidden",
    "title": "Hidden",
    "pid": 9999,
    "focusHistoryID": 2
  }
]"#;

const ACTIVE_WINDOW: &str = r#"{
  "address": "0xabc",
  "mapped": true,
  "at": [100, 80],
  "size": [1600, 1000],
  "workspace": {"id": 1, "name": "1"},
  "monitor": 0,
  "class": "firefox",
  "title": "Firefox",
  "pid": 1234
}"#;

fn demo_state() -> ProviderSnapshot {
    snapshot_from_json(MONITORS, WORKSPACES, CLIENTS, Some(ACTIVE_WINDOW)).unwrap()
}

#[test]
fn parses_hyprland_json_fixtures() {
    let monitors = parse_monitors(MONITORS).unwrap();
    assert_eq!(monitors.len(), 2);
    assert_eq!(monitors[0].name, "DP-1");
    assert_eq!(monitors[0].scale, 2.0);
    assert!(monitors[0].focused);
    assert_eq!(monitors[1].x, 3840);

    let workspaces = parse_workspaces(WORKSPACES).unwrap();
    assert_eq!(workspaces.len(), 4);
    assert_eq!(workspaces[3].name, "special:magic");
    assert!(workspaces[3].is_persistent);

    let clients = parse_clients(CLIENTS).unwrap();
    assert_eq!(clients.len(), 3);
    assert_eq!(clients[1].class, "foot");
    assert_eq!(clients[1].fullscreen, 2);

    let active = parse_active_window(ACTIVE_WINDOW).unwrap().unwrap();
    assert_eq!(active.address, "0xabc");
    assert!(parse_active_window("{}").unwrap().is_none());
    assert!(parse_active_window("").unwrap().is_none());
    assert!(parse_active_window("null").unwrap().is_none());
    assert!(parse_monitors("not json").is_err());
}

#[test]
fn maps_monitors_workspaces_toplevels_and_focus() {
    let snapshot = demo_state();
    assert_eq!(snapshot.screens.len(), 2);
    assert_eq!(snapshot.screens[0].name, "DP-1");
    assert_eq!(snapshot.screens[0].description, "Dell Inc. DELL U2720Q");
    assert_eq!((snapshot.screens[0].width, snapshot.screens[0].height), (3840, 2160));
    assert_eq!(snapshot.screens[0].scale, 2.0);
    assert_eq!(snapshot.screens[1].name, "HDMI-A-1");
    assert_eq!((snapshot.screens[1].x, snapshot.screens[1].y), (3840, 0));

    assert_eq!(snapshot.projections.len(), 2);
    assert_eq!(snapshot.projections[0].id, "monitor:DP-1");
    assert_eq!(snapshot.projections[0].screens, vec!["DP-1"]);
    assert_eq!(snapshot.projections[1].id, "monitor:HDMI-A-1");

    let ws1 = snapshot
        .windowsets
        .iter()
        .find(|ws| ws.id == "1")
        .unwrap();
    assert_eq!(ws1.name, "1");
    assert!(ws1.active);
    assert_eq!(ws1.coordinates, vec![1]);
    assert_eq!(ws1.projection.as_deref(), Some("monitor:DP-1"));
    assert!(ws1.can_activate && !ws1.can_deactivate && !ws1.can_remove && ws1.can_set_projection);
    let ws2 = snapshot.windowsets.iter().find(|ws| ws.id == "2").unwrap();
    assert!(ws2.active);
    let ws3 = snapshot.windowsets.iter().find(|ws| ws.id == "3").unwrap();
    assert!(!ws3.active);
    let special = snapshot
        .windowsets
        .iter()
        .find(|ws| ws.id == "special:magic")
        .unwrap();
    assert!(!special.should_display);
    assert_eq!(special.coordinates, vec![-99]);

    let firefox = snapshot
        .windows
        .iter()
        .find(|w| w.id == "0xabc")
        .unwrap();
    assert_eq!(firefox.title, "Firefox");
    assert_eq!(firefox.app_id, "firefox");
    assert_eq!(firefox.pid, Some(1234));
    assert_eq!(firefox.workspace.as_deref(), Some("1"));
    assert_eq!(firefox.screen.as_deref(), Some("DP-1"));
    assert_eq!((firefox.x, firefox.y, firefox.width, firefox.height), (100, 80, 1600, 1000));
    assert!(firefox.focused);
    assert!(!firefox.floating);
    assert!(firefox.mapped);

    let terminal = snapshot
        .windows
        .iter()
        .find(|w| w.id == "0xdef")
        .unwrap();
    assert!(terminal.floating);
    assert!(terminal.fullscreen);
    assert!(!terminal.focused);
    let hidden = snapshot
        .windows
        .iter()
        .find(|w| w.id == "0x999")
        .unwrap();
    assert!(!hidden.mapped);

    assert_eq!(snapshot.focus.focused_screen.as_deref(), Some("DP-1"));
    assert_eq!(snapshot.focus.focused_workspace.as_deref(), Some("1"));
    assert_eq!(snapshot.focus.focused_window.as_deref(), Some("0xabc"));

    // Without activewindow JSON, focusHistoryID selects the focused client.
    let no_active = snapshot_from_json(MONITORS, WORKSPACES, CLIENTS, None).unwrap();
    assert_eq!(no_active.focus.focused_window.as_deref(), Some("0xabc"));
    assert_eq!(
        no_active
            .windows
            .iter()
            .filter(|window| window.focused)
            .count(),
        1
    );
}

#[test]
fn parses_and_encodes_event_stream_lines() {
    let cases: Vec<(&str, HyprlandEvent)> = vec![
        ("workspace>>2", HyprlandEvent::Workspace { name: "2".into() }),
        (
            "workspacev2>>2,2",
            HyprlandEvent::WorkspaceV2 { id: 2, name: "2".into() },
        ),
        (
            "focusedmon>>DP-1,2",
            HyprlandEvent::FocusedMonitor {
                monitor: "DP-1".into(),
                workspace: "2".into(),
            },
        ),
        (
            "activewindow>>firefox,Title, with comma",
            HyprlandEvent::ActiveWindow {
                class: "firefox".into(),
                title: "Title, with comma".into(),
            },
        ),
        (
            "activewindowv2>>0xabc",
            HyprlandEvent::ActiveWindowV2 { address: "0xabc".into() },
        ),
        (
            "monitoradded>>DP-2",
            HyprlandEvent::MonitorAdded { monitor: "DP-2".into() },
        ),
        (
            "monitorremoved>>DP-2",
            HyprlandEvent::MonitorRemoved { monitor: "DP-2".into() },
        ),
        (
            "createworkspace>>5",
            HyprlandEvent::CreateWorkspace { name: "5".into() },
        ),
        (
            "destroyworkspace>>5",
            HyprlandEvent::DestroyWorkspace { name: "5".into() },
        ),
        (
            "movewindow>>0xabc,2",
            HyprlandEvent::MoveWindow {
                address: "0xabc".into(),
                workspace: "2".into(),
            },
        ),
        (
            "openwindow>>0xabc,2,foot,Terminal, title",
            HyprlandEvent::OpenWindow {
                address: "0xabc".into(),
                workspace: "2".into(),
                class: "foot".into(),
                title: "Terminal, title".into(),
            },
        ),
        (
            "closewindow>>0xabc",
            HyprlandEvent::CloseWindow { address: "0xabc".into() },
        ),
        (
            "renameworkspace>>3,web",
            HyprlandEvent::RenameWorkspace { id: 3, name: "web".into() },
        ),
        (
            "urgent>>0xabc",
            HyprlandEvent::Urgent { address: "0xabc".into() },
        ),
        (
            "fullscreen>>1",
            HyprlandEvent::Fullscreen { state: true },
        ),
        (
            "windowtitlev2>>0xabc,New title",
            HyprlandEvent::WindowTitleV2 {
                address: "0xabc".into(),
                title: "New title".into(),
            },
        ),
        (
            "changefloatingmode>>0xabc,1",
            HyprlandEvent::ChangeFloatingMode {
                address: "0xabc".into(),
                floating: true,
            },
        ),
    ];
    for (line, expected) in cases {
        let parsed = parse_event_line(line).unwrap();
        assert_eq!(parsed, expected, "line {line}");
        assert_eq!(encode_event_line(&parsed), line);
    }

    assert_eq!(
        parse_event_line("screencast>>0,1").unwrap(),
        HyprlandEvent::Unknown {
            name: "screencast".into(),
            data: "0,1".into()
        }
    );
    assert_eq!(
        encode_event_line(&HyprlandEvent::Unknown {
            name: "x".into(),
            data: "y".into()
        }),
        "x>>y"
    );
    assert!(parse_event_line("").is_err());
    assert!(parse_event_line("no-separator").is_err());
    assert!(parse_event_line("workspacev2>>abc,name").is_err());
    assert!(parse_event_line("fullscreen>>maybe").is_err());
}

#[test]
fn maps_events_to_normalized_provider_events() {
    // Workspace switch deactivates the previous workspace on the same monitor.
    let mut state = demo_state();
    let events = map_hyprland_event(&mut state, &HyprlandEvent::Workspace { name: "3".into() });
    assert!(events.iter().any(|event| matches!(
        event,
        kani_wm::ProviderEvent::WorkspaceUpsert { workspace } if workspace.id == "1" && !workspace.active
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        kani_wm::ProviderEvent::WorkspaceUpsert { workspace } if workspace.id == "3" && workspace.active
    )));
    assert!(events
        .iter()
        .any(|event| matches!(event, kani_wm::ProviderEvent::FocusChanged { .. })));
    assert_eq!(state.focus.focused_workspace.as_deref(), Some("3"));
    assert_eq!(state.focus.focused_screen.as_deref(), Some("DP-1"));
    assert!(!state.windowsets.iter().find(|ws| ws.id == "1").unwrap().active);
    assert!(state.windowsets.iter().find(|ws| ws.id == "2").unwrap().active);

    // focusedmon updates focused screen/workspace.
    let events = map_hyprland_event(
        &mut state,
        &HyprlandEvent::FocusedMonitor {
            monitor: "HDMI-A-1".into(),
            workspace: "2".into(),
        },
    );
    assert!(events
        .iter()
        .any(|event| matches!(event, kani_wm::ProviderEvent::FocusChanged { .. })));
    assert_eq!(state.focus.focused_screen.as_deref(), Some("HDMI-A-1"));
    assert_eq!(state.focus.focused_workspace.as_deref(), Some("2"));

    // activewindow by class/title and activewindowv2 by address.
    let events = map_hyprland_event(
        &mut state,
        &HyprlandEvent::ActiveWindow {
            class: "foot".into(),
            title: "Terminal".into(),
        },
    );
    assert!(events
        .iter()
        .any(|event| matches!(event, kani_wm::ProviderEvent::WindowUpsert { window } if window.id == "0xdef" && window.focused)));
    assert!(events
        .iter()
        .any(|event| matches!(event, kani_wm::ProviderEvent::WindowUpsert { window } if window.id == "0xabc" && !window.focused)));
    assert_eq!(state.focus.focused_window.as_deref(), Some("0xdef"));

    map_hyprland_event(
        &mut state,
        &HyprlandEvent::ActiveWindowV2 {
            address: "0xabc".into(),
        },
    );
    assert_eq!(state.focus.focused_window.as_deref(), Some("0xabc"));
    assert!(state.windows.iter().find(|w| w.id == "0xabc").unwrap().focused);

    // Unknown active window triggers resync instead of corrupting state.
    let events = map_hyprland_event(
        &mut state,
        &HyprlandEvent::ActiveWindow {
            class: "missing".into(),
            title: "Nope".into(),
        },
    );
    assert_eq!(events, vec![kani_wm::ProviderEvent::ResyncRequired]);

    // openwindow / movewindow / closewindow.
    let events = map_hyprland_event(
        &mut state,
        &HyprlandEvent::OpenWindow {
            address: "0x777".into(),
            workspace: "3".into(),
            class: "zed".into(),
            title: "Editor".into(),
        },
    );
    assert!(events.iter().any(|event| matches!(
        event,
        kani_wm::ProviderEvent::WindowUpsert { window } if window.id == "0x777"
    )));
    let opened = state.windows.iter().find(|w| w.id == "0x777").unwrap();
    assert_eq!(opened.workspace.as_deref(), Some("3"));
    assert_eq!(opened.screen.as_deref(), Some("DP-1"));
    assert_eq!(opened.app_id, "zed");

    let events = map_hyprland_event(
        &mut state,
        &HyprlandEvent::MoveWindow {
            address: "0x777".into(),
            workspace: "2".into(),
        },
    );
    assert!(events.iter().any(|event| matches!(
        event,
        kani_wm::ProviderEvent::WindowUpsert { window } if window.id == "0x777" && window.workspace.as_deref() == Some("2")
    )));
    assert_eq!(
        state.windows.iter().find(|w| w.id == "0x777").unwrap().screen.as_deref(),
        Some("HDMI-A-1")
    );

    let events = map_hyprland_event(
        &mut state,
        &HyprlandEvent::CloseWindow {
            address: "0x777".into(),
        },
    );
    assert!(events
        .iter()
        .any(|event| matches!(event, kani_wm::ProviderEvent::WindowRemove { id } if id == "0x777")));
    assert!(state.windows.iter().all(|w| w.id != "0x777"));

    // Closing the focused window clears focused_window.
    map_hyprland_event(
        &mut state,
        &HyprlandEvent::CloseWindow {
            address: "0xabc".into(),
        },
    );
    assert!(state.focus.focused_window.is_none());

    // Urgent marks both the window and its workspace.
    map_hyprland_event(
        &mut state,
        &HyprlandEvent::Urgent {
            address: "0xdef".into(),
        },
    );
    assert!(state.windows.iter().find(|w| w.id == "0xdef").unwrap().urgent);
    assert!(state.windowsets.iter().find(|ws| ws.id == "2").unwrap().urgent);

    // Title/floating/fullscreen deltas.
    let events = map_hyprland_event(
        &mut state,
        &HyprlandEvent::WindowTitleV2 {
            address: "0xdef".into(),
            title: "New Terminal".into(),
        },
    );
    assert!(events.iter().any(|event| matches!(
        event,
        kani_wm::ProviderEvent::WindowUpsert { window } if window.title == "New Terminal"
    )));
    let events = map_hyprland_event(
        &mut state,
        &HyprlandEvent::ChangeFloatingMode {
            address: "0xdef".into(),
            floating: false,
        },
    );
    assert!(events.iter().any(|event| matches!(
        event,
        kani_wm::ProviderEvent::WindowUpsert { window } if !window.floating
    )));

    // Rename workspace rekeys windows.
    let events = map_hyprland_event(
        &mut state,
        &HyprlandEvent::RenameWorkspace {
            id: 3,
            name: "web".into(),
        },
    );
    assert!(events
        .iter()
        .any(|event| matches!(event, kani_wm::ProviderEvent::WorkspaceRemove { id } if id == "3")));
    assert!(events.iter().any(|event| matches!(
        event,
        kani_wm::ProviderEvent::WorkspaceUpsert { workspace } if workspace.id == "web"
    )));
    assert!(state.windowsets.iter().any(|ws| ws.id == "web" && ws.name == "web"));

    // Destroy workspace removes it.
    let events = map_hyprland_event(
        &mut state,
        &HyprlandEvent::DestroyWorkspace { name: "web".into() },
    );
    assert!(events
        .iter()
        .any(|event| matches!(event, kani_wm::ProviderEvent::WorkspaceRemove { id } if id == "web")));
    assert!(state.windowsets.iter().all(|ws| ws.id != "web"));

    // Monitor/workspace creation events require a resync.
    for event in [
        HyprlandEvent::MonitorAdded { monitor: "DP-2".into() },
        HyprlandEvent::MonitorRemoved { monitor: "DP-2".into() },
        HyprlandEvent::CreateWorkspace { name: "9".into() },
        HyprlandEvent::DestroyWorkspace { name: "missing".into() },
        HyprlandEvent::ActiveSpecial {
            workspace: "special:magic".into(),
            monitor: "DP-1".into(),
        },
    ] {
        assert_eq!(
            map_hyprland_event(&mut state, &event),
            vec![kani_wm::ProviderEvent::ResyncRequired]
        );
    }

    // Unknown events are ignored.
    assert!(map_hyprland_event(
        &mut state,
        &HyprlandEvent::Unknown {
            name: "screencast".into(),
            data: "0,1".into()
        }
    )
    .is_empty());
}

#[test]
fn encodes_dispatch_commands() {
    let state = demo_state();
    assert_eq!(
        encode_dispatch_commands(
            &state,
            &WmCommand::Activate { workspace: "3".into() }
        )
        .unwrap(),
        vec!["dispatch workspace 3"]
    );
    assert_eq!(
        encode_dispatch_commands(
            &state,
            &WmCommand::AssignProjection {
                workspace: "1".into(),
                projection: "monitor:HDMI-A-1".into()
            }
        )
        .unwrap(),
        vec!["dispatch moveworkspace 1 HDMI-A-1"]
    );
    assert_eq!(
        encode_dispatch_commands(
            &state,
            &WmCommand::Create {
                name: "5".into(),
                projection: Some("monitor:DP-1".into())
            }
        )
        .unwrap(),
        vec!["dispatch workspace 5", "dispatch moveworkspace 5 DP-1"]
    );
    assert_eq!(
        encode_dispatch_commands(
            &state,
            &WmCommand::Rename {
                workspace: "1".into(),
                name: "web".into()
            }
        )
        .unwrap(),
        vec!["dispatch renameworkspace 1 web"]
    );
    assert!(matches!(
        encode_dispatch_commands(
            &state,
            &WmCommand::Deactivate { workspace: "1".into() }
        ),
        Err(WmError::Unsupported(_))
    ));
    assert!(matches!(
        encode_dispatch_commands(&state, &WmCommand::Remove { workspace: "1".into() }),
        Err(WmError::Unsupported(_))
    ));
}

#[derive(Default)]
struct MockHyprland {
    responses: HashMap<String, String>,
    event_lines: VecDeque<String>,
    requests: Vec<String>,
    fail_dispatch_response: bool,
}

impl HyprlandTransport for MockHyprland {
    fn request(&mut self, command: &str) -> kani_wm::Result<String> {
        self.requests.push(command.to_string());
        if command.starts_with("dispatch") && self.fail_dispatch_response {
            return Ok("Invalid dispatcher\n".to_string());
        }
        Ok(self
            .responses
            .get(command)
            .cloned()
            .unwrap_or_else(|| "ok\n".to_string()))
    }

    fn read_event_line(&mut self) -> kani_wm::Result<Option<String>> {
        Ok(self.event_lines.pop_front())
    }
}

#[test]
fn provider_with_mock_transport_snapshot_poll_and_dispatch() {
    let mut mock = MockHyprland::default();
    mock.responses.insert("j/monitors".into(), MONITORS.into());
    mock.responses.insert("j/workspaces".into(), WORKSPACES.into());
    mock.responses.insert("j/clients".into(), CLIENTS.into());
    mock.responses
        .insert("j/activewindow".into(), ACTIVE_WINDOW.into());
    mock.event_lines.push_back("workspace>>3".into());
    mock.event_lines
        .push_back("openwindow>>0x888,3,kitty,Kitty".into());
    mock.event_lines.push_back("unknown>>ignored".into());
    mock.event_lines.push_back("malformed".into());

    let mut provider = HyprlandProvider::from_transport(Box::new(mock));
    assert_eq!(provider.kind(), ProviderKind::Hyprland);
    assert!(provider.capabilities().activate);
    assert!(provider.capabilities().set_projection);
    assert!(!provider.capabilities().deactivate);

    let snapshot = provider.snapshot().unwrap();
    assert_eq!(snapshot, demo_state());
    assert_eq!(provider.state(), &snapshot);

    let events = provider.poll_events().unwrap();
    assert!(events.iter().any(|event| matches!(
        event,
        kani_wm::ProviderEvent::FocusChanged { focus } if focus.focused_workspace.as_deref() == Some("3")
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        kani_wm::ProviderEvent::WindowUpsert { window } if window.id == "0x888"
    )));

    provider
        .dispatch(&WmCommand::Activate { workspace: "3".into() })
        .unwrap();
    assert_eq!(provider.state().windowsets.iter().any(|ws| ws.id == "3"), true);
}

#[test]
fn provider_reports_rejected_dispatch_response() {
    let mut mock = MockHyprland::default();
    mock.responses.insert("j/monitors".into(), MONITORS.into());
    mock.responses.insert("j/workspaces".into(), WORKSPACES.into());
    mock.responses.insert("j/clients".into(), CLIENTS.into());
    mock.responses
        .insert("j/activewindow".into(), ACTIVE_WINDOW.into());
    mock.fail_dispatch_response = true;
    let mut provider = HyprlandProvider::new(Box::new(mock));
    provider.snapshot().unwrap();
    let error = provider
        .dispatch(&WmCommand::Activate { workspace: "3".into() })
        .unwrap_err();
    assert!(matches!(error, WmError::CommandFailed(_)));
}

#[test]
fn hyprland_path_resolution() {
    let env = WmEnvironment::from_pairs([
        ("HYPRLAND_INSTANCE_SIGNATURE", "sig"),
        ("XDG_RUNTIME_DIR", "/run/user/1000"),
    ]);
    let candidates = HyprlandPaths::candidates(&env);
    assert_eq!(candidates.len(), 2);
    assert_eq!(
        candidates[0].request_socket,
        Path::new("/run/user/1000/hypr/sig/.socket.sock")
    );
    assert_eq!(
        candidates[0].event_socket,
        Path::new("/run/user/1000/hypr/sig/.socket2.sock")
    );
    assert_eq!(
        candidates[1].request_socket,
        Path::new("/tmp/hypr/sig/.socket.sock")
    );
    let no_xdg = WmEnvironment::from_pairs([("HYPRLAND_INSTANCE_SIGNATURE", "sig")]);
    assert_eq!(HyprlandPaths::candidates(&no_xdg).len(), 1);
    assert_eq!(
        HyprlandPaths::from_environment(&no_xdg)
            .unwrap()
            .request_socket,
        Path::new("/tmp/hypr/sig/.socket.sock")
    );
    assert!(HyprlandPaths::from_environment(&WmEnvironment::default()).is_none());
}

#[test]
fn toplevel_helper_type_checks() {
    // Keep the imported Toplevel type used in public fixtures compile-check.
    let toplevel = Toplevel::new("id", "title");
    assert_eq!(toplevel.id, "id");
}
