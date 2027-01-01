// SPDX-License-Identifier: AGPL-3.0-only
//! Live-socket entry-point tests using temporary Unix sockets and tiny
//! synthetic IPC servers. No real compositor/session socket is touched.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use kani_wm::model::Screen;
use kani_wm::provider::{ProviderKind, WmCommand, WmProvider};
use kani_wm::providers::hyprland::HyprlandProvider;
use kani_wm::providers::i3::{encode_message, I3MessageType, I3Provider};
use kani_wm::providers::niri::NiriProvider;
use kani_wm::providers::ext_workspace::{
    ExtWorkspaceEvent, ExtWorkspaceProvider, EXT_WORKSPACE_CAPABILITY_ACTIVATE,
    EXT_WORKSPACE_STATE_ACTIVE,
};
use kani_wm::registry::WmEnvironment;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "kani-wm-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn read_i3_frame(stream: &mut UnixStream) -> (u32, Vec<u8>) {
    let mut header = [0u8; 14];
    stream.read_exact(&mut header).expect("i3 header");
    assert_eq!(&header[..6], b"i3-ipc");
    let length = u32::from_ne_bytes([header[6], header[7], header[8], header[9]]) as usize;
    let kind = u32::from_ne_bytes([header[10], header[11], header[12], header[13]]);
    let mut payload = vec![0u8; length];
    stream.read_exact(&mut payload).expect("i3 payload");
    (kind, payload)
}

#[test]
fn hyprland_connect_socket_snapshot_dispatch_and_events() {
    let dir = TempDir::new("hypr");
    let base = dir.path().join("hypr").join("sig");
    fs::create_dir_all(&base).unwrap();
    let request_path = base.join(".socket.sock");
    let event_path = base.join(".socket2.sock");
    let request_listener = UnixListener::bind(&request_path).unwrap();
    let event_listener = UnixListener::bind(&event_path).unwrap();

    let monitors = r#"[{"id":0,"name":"DP-1","description":"Dell","width":1920,"height":1080,"x":0,"y":0,"scale":1.0,"focused":true,"activeWorkspace":{"id":1,"name":"1"}}]"#;
    let workspaces = r#"[{"id":1,"name":"1","monitor":"DP-1","windows":1,"hasfullscreen":false,"ispersistent":false}]"#;
    let clients = r#"[{"address":"0xabc","mapped":true,"hidden":false,"at":[0,0],"size":[800,600],"workspace":{"id":1,"name":"1"},"monitor":0,"class":"firefox","title":"Firefox","initialClass":"firefox","pid":42,"fullscreen":0,"focusHistoryID":0}]"#;
    let active = r#"{"address":"0xabc","class":"firefox","title":"Firefox"}"#;

    let server = thread::spawn(move || {
        let (mut event_stream, _) = event_listener.accept().unwrap();
        event_stream.write_all(b"workspace>>2\n").unwrap();
        event_stream.flush().unwrap();
        let mut commands = Vec::new();
        for _ in 0..5 {
            let (mut stream, _) = request_listener.accept().unwrap();
            let mut command = String::new();
            stream.read_to_string(&mut command).unwrap();
            commands.push(command.clone());
            let response = match command.as_str() {
                "j/monitors" => monitors,
                "j/workspaces" => workspaces,
                "j/clients" => clients,
                "j/activewindow" => active,
                _ if command.starts_with("dispatch workspace") => "ok",
                _ => "ok",
            };
            stream.write_all(response.as_bytes()).unwrap();
            stream.flush().unwrap();
        }
        commands
    });

    let env = WmEnvironment {
        hyprland_instance_signature: Some("sig".into()),
        xdg_runtime_dir: Some(dir.path().to_string_lossy().to_string()),
        ..WmEnvironment::default()
    };
    let mut provider = HyprlandProvider::connect(&env).expect("connect to mock Hyprland");
    assert_eq!(provider.kind(), ProviderKind::Hyprland);
    let snapshot = provider.snapshot().unwrap();
    assert_eq!(snapshot.screens.len(), 1);
    assert_eq!(snapshot.screens[0].name, "DP-1");
    assert_eq!(snapshot.windowsets.len(), 1);
    assert_eq!(snapshot.windows.len(), 1);
    assert_eq!(snapshot.windows[0].app_id, "firefox");
    assert_eq!(snapshot.focus.focused_window.as_deref(), Some("0xabc"));

    provider
        .dispatch(&WmCommand::Activate {
            workspace: "1".into(),
        })
        .unwrap();
    let events = provider.poll_events().unwrap();
    assert!(
        events.iter().any(|event| matches!(
            event,
            kani_wm::ProviderEvent::WorkspaceActive { id, active: true } if id == "2"
        ) || matches!(event, kani_wm::ProviderEvent::ResyncRequired)),
        "{events:?}"
    );
    let commands = server.join().unwrap();
    assert_eq!(commands.len(), 5);
    assert_eq!(commands[4], "dispatch workspace 1");
}

