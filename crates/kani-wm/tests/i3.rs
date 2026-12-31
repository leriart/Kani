// SPDX-License-Identifier: AGPL-3.0-only
use std::collections::{HashMap, VecDeque};

use kani_wm::model::{Toplevel, Windowset};
use kani_wm::provider::{ProviderEvent, ProviderKind, WmCommand, WmProvider};
use kani_wm::providers::i3::{
    decode_frame, encode_commands, encode_message, encode_raw, parse_event, parse_outputs,
    parse_tree, parse_version, parse_workspaces, snapshot_from_json, I3Event, I3EventType,
    I3Message, I3MessageDecoder, I3MessageType, I3Provider, I3Transport, I3Version,
    I3WorkspaceChange, I3_EVENT_BIT, I3_IPC_MAX_PAYLOAD,
};
use kani_wm::WmError;

const WORKSPACES: &str = r#"[
  {"num": 1, "name": "1:web", "visible": false, "focused": false, "urgent": false, "output": "DP-1", "id": 101},
  {"num": 2, "name": "2:code", "visible": true, "focused": true, "urgent": true, "output": "DP-1", "id": 102},
  {"num": 3, "name": "3:chat", "visible": true, "focused": false, "urgent": false, "output": "HDMI-A-1", "id": 103}
]"#;

const OUTPUTS: &str = r#"[
  {"name": "DP-1", "active": true, "primary": true, "rect": {"x": 0, "y": 0, "width": 1920, "height": 1080}},
  {"name": "HDMI-A-1", "active": true, "primary": false, "rect": {"x": 1920, "y": 0, "width": 2560, "height": 1440}, "scale": 1.5},
  {"name": "DP-2", "active": false, "primary": false, "rect": {"x": 0, "y": 0, "width": 1, "height": 1}}
]"#;

const TREE: &str = r#"{
  "id": 1,
  "type": "root",
  "name": "root",
  "nodes": [
    {
      "id": 2,
      "type": "output",
      "name": "DP-1",
      "nodes": [
        {
          "id": 101,
          "type": "workspace",
          "name": "1:web",
          "output": "DP-1",
          "nodes": [
            {
              "id": 20,
              "type": "con",
              "name": "1:web",
              "nodes": [
                {
                  "id": 1000,
                  "type": "con",
                  "name": "Slack",
                  "app_id": "slack",
                  "pid": 4242,
                  "output": "DP-1",
                  "rect": {"x": 0, "y": 0, "width": 960, "height": 1080},
                  "focused": false,
                  "urgent": false
                }
              ]
            }
          ]
        },
        {
          "id": 102,
          "type": "workspace",
          "name": "2:code",
          "output": "DP-1",
          "nodes": [
            {
              "id": 1001,
              "type": "con",
              "name": "main.rs - nvim",
              "app_id": "kitty",
              "pid": 5555,
              "output": "DP-1",
              "rect": {"x": 960, "y": 0, "width": 960, "height": 1080},
              "focused": true,
              "urgent": false
            }
          ],
          "floating_nodes": [
            {
              "id": 12,
              "type": "floating_con",
              "name": null,
              "nodes": [
                {
                  "id": 1002,
                  "type": "con",
                  "name": "pavucontrol",
                  "app_id": "pavucontrol",
                  "pid": 6666,
                  "output": "DP-1",
                  "rect": {"x": 100, "y": 100, "width": 400, "height": 300},
                  "focused": false,
                  "urgent": true,
                  "fullscreen_mode": 1
                }
              ]
            }
          ]
        }
      ]
    },
    {
      "id": 3,
      "type": "output",
      "name": "HDMI-A-1",
      "nodes": [
        {
          "id": 103,
          "type": "workspace",
          "name": "3:chat",
          "nodes": [
            {
              "id": 1003,
              "type": "con",
              "name": "Element",
              "window": 12345,
              "window_properties": {"class": "Element", "instance": "element", "title": "Element"},
              "pid": 7777,
              "rect": {"x": 1920, "y": 0, "width": 2560, "height": 1440},
              "focused": false,
              "urgent": false
            }
          ]
        }
      ]
    }
  ]
}"#;

