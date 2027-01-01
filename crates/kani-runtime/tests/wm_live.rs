// SPDX-License-Identifier: AGPL-3.0-only
//! Live-socket tests for the runtime Hyprland/I3/WindowManager/ToplevelManager
//! models using private temporary Unix sockets (no compositor/session).

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use kani_runtime::{Runtime, RuntimeConfig};
use qml_runtime::{ObjectId, QmlValue};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "kani-runtime-wm-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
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

fn accept_until(
    listener: &UnixListener,
    stop: &AtomicBool,
    timeout: Duration,
) -> Option<UnixStream> {
    let deadline = Instant::now() + timeout;
    loop {
        match listener.accept() {
            Ok((stream, _)) => return Some(stream),
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                if stop.load(Ordering::SeqCst) || Instant::now() >= deadline {
                    return None;
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(_) => return None,
        }
    }
}

fn model_values(value: QmlValue) -> Vec<QmlValue> {
    match value {
        QmlValue::Array(items) => items,
        QmlValue::Map(map) => map
            .get("values")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn wait_until(runtime: &mut Runtime, timeout: Duration, mut condition: impl FnMut(&Runtime) -> bool) {
    let deadline = Instant::now() + timeout;
    loop {
        runtime.engine_mut().flush();
        if condition(runtime) {
            return;
        }
        if Instant::now() >= deadline {
            panic!("condition not met in {timeout:?}");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn prop(runtime: &Runtime, object: ObjectId, name: &str) -> QmlValue {
    runtime
        .engine()
        .get_property(object, name)
        .unwrap_or_else(|e| panic!("missing {name}: {e}"))
}

#[test]
fn hyprland_socket_updates_qml_windowsets_toplevels_and_commands() {
    let dir = TempDir::new("hypr");
    let base = dir.path().join("hypr").join("sig");
    fs::create_dir_all(&base).unwrap();
    let request_path = base.join(".socket.sock");
    let event_path = base.join(".socket2.sock");
    let request_listener = UnixListener::bind(&request_path).unwrap();
    let event_listener = UnixListener::bind(&event_path).unwrap();
    request_listener.set_nonblocking(true).unwrap();
    event_listener.set_nonblocking(true).unwrap();

    let monitors = r#"[{"id":0,"name":"DP-1","description":"Dell","width":1920,"height":1080,"x":0,"y":0,"scale":1.0,"focused":true,"activeWorkspace":{"id":1,"name":"1"}}]"#;
    let workspaces = r#"[{"id":1,"name":"1","monitor":"DP-1","windows":1,"urgent":false},{"id":2,"name":"2","monitor":"DP-1","windows":0,"urgent":false}]"#;
    let clients = r#"[{"address":"0xabc","mapped":true,"hidden":false,"at":[10,20],"size":[800,600],"workspace":{"id":1,"name":"1"},"monitor":0,"class":"firefox","title":"Firefox","initialClass":"firefox","pid":42,"fullscreen":0,"focusHistoryID":0}]"#;
    let active = r#"{"address":"0xabc","class":"firefox","title":"Firefox"}"#;

    let stop = Arc::new(AtomicBool::new(false));
    let commands = Arc::new(Mutex::new(Vec::new()));
    let event_client: Arc<Mutex<Option<UnixStream>>> = Arc::new(Mutex::new(None));

    let stop_req = stop.clone();
    let commands_req = commands.clone();
    let request_thread = thread::spawn(move || {
        while !stop_req.load(Ordering::SeqCst) {
            let Some(mut stream) = accept_until(&request_listener, &stop_req, Duration::from_millis(50))
            else {
                continue;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let mut command = String::new();
            let _ = stream.read_to_string(&mut command);
            let response = match command.as_str() {
                "j/monitors" => monitors,
                "j/workspaces" => workspaces,
                "j/clients" => clients,
                "j/activewindow" => active,
                other => {
                    commands_req.lock().unwrap().push(other.to_string());
                    "ok"
                }
            };
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });
    let stop_ev = stop.clone();
    let event_client_ev = event_client.clone();
    let event_thread = thread::spawn(move || {
        if let Some(stream) = accept_until(&event_listener, &stop_ev, Duration::from_secs(2)) {
            *event_client_ev.lock().unwrap() = Some(stream);
        }
        while !stop_ev.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(10));
        }
    });

    let config = RuntimeConfig::isolated()
        .with_env("HYPRLAND_INSTANCE_SIGNATURE", "sig")
        .with_env("XDG_RUNTIME_DIR", dir.path().to_string_lossy());
    let mut runtime = Runtime::with_config(config);
    let root = runtime.load_str("import QtQuick\nimport Quickshell\nItem { id: root }\n").unwrap();
    assert_eq!(runtime.engine().type_name(root), Some("Item"));

    wait_until(&mut runtime, Duration::from_secs(2), |rt| {
        let Some(hypr) = rt.engine().global_value("Hyprland").and_then(|v| v.as_object())
        else {
            return false;
        };
        !model_values(
            rt.engine()
                .get_property(hypr, "workspaces")
                .unwrap_or(QmlValue::Null),
        )
        .is_empty()
    });

    let hypr = runtime
        .engine()
        .global_value("Hyprland")
        .and_then(|v| v.as_object())
        .unwrap();
    let focused_ws = prop(&runtime, hypr, "focusedWorkspace");
    let focused_ws = focused_ws.as_object().expect("focused workspace object");
    assert_eq!(prop(&runtime, focused_ws, "name").to_js_string(), "1");
    let active_top = prop(&runtime, hypr, "activeToplevel");
    let active_top = active_top.as_object().expect("active toplevel");
    assert_eq!(prop(&runtime, active_top, "appClass").to_js_string(), "firefox");
    assert_eq!(prop(&runtime, active_top, "title").to_js_string(), "Firefox");

    let wm = runtime
        .engine()
        .global_value("WindowManager")
        .and_then(|v| v.as_object())
        .unwrap();
    let ws_values = model_values(prop(&runtime, wm, "windowsets"));
    assert_eq!(ws_values.len(), 2);
    let ws_objs: Vec<ObjectId> = ws_values
        .iter()
        .filter_map(QmlValue::as_object)
        .collect();
    assert_eq!(prop(&runtime, ws_objs[0], "name").to_js_string(), "1");
    assert!(prop(&runtime, ws_objs[0], "active").is_truthy());
    assert_eq!(prop(&runtime, ws_objs[1], "name").to_js_string(), "2");
    assert!(prop(&runtime, ws_objs[0], "projection").as_object().is_some());
    let projections = model_values(prop(&runtime, wm, "windowsetProjections"));
    assert_eq!(projections.len(), 1);

    let tm = runtime
        .engine()
        .global_value("ToplevelManager")
        .and_then(|v| v.as_object())
        .unwrap();
    let toplevels = model_values(prop(&runtime, tm, "toplevels"));
    assert_eq!(toplevels.len(), 1);
    let top_obj = toplevels[0].as_object().unwrap();
    assert_eq!(prop(&runtime, top_obj, "title").to_js_string(), "Firefox");
    assert_eq!(prop(&runtime, top_obj, "appId").to_js_string(), "firefox");
    let tm_active = prop(&runtime, tm, "activeToplevel").as_object().unwrap();
    assert_eq!(prop(&runtime, tm_active, "title").to_js_string(), "Firefox");

    // Command dispatch through the request socket.
    let result = runtime
        .engine_mut()
        .invoke(
            hypr,
            "dispatch",
            vec![
                QmlValue::String("workspace".into()),
                QmlValue::String("2".into()),
            ],
        )
        .unwrap();
    assert_eq!(result, QmlValue::Bool(true));
    assert!(commands
        .lock()
        .unwrap()
        .iter()
        .any(|cmd| cmd == "dispatch workspace 2"));

    // Windowset.activate and Toplevel.close dispatch provider commands.
    runtime
        .engine_mut()
        .invoke(ws_objs[0], "activate", vec![])
        .unwrap();
    runtime
        .engine_mut()
        .invoke(top_obj, "close", vec![])
        .unwrap();
    let cmds = commands.lock().unwrap().clone();
    assert!(cmds.iter().any(|cmd| cmd == "dispatch workspace 1"), "{cmds:?}");
    assert!(cmds.iter().any(|cmd| cmd.contains("closewindow")), "{cmds:?}");

    // Event socket updates focusedWorkspace and active flags.
    {
        let mut guard = event_client.lock().unwrap();
        let stream = guard.as_mut().expect("event client connected");
        stream.write_all(b"workspace>>2\n").unwrap();
        stream.flush().unwrap();
    }
    wait_until(&mut runtime, Duration::from_secs(2), |rt| {
        let hypr = rt
            .engine()
            .global_value("Hyprland")
            .and_then(|v| v.as_object())
            .unwrap();
        prop(rt, hypr, "focusedWorkspace")
            .as_object()
            .is_some_and(|id| prop(rt, id, "name").to_js_string() == "2")
    });
    let wm = runtime
        .engine()
        .global_value("WindowManager")
        .and_then(|v| v.as_object())
        .unwrap();
    let ws_values: Vec<ObjectId> = model_values(prop(&runtime, wm, "windowsets"))
        .into_iter()
        .filter_map(|v| v.as_object())
        .collect();
    assert!(!prop(&runtime, ws_values[0], "active").is_truthy());
    assert!(prop(&runtime, ws_values[1], "active").is_truthy());

    drop(runtime);
    stop.store(true, Ordering::SeqCst);
    let _ = request_thread.join();
    let _ = event_thread.join();
}

fn read_i3_frame(stream: &mut UnixStream) -> Option<(u32, Vec<u8>)> {
    let mut header = [0u8; 14];
    stream.read_exact(&mut header).ok()?;
    assert_eq!(&header[..6], b"i3-ipc");
    let len = u32::from_ne_bytes([header[6], header[7], header[8], header[9]]) as usize;
    let kind = u32::from_ne_bytes([header[10], header[11], header[12], header[13]]);
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload).ok()?;
    Some((kind, payload))
}

fn i3_frame(kind: u32, payload: &str) -> Vec<u8> {
    let bytes = payload.as_bytes();
    let mut out = Vec::with_capacity(14 + bytes.len());
    out.extend_from_slice(b"i3-ipc");
    out.extend_from_slice(&(bytes.len() as u32).to_ne_bytes());
    out.extend_from_slice(&kind.to_ne_bytes());
    out.extend_from_slice(bytes);
    out
}

#[test]
fn i3_socket_updates_qml_and_dispatches_commands() {
    let dir = TempDir::new("i3");
    let socket_path = dir.path().join("i3.sock");
    let listener = UnixListener::bind(&socket_path).unwrap();
    listener.set_nonblocking(true).unwrap();

    let workspaces = r#"[{"id":1,"num":1,"name":"1:web","visible":true,"focused":true,"urgent":false,"output":"DP-1"},{"id":2,"num":2,"name":"2:term","visible":false,"focused":false,"urgent":false,"output":"DP-1"}]"#;
    let outputs = r#"[{"name":"DP-1","active":true,"primary":true,"rect":{"x":0,"y":0,"width":1920,"height":1080}}]"#;
    let tree = r#"{"id":1,"type":"root","nodes":[{"id":2,"type":"output","name":"DP-1","nodes":[{"id":10,"type":"workspace","name":"1:web","output":"DP-1","nodes":[{"id":100,"type":"con","name":"Term","app_id":"foot","pid":123,"rect":{"x":0,"y":0,"width":800,"height":600},"focused":true}]}]}]}"#;
    let version = r#"{"major":4,"minor":24,"patch":0,"human_readable":"4.24","loaded_config_file_name":null}"#;
    let event_payload = r#"{"change":"focus","current":{"id":2,"num":2,"name":"2:term","visible":true,"focused":true,"urgent":false,"output":"DP-1"},"old":{"id":1,"num":1,"name":"1:web","visible":false,"focused":false,"urgent":false,"output":"DP-1"}}"#;

    let stop = Arc::new(AtomicBool::new(false));
    let commands = Arc::new(Mutex::new(Vec::new()));
    let stop_srv = stop.clone();
    let commands_srv = commands.clone();
    let server = thread::spawn(move || {
        let Some(mut request_stream) =
            accept_until(&listener, &stop_srv, Duration::from_secs(2))
        else {
            return;
        };
        let Some(mut event_stream) =
            accept_until(&listener, &stop_srv, Duration::from_secs(2))
        else {
            return;
        };
        request_stream
            .set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        event_stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let Some((kind, _payload)) = read_i3_frame(&mut event_stream) else {
            return;
        };
        assert_eq!(kind, 2);
        let _ = event_stream.write_all(&i3_frame(2, r#"{"success":true}"#));
        // Push a workspace focus event on the subscribed stream.
        let _ = event_stream.write_all(&i3_frame(0x8000_0000, event_payload));
        let _ = event_stream.flush();
        while !stop_srv.load(Ordering::SeqCst) {
            match read_i3_frame(&mut request_stream) {
                Some((kind, payload)) => {
                    let (reply_kind, response): (u32, String) = match kind {
                        1 => (1, workspaces.to_string()),
                        3 => (3, outputs.to_string()),
                        4 => (4, tree.to_string()),
                        7 => (7, version.to_string()),
                        0 => {
                            let text = String::from_utf8_lossy(&payload).to_string();
                            if let Ok(arr) = serde_json::from_str::<serde_json::Value>(&text) {
                                if let Some(cmd) = arr.get(0).and_then(|v| v.as_str()) {
                                    commands_srv.lock().unwrap().push(cmd.to_string());
                                }
                            }
                            (0, r#"[{"success":true}]"#.to_string())
                        }
                        other => (other, "".to_string()),
                    };
                    let _ = request_stream.write_all(&i3_frame(reply_kind, &response));
                    let _ = request_stream.flush();
                }
                None => {
                    if stop_srv.load(Ordering::SeqCst) {
                        break;
                    }
                }
            }
        }
        drop(event_stream);
    });

    let config = RuntimeConfig::isolated()
        .with_env("I3SOCK", socket_path.to_string_lossy());
    let mut runtime = Runtime::with_config(config);
    runtime
        .load_str("import QtQuick\nimport Quickshell\nItem { id: root }\n")
        .unwrap();
    wait_until(&mut runtime, Duration::from_secs(2), |rt| {
        let Some(i3) = rt.engine().global_value("I3").and_then(|v| v.as_object()) else {
            return false;
        };
        prop(rt, i3, "focusedWorkspace")
            .as_object()
            .is_some_and(|id| prop(rt, id, "name").to_js_string() == "2:term")
    });
    let i3 = runtime
        .engine()
        .global_value("I3")
        .and_then(|v| v.as_object())
        .unwrap();
    let focused = prop(&runtime, i3, "focusedWorkspace").as_object().unwrap();
    assert_eq!(prop(&runtime, focused, "name").to_js_string(), "2:term");
    let ws_values: Vec<ObjectId> = model_values(prop(&runtime, i3, "workspaces"))
        .into_iter()
        .filter_map(|v| v.as_object())
        .collect();
    assert_eq!(ws_values.len(), 2);
    assert!(!prop(&runtime, ws_values[0], "active").is_truthy());
    assert!(prop(&runtime, ws_values[1], "active").is_truthy());

    let wm = runtime
        .engine()
        .global_value("WindowManager")
        .and_then(|v| v.as_object())
        .unwrap();
    assert_eq!(model_values(prop(&runtime, wm, "windowsets")).len(), 2);
    let tm = runtime
        .engine()
        .global_value("ToplevelManager")
        .and_then(|v| v.as_object())
        .unwrap();
    let tops = model_values(prop(&runtime, tm, "toplevels"));
    assert_eq!(tops.len(), 1);
    assert_eq!(
        prop(&runtime, tops[0].as_object().unwrap(), "title").to_js_string(),
        "Term"
    );

    let result = runtime
        .engine_mut()
        .invoke(
            i3,
            "dispatch",
            vec![
                QmlValue::String("workspace".into()),
                QmlValue::String("2:term".into()),
            ],
        )
        .unwrap();
    assert_eq!(result, QmlValue::Bool(true));
    assert!(commands
        .lock()
        .unwrap()
        .iter()
        .any(|cmd| cmd == "workspace 2:term"));

    drop(runtime);
    stop.store(true, Ordering::SeqCst);
    let _ = server.join();
}