#[test]
fn i3_connect_socket_snapshot_and_dispatch() {
    let dir = TempDir::new("i3");
    let socket_path = dir.path().join("i3.sock");
    let listener = UnixListener::bind(&socket_path).unwrap();

    let workspaces = r#"[{"num":1,"name":"1:web","visible":true,"focused":true,"urgent":false,"output":"DP-1","id":10}]"#;
    let outputs = r#"[{"name":"DP-1","active":true,"primary":true,"rect":{"x":0,"y":0,"width":1920,"height":1080}}]"#;
    let tree = r#"{"id":1,"type":"root","nodes":[{"id":2,"type":"output","name":"DP-1","nodes":[{"id":10,"type":"workspace","name":"1:web","output":"DP-1","nodes":[{"id":100,"type":"con","name":"Term","app_id":"foot","pid":123,"rect":{"x":0,"y":0,"width":800,"height":600},"focused":true}]}]}]}"#;
    let version = r#"{"major":4,"minor":24,"patch":0,"human_readable":"4.24","loaded_config_file_name":null}"#;

    let server = thread::spawn(move || {
        let (mut request_stream, _) = listener.accept().unwrap();
        let (mut event_stream, _) = listener.accept().unwrap();
        let (kind, _payload) = read_i3_frame(&mut event_stream);
        assert_eq!(kind, I3MessageType::Subscribe.wire());
        event_stream
            .write_all(&encode_message(
                I3MessageType::Subscribe,
                br#"{"success":true}"#,
            ))
            .unwrap();
        event_stream.flush().unwrap();
        let mut seen = Vec::new();
        for _ in 0..5 {
            let (kind, payload) = read_i3_frame(&mut request_stream);
            seen.push(kind);
            let (reply_type, response): (I3MessageType, &str) = match kind {
                1 => (I3MessageType::GetWorkspaces, workspaces),
                3 => (I3MessageType::GetOutputs, outputs),
                4 => (I3MessageType::GetTree, tree),
                7 => (I3MessageType::GetVersion, version),
                0 => {
                    let _ = payload;
                    (I3MessageType::RunCommand, r#"[{"success":true}]"#)
                }
                other => panic!("unexpected i3 request kind {other}"),
            };
            request_stream
                .write_all(&encode_message(reply_type, response.as_bytes()))
                .unwrap();
            request_stream.flush().unwrap();
        }
        seen
    });

    let env = WmEnvironment {
        sway_sock: Some(socket_path.to_string_lossy().to_string()),
        ..WmEnvironment::default()
    };
    let mut provider = I3Provider::connect(&env).expect("connect to mock i3");
    assert_eq!(provider.kind(), ProviderKind::I3);
    let snapshot = provider.snapshot().unwrap();
    assert_eq!(snapshot.screens.len(), 1);
    assert_eq!(snapshot.screens[0].name, "DP-1");
    assert_eq!(snapshot.windowsets[0].id, "10");
    assert_eq!(snapshot.windows.len(), 1);
    assert_eq!(snapshot.windows[0].app_id, "foot");
    assert_eq!(provider.version().unwrap().human_readable, "4.24");

    provider
        .dispatch(&WmCommand::Activate {
            workspace: "10".into(),
        })
        .unwrap();
    let seen = server.join().unwrap();
    assert_eq!(
        seen,
        vec![
            I3MessageType::GetWorkspaces.wire(),
            I3MessageType::GetOutputs.wire(),
            I3MessageType::GetTree.wire(),
            I3MessageType::GetVersion.wire(),
            I3MessageType::RunCommand.wire(),
        ]
    );
}

#[test]
fn niri_connect_socket_snapshot_dispatch_and_events() {
    let dir = TempDir::new("niri");
    let socket_path = dir.path().join("niri.sock");
    let listener = UnixListener::bind(&socket_path).unwrap();

    let outputs = r#"{"Ok":{"Outputs":{"DP-1":{"name":"DP-1","make":"Dell","model":"U2720Q","logical":{"x":0,"y":0,"width":1920,"height":1080,"scale":1.0}}}}}"#;
    let workspaces = r#"{"Ok":{"Workspaces":[{"id":10,"idx":1,"name":"web","output":"DP-1","is_urgent":false,"is_active":true,"is_focused":true,"active_window_id":101}]}}"#;
    let windows = r#"{"Ok":{"Windows":[{"id":101,"title":"Firefox","app_id":"firefox","pid":2001,"workspace_id":10,"is_focused":true,"is_floating":false,"is_urgent":false,"layout":{"window_size":[900,1040],"tile_pos_in_workspace_view":[10.0,20.0]}}]}}"#;

    let server = thread::spawn(move || {
        let (mut request_stream, _) = listener.accept().unwrap();
        let (mut event_stream, _) = listener.accept().unwrap();
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            event_stream.read_exact(&mut byte).unwrap();
            line.push(byte[0]);
            if byte[0] == b'\n' {
                break;
            }
        }
        assert_eq!(String::from_utf8(line).unwrap().trim(), "\"EventStream\"");
        event_stream.write_all(b"{\"Ok\":\"Handled\"}\n").unwrap();
        event_stream
            .write_all(b"{\"WorkspaceUrgencyChanged\":{\"id\":10,\"urgent\":true}}\n")
            .unwrap();
        event_stream.flush().unwrap();

        for _ in 0..4 {
            let mut request = String::new();
            let mut buf = [0u8; 1];
            loop {
                request_stream.read_exact(&mut buf).unwrap();
                request.push(buf[0] as char);
                if buf[0] == b'\n' {
                    break;
                }
            }
            let response = if request.contains("\"Workspaces\"") {
                workspaces
            } else if request.contains("\"Windows\"") {
                windows
            } else if request.contains("\"Outputs\"") {
                outputs
            } else {
                "{\"Ok\":\"Handled\"}"
            };
            request_stream.write_all(response.as_bytes()).unwrap();
            request_stream.write_all(b"\n").unwrap();
            request_stream.flush().unwrap();
        }
    });

    let env = WmEnvironment {
        niri_socket: Some(socket_path.to_string_lossy().to_string()),
        ..WmEnvironment::default()
    };
    let mut provider = NiriProvider::connect(&env).expect("connect to mock niri");
    assert_eq!(provider.kind(), ProviderKind::Niri);
    let snapshot = provider.snapshot().unwrap();
    assert_eq!(snapshot.screens.len(), 1);
    assert_eq!(snapshot.screens[0].name, "DP-1");
    assert_eq!(snapshot.windowsets[0].id, "10");
    assert_eq!(snapshot.windows[0].title, "Firefox");
    provider
        .dispatch(&WmCommand::Rename {
            workspace: "10".into(),
            name: "web2".into(),
        })
        .unwrap();
    let events = provider.poll_events().unwrap();
    assert!(events.iter().any(|event| matches!(
        event,
        kani_wm::ProviderEvent::WorkspaceUpsert { workspace }
            if workspace.id == "10" && workspace.urgent
    )));
    server.join().unwrap();
}