const VERSION: &str = r#"{
  "major": 4,
  "minor": 24,
  "patch": 0,
  "human_readable": "4.24",
  "loaded_config_file_name": "/home/user/.config/i3/config"
}"#;

fn demo_state() -> kani_wm::ProviderSnapshot {
    snapshot_from_json(WORKSPACES, OUTPUTS, TREE).unwrap()
}

#[test]
fn ipc_frame_codec_roundtrip_and_partial_decoder() {
    let encoded = encode_message(I3MessageType::GetWorkspaces, b"");
    assert_eq!(encoded.len(), 14);
    assert_eq!(&encoded[..6], b"i3-ipc");
    assert_eq!(u32::from_ne_bytes(encoded[6..10].try_into().unwrap()), 0);
    assert_eq!(u32::from_ne_bytes(encoded[10..14].try_into().unwrap()), 1);

    let (message, consumed) = decode_frame(&encoded).unwrap().unwrap();
    assert_eq!(message.message_type, 1);
    assert!(message.payload.is_empty());
    assert_eq!(consumed, 14);
    assert!(!message.is_event());

    let command = encode_message(
        I3MessageType::RunCommand,
        b"[\"workspace 2:code\"]",
    );
    // Incomplete frames return None.
    for split in 0..command.len() {
        assert!(decode_frame(&command[..split]).unwrap().is_none());
    }
    let (message, consumed) = decode_frame(&command).unwrap().unwrap();
    assert_eq!(message.message_type, 0);
    assert_eq!(message.payload_str().unwrap(), "[\"workspace 2:code\"]");
    assert_eq!(consumed, command.len());

    // Bad magic and oversized payloads are protocol errors.
    let mut bad = encoded.clone();
    bad[0] = b'x';
    assert!(matches!(decode_frame(&bad), Err(WmError::Protocol(_))));
    let mut oversized = Vec::new();
    oversized.extend_from_slice(b"i3-ipc");
    oversized.extend_from_slice(&((I3_IPC_MAX_PAYLOAD + 1) as u32).to_ne_bytes());
    oversized.extend_from_slice(&1u32.to_ne_bytes());
    oversized.extend_from_slice(&[0u8; 8]);
    assert!(matches!(decode_frame(&oversized), Err(WmError::Protocol(_))));

    // Incremental decoder handles byte-by-byte fragmentation and coalescing.
    let mut decoder = I3MessageDecoder::new();
    let second = encode_raw(I3EventType::Tick.event_wire(), b"\"tick\"");
    let mut combined = Vec::new();
    combined.extend_from_slice(&command);
    combined.extend_from_slice(&second);
    let mut messages = Vec::new();
    for byte in combined {
        decoder.feed(&[byte]);
        while let Some(message) = decoder.next_message().unwrap() {
            messages.push(message);
        }
    }
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0], I3Message {
        message_type: 0,
        payload: b"[\"workspace 2:code\"]".to_vec()
    });
    assert!(messages[1].is_event());
    assert_eq!(messages[1].event_type(), Some(I3EventType::Tick));
    assert_eq!(decoder.buffered_len(), 0);
}