#[test]
fn ext_workspace_connect_synthetic_protocol_messages() {
    let screens = vec![Screen::from_session_fields("DP-1", 1920, 1080, 1.0, true)];
    let mut provider = ExtWorkspaceProvider::connect(screens);
    assert_eq!(provider.kind(), ProviderKind::ExtWorkspace);
    provider
        .push_event(ExtWorkspaceEvent::GroupCreated { handle: 1 })
        .unwrap();
    provider
        .push_event(ExtWorkspaceEvent::GroupOutputEnter {
            handle: 1,
            output: "DP-1".into(),
        })
        .unwrap();
    provider
        .push_event(ExtWorkspaceEvent::WorkspaceCreated { handle: 11 })
        .unwrap();
    provider
        .push_event(ExtWorkspaceEvent::WorkspaceId {
            handle: 11,
            id: "ws-1".into(),
        })
        .unwrap();
    provider
        .push_event(ExtWorkspaceEvent::WorkspaceName {
            handle: 11,
            name: "Main".into(),
        })
        .unwrap();
    provider
        .push_event(ExtWorkspaceEvent::WorkspaceState {
            handle: 11,
            bits: EXT_WORKSPACE_STATE_ACTIVE,
        })
        .unwrap();
    provider
        .push_event(ExtWorkspaceEvent::WorkspaceCapabilities {
            handle: 11,
            bits: EXT_WORKSPACE_CAPABILITY_ACTIVATE,
        })
        .unwrap();
    provider
        .push_event(ExtWorkspaceEvent::GroupWorkspaceEnter {
            group: 1,
            workspace: 11,
        })
        .unwrap();
    provider
        .push_event(ExtWorkspaceEvent::Done)
        .unwrap();
    let events = provider.poll_events().unwrap();
    assert!(matches!(
        events.last(),
        Some(kani_wm::ProviderEvent::Snapshot { snapshot })
            if snapshot.windowsets.len() == 1 && snapshot.windowsets[0].id == "ws-1"
    ));
    provider
        .dispatch(&WmCommand::Activate {
            workspace: "ws-1".into(),
        })
        .unwrap();
    assert_eq!(provider.take_commands().len(), 1);
}