#[test]
fn parses_workspaces_outputs_tree_and_version() {
    let workspaces = parse_workspaces(WORKSPACES).unwrap();
    assert_eq!(workspaces.len(), 3);
    let ws1 = workspaces.iter().find(|ws| ws.id == "101").unwrap();
    assert_eq!(ws1.name, "1:web");
    assert_eq!(ws1.coordinates, vec![1]);
    assert!(!ws1.active);
    assert_eq!(ws1.projection.as_deref(), Some("output:DP-1"));
    assert!(ws1.can_activate && !ws1.can_deactivate && !ws1.can_remove && ws1.can_set_projection);
    let ws2 = workspaces.iter().find(|ws| ws.id == "102").unwrap();
    assert!(ws2.active && ws2.urgent);
    let ws3 = workspaces.iter().find(|ws| ws.id == "103").unwrap();
    assert!(ws3.active);
    assert_eq!(ws3.projection.as_deref(), Some("output:HDMI-A-1"));

    let screens = parse_outputs(OUTPUTS).unwrap();
    assert_eq!(screens.len(), 2, "inactive DP-2 is filtered out");
    assert_eq!(screens[0].name, "DP-1");
    assert!(screens[0].primary);
    assert_eq!((screens[0].width, screens[0].height), (1920, 1080));
    assert_eq!((screens[0].x, screens[0].y), (0, 0));
    assert_eq!(screens[1].name, "HDMI-A-1");
    assert_eq!(screens[1].scale, 1.5);
    assert_eq!((screens[1].x, screens[1].width), (1920, 2560));

    let windows = parse_tree(TREE).unwrap();
    assert_eq!(windows.len(), 4);
    let slack = windows.iter().find(|w| w.id == "1000").unwrap();
    assert_eq!(slack.title, "Slack");
    assert_eq!(slack.app_id, "slack");
    assert_eq!(slack.workspace.as_deref(), Some("101"));
    assert_eq!(slack.screen.as_deref(), Some("DP-1"));
    assert!(!slack.floating);
    let nvim = windows.iter().find(|w| w.id == "1001").unwrap();
    assert!(nvim.focused);
    assert_eq!(nvim.workspace.as_deref(), Some("102"));
    let popup = windows.iter().find(|w| w.id == "1002").unwrap();
    assert!(popup.floating);
    assert!(popup.fullscreen);
    assert!(popup.urgent);
    assert_eq!(popup.screen.as_deref(), Some("DP-1"));
    let element = windows.iter().find(|w| w.id == "1003").unwrap();
    assert_eq!(element.title, "Element");
    assert_eq!(element.app_id, "Element");
    assert_eq!(element.workspace.as_deref(), Some("103"));
    assert_eq!(element.screen.as_deref(), Some("HDMI-A-1"));

    let version = parse_version(VERSION).unwrap();
    assert_eq!(version, I3Version {
        major: 4,
        minor: 24,
        patch: 0,
        human_readable: "4.24".into(),
        loaded_config_file_name: Some("/home/user/.config/i3/config".into()),
    });
}

#[test]
fn maps_snapshot_with_focus_projections_and_windows() {
    let snapshot = demo_state();
    assert_eq!(snapshot.screens.len(), 2);
    assert_eq!(snapshot.projections.len(), 2);
    assert_eq!(snapshot.projections[0].id, "output:DP-1");
    assert_eq!(snapshot.projections[0].screens, vec!["DP-1"]);
    assert_eq!(snapshot.projections[1].id, "output:HDMI-A-1");
    assert_eq!(snapshot.windowsets.len(), 3);
    assert_eq!(snapshot.windows.len(), 4);
    assert_eq!(snapshot.focus.focused_workspace.as_deref(), Some("102"));
    assert_eq!(snapshot.focus.focused_screen.as_deref(), Some("DP-1"));
    assert_eq!(snapshot.focus.focused_window.as_deref(), Some("1001"));
}

fn event_message(event_type: I3EventType, json: &str) -> I3Message {
    I3Message {
        message_type: event_type.event_wire(),
        payload: json.as_bytes().to_vec(),
    }
}

#[test]
fn parses_event_messages() {
    let workspace_event = event_message(
        I3EventType::Workspace,
        r#"{
          "change": "focus",
          "current": {"num": 3, "name": "3:chat", "visible": true, "focused": true, "urgent": false, "output": "HDMI-A-1", "id": 103},
          "old": {"num": 2, "name": "2:code", "visible": false, "focused": false, "urgent": true, "output": "DP-1", "id": 102}
        }"#,
    );
    let parsed = parse_event(&workspace_event).unwrap();
    match parsed {
        I3Event::Workspace {
            change,
            current,
            old,
            focused,
        } => {
            assert_eq!(change, I3WorkspaceChange::Focus);
            assert!(focused);
            let current = current.unwrap();
            assert_eq!(current.id, "103");
            assert_eq!(current.name, "3:chat");
            assert!(current.active);
            let old = old.unwrap();
            assert_eq!(old.id, "102");
            assert!(!old.active);
            assert!(old.urgent);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    let urgent = parse_event(&event_message(
        I3EventType::Workspace,
        r#"{"change":"urgent","current":{"num":2,"name":"2:code","visible":true,"focused":true,"urgent":true,"output":"DP-1","id":102}}"#,
    ))
    .unwrap();
    assert!(matches!(
        urgent,
        I3Event::Workspace {
            change: I3WorkspaceChange::Urgent,
            focused: true,
            ..
        }
    ));

    let init = parse_event(&event_message(
        I3EventType::Workspace,
        r#"{"change":"init","current":{"num":4,"name":"4","visible":false,"focused":false,"output":"DP-1","id":104}}"#,
    ))
    .unwrap();
    assert!(matches!(
        init,
        I3Event::Workspace {
            change: I3WorkspaceChange::Init,
            focused: false,
            ..
        }
    ));

    let empty = parse_event(&event_message(
        I3EventType::Workspace,
        r#"{"change":"empty","current":null,"old":{"num":4,"name":"4","visible":false,"focused":false,"output":"DP-1","id":104}}"#,
    ))
    .unwrap();
    assert!(matches!(
        empty,
        I3Event::Workspace {
            change: I3WorkspaceChange::Empty,
            current: None,
            ..
        }
    ));

    let output = parse_event(&event_message(
        I3EventType::Output,
        r#"{"change":"unspecified"}"#,
    ))
    .unwrap();
    assert_eq!(output, I3Event::Output { change: "unspecified".into() });

    let window = parse_event(&event_message(
        I3EventType::Window,
        r#"{"change":"new","container":{"id":1005,"type":"con","name":"Foo","app_id":"foo","pid":11,"rect":{"x":1,"y":2,"width":300,"height":200},"focused":true,"output":"DP-1"}}"#,
    ))
    .unwrap();
    match window {
        I3Event::Window { change, container } => {
            assert_eq!(change, "new");
            let container = container.unwrap();
            assert_eq!(container.id, "1005");
            assert_eq!(container.title, "Foo");
            assert_eq!(container.app_id, "foo");
            assert_eq!((container.x, container.y, container.width, container.height), (1, 2, 300, 200));
            assert!(container.focused);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    assert_eq!(
        parse_event(&event_message(I3EventType::Mode, r#"{"change":"default"}"#)).unwrap(),
        I3Event::Mode { change: "default".into() }
    );
    assert_eq!(
        parse_event(&event_message(I3EventType::BarConfigUpdate, r#"{"id":"bar-0"}"#)).unwrap(),
        I3Event::BarConfigUpdate { id: "bar-0".into() }
    );
    assert_eq!(
        parse_event(&event_message(I3EventType::Binding, r#"{"change":"run"}"#)).unwrap(),
        I3Event::Binding { change: "run".into() }
    );
    assert_eq!(
        parse_event(&event_message(I3EventType::Shutdown, r#"{"change":"exit"}"#)).unwrap(),
        I3Event::Shutdown { change: "exit".into() }
    );
    assert_eq!(
        parse_event(&event_message(I3EventType::Tick, r#""hello""#)).unwrap(),
        I3Event::Tick { first: false, payload: "hello".into() }
    );
    assert_eq!(
        parse_event(&event_message(
            I3EventType::Tick,
            r#"{"first":true,"payload":"manual"}"#
        ))
        .unwrap(),
        I3Event::Tick { first: true, payload: "manual".into() }
    );
    assert_eq!(
        parse_event(&I3Message {
            message_type: I3_EVENT_BIT | 99,
            payload: b"{}".to_vec()
        })
        .unwrap(),
        I3Event::Unknown { event_type: I3_EVENT_BIT | 99 }
    );
    assert!(matches!(
        parse_event(&I3Message {
            message_type: I3MessageType::GetWorkspaces.wire(),
            payload: b"[]".to_vec()
        }),
        Err(WmError::Protocol(_))
    ));
}

#[test]
fn maps_i3_events_to_provider_events() {
    let mut state = demo_state();

    // Focus change: current focused workspace active, old workspace inactive.
    let current = Windowset::new("103", "3:chat")
        .with_coordinates(vec![3])
        .with_active(true)
        .with_projection("output:HDMI-A-1")
        .with_capabilities(true, false, false, true);
    let old = Windowset::new("102", "2:code")
        .with_coordinates(vec![2])
        .with_projection("output:DP-1")
        .with_urgent(true)
        .with_capabilities(true, false, false, true);
    let events = kani_wm::providers::i3::map_i3_event(
        &mut state,
        &I3Event::Workspace {
            change: I3WorkspaceChange::Focus,
            current: Some(current),
            old: Some(old),
            focused: true,
        },
    );
    assert!(events.iter().any(|event| matches!(
        event,
        ProviderEvent::WorkspaceUpsert { workspace } if workspace.id == "103" && workspace.active
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        ProviderEvent::WorkspaceUpsert { workspace } if workspace.id == "102" && !workspace.active
    )));
    assert!(events
        .iter()
        .any(|event| matches!(event, ProviderEvent::FocusChanged { .. })));
    assert_eq!(state.focus.focused_workspace.as_deref(), Some("103"));
    assert_eq!(state.focus.focused_screen.as_deref(), Some("HDMI-A-1"));

    // Rename: old id removed, current name updated.
    let current = Windowset::new("103", "3:renamed")
        .with_coordinates(vec![3])
        .with_active(true)
        .with_projection("output:HDMI-A-1")
        .with_capabilities(true, false, false, true);
    let old = Windowset::new("103", "3:chat")
        .with_coordinates(vec![3])
        .with_active(true)
        .with_projection("output:HDMI-A-1")
        .with_capabilities(true, false, false, true);
    let events = kani_wm::providers::i3::map_i3_event(
        &mut state,
        &I3Event::Workspace {
            change: I3WorkspaceChange::Rename,
            current: Some(current),
            old: Some(old),
            focused: true,
        },
    );
    assert!(events
        .iter()
        .any(|event| matches!(event, ProviderEvent::WorkspaceRemove { id } if id == "103")));
    assert!(events.iter().any(|event| matches!(
        event,
        ProviderEvent::WorkspaceUpsert { workspace } if workspace.id == "103" && workspace.name == "3:renamed"
    )));
    assert_eq!(state.windowsets.iter().find(|ws| ws.id == "103").unwrap().name, "3:renamed");

    // Empty: workspace removed and focus cleared if it was focused.
    let mut state2 = demo_state();
    let old_focused = state2
        .windowsets
        .iter()
        .find(|ws| ws.id == "102")
        .unwrap()
        .clone();
    let events = kani_wm::providers::i3::map_i3_event(
        &mut state2,
        &I3Event::Workspace {
            change: I3WorkspaceChange::Empty,
            current: None,
            old: Some(old_focused),
            focused: false,
        },
    );
    assert!(events
        .iter()
        .any(|event| matches!(event, ProviderEvent::WorkspaceRemove { id } if id == "102")));
    assert!(state2.windowsets.iter().all(|ws| ws.id != "102"));
    assert!(state2.focus.focused_workspace.is_none());

    // Output/Window/Shutdown need a resync.
    for event in [
        I3Event::Output { change: "unspecified".into() },
        I3Event::Window { change: "new".into(), container: Some(Toplevel::new("1", "x")) },
        I3Event::Shutdown { change: "exit".into() },
    ] {
        assert_eq!(
            kani_wm::providers::i3::map_i3_event(&mut state, &event),
            vec![ProviderEvent::ResyncRequired]
        );
    }
    // Mode/BarConfig/Binding/Tick/Unknown are ignored.
    for event in [
        I3Event::Mode { change: "default".into() },
        I3Event::BarConfigUpdate { id: "bar-0".into() },
        I3Event::Binding { change: "run".into() },
        I3Event::Tick { first: false, payload: "x".into() },
        I3Event::Unknown { event_type: 1 },
    ] {
        assert!(kani_wm::providers::i3::map_i3_event(&mut state, &event).is_empty());
    }
}

#[test]
fn encodes_i3_commands_and_quotes_names() {
    let state = demo_state();
    assert_eq!(
        encode_commands(&state, &WmCommand::Activate { workspace: "102".into() }).unwrap(),
        vec!["workspace 2:code"]
    );
    assert_eq!(
        encode_commands(
            &state,
            &WmCommand::Activate { workspace: "my ws".into() }
        )
        .unwrap(),
        vec!["workspace \"my ws\""]
    );
    assert_eq!(
        encode_commands(
            &state,
            &WmCommand::AssignProjection {
                workspace: "101".into(),
                projection: "output:HDMI-A-1".into()
            }
        )
        .unwrap(),
        vec!["workspace 1:web; move workspace to output HDMI-A-1"]
    );
    assert_eq!(
        encode_commands(
            &state,
            &WmCommand::Create {
                name: "4 dev".into(),
                projection: Some("output:HDMI-A-1".into())
            }
        )
        .unwrap(),
        vec!["workspace \"4 dev\"; move workspace to output HDMI-A-1"]
    );
    assert_eq!(
        encode_commands(
            &state,
            &WmCommand::Rename {
                workspace: "101".into(),
                name: "web new".into()
            }
        )
        .unwrap(),
        vec!["rename workspace 1:web to \"web new\""]
    );
    assert!(matches!(
        encode_commands(&state, &WmCommand::Deactivate { workspace: "101".into() }),
        Err(WmError::Unsupported(_))
    ));
    assert!(matches!(
        encode_commands(&state, &WmCommand::Remove { workspace: "101".into() }),
        Err(WmError::Unsupported(_))
    ));
}

#[derive(Default)]
struct MockI3 {
    replies: HashMap<u32, Vec<u8>>,
    requests: Vec<(u32, Vec<u8>)>,
    events: VecDeque<I3Message>,
    subscribed: Vec<String>,
    reject_command: bool,
}

impl I3Transport for MockI3 {
    fn request(&mut self, kind: I3MessageType, payload: &[u8]) -> kani_wm::Result<Vec<u8>> {
        self.requests.push((kind.wire(), payload.to_vec()));
        if kind == I3MessageType::RunCommand {
            return if self.reject_command {
                Ok(br#"[{"success":false,"error":"bad command"}]"#.to_vec())
            } else {
                Ok(br#"[{"success":true}]"#.to_vec())
            };
        }
        self.replies
            .get(&kind.wire())
            .cloned()
            .ok_or_else(|| WmError::Io(format!("no mock reply for {}", kind.wire())))
    }

    fn poll_event(&mut self) -> kani_wm::Result<Option<I3Message>> {
        Ok(self.events.pop_front())
    }

    fn subscribe(&mut self, events: &[&str]) -> kani_wm::Result<()> {
        self.subscribed = events.iter().map(|s| s.to_string()).collect();
        Ok(())
    }
}

#[test]
fn provider_with_mock_transport_snapshot_poll_and_dispatch() {
    let mut mock = MockI3::default();
    mock.replies
        .insert(I3MessageType::GetWorkspaces.wire(), WORKSPACES.as_bytes().to_vec());
    mock.replies
        .insert(I3MessageType::GetOutputs.wire(), OUTPUTS.as_bytes().to_vec());
    mock.replies
        .insert(I3MessageType::GetTree.wire(), TREE.as_bytes().to_vec());
    mock.replies
        .insert(I3MessageType::GetVersion.wire(), VERSION.as_bytes().to_vec());
    mock.events.push_back(event_message(
        I3EventType::Workspace,
        r#"{"change":"focus","current":{"num":3,"name":"3:chat","visible":true,"focused":true,"output":"HDMI-A-1","id":103},"old":{"num":2,"name":"2:code","visible":false,"focused":false,"output":"DP-1","id":102}}"#,
    ));

    let mut provider = I3Provider::from_transport(Box::new(mock));
    assert_eq!(provider.kind(), ProviderKind::I3);
    assert!(provider.capabilities().activate);
    assert!(provider.capabilities().rename);
    assert!(!provider.capabilities().remove);

    let snapshot = provider.snapshot().unwrap();
    assert_eq!(snapshot, demo_state());
    assert_eq!(provider.version().unwrap().major, 4);
    assert_eq!(provider.state(), &snapshot);

    let events = provider.poll_events().unwrap();
    assert!(events.iter().any(|event| matches!(
        event,
        ProviderEvent::FocusChanged { focus } if focus.focused_workspace.as_deref() == Some("103")
    )));
    assert_eq!(provider.state().focus.focused_screen.as_deref(), Some("HDMI-A-1"));

    provider
        .dispatch(&WmCommand::Activate { workspace: "102".into() })
        .unwrap();
}

#[test]
fn provider_sends_encoded_run_command_and_surfaces_rejection() {
    // We cannot inspect the mock after moving it into the provider; wrap it
    // with a shared log instead.
    use std::cell::RefCell;
    use std::rc::Rc;

    struct SharedMock {
        inner: MockI3,
        log: Rc<RefCell<Vec<(u32, Vec<u8>)>>>,
        reject: bool,
    }
    impl I3Transport for SharedMock {
        fn request(&mut self, kind: I3MessageType, payload: &[u8]) -> kani_wm::Result<Vec<u8>> {
            self.log.borrow_mut().push((kind.wire(), payload.to_vec()));
            self.inner.reject_command = self.reject;
            self.inner.request(kind, payload)
        }
        fn poll_event(&mut self) -> kani_wm::Result<Option<I3Message>> {
            self.inner.poll_event()
        }
        fn subscribe(&mut self, events: &[&str]) -> kani_wm::Result<()> {
            self.inner.subscribe(events)
        }
    }

    let log = Rc::new(RefCell::new(Vec::new()));
    let mut inner = MockI3::default();
    inner
        .replies
        .insert(I3MessageType::GetWorkspaces.wire(), WORKSPACES.as_bytes().to_vec());
    inner
        .replies
        .insert(I3MessageType::GetOutputs.wire(), OUTPUTS.as_bytes().to_vec());
    inner
        .replies
        .insert(I3MessageType::GetTree.wire(), TREE.as_bytes().to_vec());
    inner
        .replies
        .insert(I3MessageType::GetVersion.wire(), VERSION.as_bytes().to_vec());
    let mut provider = I3Provider::new(Box::new(SharedMock {
        inner,
        log: log.clone(),
        reject: false,
    }));
    provider.snapshot().unwrap();
    log.borrow_mut().clear();
    provider
        .dispatch(&WmCommand::Activate { workspace: "102".into() })
        .unwrap();
    {
        let requests = log.borrow();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].0, I3MessageType::RunCommand.wire());
        let commands: Vec<String> = serde_json::from_slice(&requests[0].1).unwrap();
        assert_eq!(commands, vec!["workspace 2:code"]);
    }

    // Rejected command surfaces as CommandFailed.
    let log2 = Rc::new(RefCell::new(Vec::new()));
    let mut inner2 = MockI3::default();
    inner2
        .replies
        .insert(I3MessageType::GetWorkspaces.wire(), WORKSPACES.as_bytes().to_vec());
    inner2
        .replies
        .insert(I3MessageType::GetOutputs.wire(), OUTPUTS.as_bytes().to_vec());
    inner2
        .replies
        .insert(I3MessageType::GetTree.wire(), TREE.as_bytes().to_vec());
    inner2
        .replies
        .insert(I3MessageType::GetVersion.wire(), VERSION.as_bytes().to_vec());
    let mut rejecting = I3Provider::new(Box::new(SharedMock {
        inner: inner2,
        log: log2,
        reject: true,
    }));
    rejecting.snapshot().unwrap();
    let error = rejecting
        .dispatch(&WmCommand::Activate { workspace: "102".into() })
        .unwrap_err();
    assert!(matches!(error, WmError::CommandFailed(_)));
}

#[test]
fn snapshot_focus_without_focused_flag_uses_active_workspace() {
    let workspaces = r#"[
      {"num": 1, "name": "1", "visible": true, "focused": false, "output": "DP-1", "id": 1}
    ]"#;
    let snapshot = snapshot_from_json(workspaces, OUTPUTS, TREE).unwrap();
    assert_eq!(snapshot.focus.focused_workspace.as_deref(), Some("1"));
    assert_eq!(snapshot.focus.focused_screen.as_deref(), Some("DP-1"));
}
