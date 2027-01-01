use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use kani_runtime::serde_json::{json, Value};
use kani_runtime::{IpcServer, Runtime, RuntimeConfig};

const DEMO_QML: &str = r#"
import Quickshell
import Quickshell.Io
QtObject {
    IpcHandler {
        id: ipc
        target: "demo"
        property int count: 2
        signal changed(int value)
        function increment(step: int): int {
            count = count + step;
            changed(count);
            return count;
        }
        function greet(name: string): string { return "hi " + name; }
    }
}
"#;

fn temp_socket(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kani-ipc-transport-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("quickshell/by-id/inst")).unwrap();
    dir.join("quickshell/by-id/inst/ipc.sock")
}

fn read_json(reader: &mut BufReader<UnixStream>) -> Value {
    let mut line = String::new();
    reader.read_line(&mut line).expect("read line");
    serde_json::from_str(line.trim()).expect("json line")
}

fn send_json(stream: &mut UnixStream, value: &Value) {
    let mut line = serde_json::to_string(value).unwrap();
    line.push('\n');
    stream.write_all(line.as_bytes()).unwrap();
    stream.flush().unwrap();
}

fn handshake(stream: &mut UnixStream) -> BufReader<UnixStream> {
    send_json(
        stream,
        &json!({
            "type": "hello",
            "protocol": kani_runtime::IPC_PROTOCOL,
            "version": kani_runtime::IPC_PROTOCOL_VERSION,
            "capabilities": ["json-lines", "streaming"],
        }),
    );
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let hello = read_json(&mut reader);
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["ok"], true);
    assert_eq!(hello["instance"], "inst");
    assert_eq!(hello["version"], kani_runtime::IPC_PROTOCOL_VERSION);
    reader
}

fn pump_until(
    runtime: &mut Runtime,
    timeout: Duration,
    mut condition: impl FnMut(&Runtime) -> bool,
) {
    let deadline = Instant::now() + timeout;
    loop {
        runtime.poll_ipc();
        runtime.engine_mut().flush();
        if condition(runtime) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out pumping IPC runtime");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn setup(tag: &str) -> (Runtime, IpcServer, PathBuf) {
    let path = temp_socket(tag);
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime.load_str(DEMO_QML).unwrap();
    let server = IpcServer::bind(&path, "inst").unwrap();
    runtime.attach_ipc_server(server.clone());
    runtime.ipc_sync();
    (runtime, server, path)
}

#[test]
fn socket_show_call_prop_status_and_cleanup() {
    let (mut runtime, server, path) = setup("basic");
    let worker_path = path.clone();
    let worker = std::thread::spawn(move || {
        let mut stream = UnixStream::connect(&worker_path).unwrap();
        let mut reader = handshake(&mut stream);
        send_json(&mut stream, &json!({"type":"request","id":1,"op":"show","target":"","name":""}));
        let show = read_json(&mut reader);
        send_json(&mut stream, &json!({"type":"request","id":2,"op":"call","target":"demo","function":"greet","args":["bob"]}));
        let call = read_json(&mut reader);
        send_json(&mut stream, &json!({"type":"request","id":3,"op":"call","target":"demo","function":"increment","args":[3]}));
        let inc = read_json(&mut reader);
        send_json(&mut stream, &json!({"type":"request","id":4,"op":"prop","target":"demo","property":"count"}));
        let prop = read_json(&mut reader);
        send_json(&mut stream, &json!({"type":"request","id":5,"op":"status"}));
        let status = read_json(&mut reader);
        (show, call, inc, prop, status)
    });
    // Drive the engine until the client finishes (poll_ipc is channel driven).
    let deadline = Instant::now() + Duration::from_secs(5);
    while !worker.is_finished() {
        runtime.poll_ipc();
        runtime.engine_mut().flush();
        assert!(Instant::now() < deadline, "timed out waiting for basic client");
        std::thread::sleep(Duration::from_millis(5));
    }
    // Route any final queued events/disconnect before joining.
    runtime.poll_ipc();
    let (show, call, inc, prop, status) = worker.join().unwrap();
    assert_eq!(show["ok"], true, "{show}");
    assert_eq!(show["result"]["handlers"][0]["target"], "demo");
    assert_eq!(call["result"], "hi bob");
    assert_eq!(inc["result"], 5);
    assert_eq!(prop["result"], 5);
    assert_eq!(status["result"]["ipc"]["handlers"], 1);
    assert!(status["result"]["rss_kb"].as_u64().unwrap() > 0);
    drop(runtime);
    server.shutdown();
    drop(server);
    assert!(!path.exists(), "socket must be removed when server drops");
    let _ = std::fs::remove_dir_all(path.ancestors().nth(3).unwrap());
}

#[test]
fn concurrent_clients_and_signal_wait_listen_events() {
    let (mut runtime, server, path) = setup("concurrent");

    // Four concurrent call clients while the engine thread polls.
    let mut handles = Vec::new();
    for i in 0..4 {
        let path = path.clone();
        handles.push(std::thread::spawn(move || {
            let mut stream = UnixStream::connect(&path).unwrap();
            let mut reader = handshake(&mut stream);
            send_json(&mut stream, &json!({
                "type":"request","id":1,"op":"call","target":"demo",
                "function":"greet","args":[format!("u{i}")]
            }));
            let response = read_json(&mut reader);
            response["result"].as_str().unwrap().to_string()
        }));
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while !handles.iter().all(|handle| handle.is_finished()) {
        runtime.poll_ipc();
        runtime.engine_mut().flush();
        assert!(Instant::now() < deadline, "concurrent clients timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut replies: Vec<String> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    replies.sort();
    assert_eq!(replies, vec!["hi u0", "hi u1", "hi u2", "hi u3"]);

    // One-shot wait delivers one signal event then closes.
    let wait_path = path.clone();
    let wait_handle = std::thread::spawn(move || {
        let mut stream = UnixStream::connect(&wait_path).unwrap();
        let mut reader = handshake(&mut stream);
        send_json(&mut stream, &json!({"type":"request","id":1,"op":"wait","target":"demo","signal":"changed"}));
        let subscribed = read_json(&mut reader);
        assert_eq!(subscribed["ok"], true, "{subscribed}");
        let event = read_json(&mut reader);
        assert_eq!(event["type"], "event");
        assert_eq!(event["event"], "signal");
        event
    });
    pump_until(&mut runtime, Duration::from_secs(5), |runtime| {
        runtime.ipc_stats().subscriptions == 1
    });
    runtime.ipc_call("demo", "increment", &[json!(1)]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !wait_handle.is_finished() {
        runtime.poll_ipc();
        assert!(Instant::now() < deadline, "wait client did not receive event");
        std::thread::sleep(Duration::from_millis(5));
    }
    let event = wait_handle.join().unwrap();
    assert_eq!(event["target"], "demo");
    assert_eq!(event["signal"], "changed");
    assert_eq!(event["args"], json!([3]));

    // Continuous listen gets multiple events, then detaches on reload.
    let listen_path = path.clone();
    let listen_handle = std::thread::spawn(move || {
        let mut stream = UnixStream::connect(&listen_path).unwrap();
        let mut reader = handshake(&mut stream);
        send_json(&mut stream, &json!({"type":"request","id":1,"op":"listen","target":"demo","signal":"changed"}));
        let subscribed = read_json(&mut reader);
        assert_eq!(subscribed["ok"], true, "{subscribed}");
        let first = read_json(&mut reader);
        let second = read_json(&mut reader);
        let detached = read_json(&mut reader);
        (first, second, detached)
    });
    pump_until(&mut runtime, Duration::from_secs(5), |runtime| {
        runtime.ipc_stats().subscriptions == 1
    });
    runtime.ipc_call("demo", "increment", &[json!(1)]).unwrap();
    runtime.poll_ipc();
    runtime.ipc_call("demo", "increment", &[json!(1)]).unwrap();
    runtime.poll_ipc();
    let next = server.generation() + 1;
    server.set_generation(next);
    server.notify_reload(next);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !listen_handle.is_finished() {
        runtime.poll_ipc();
        assert!(Instant::now() < deadline, "listen client did not detach");
        std::thread::sleep(Duration::from_millis(5));
    }
    let (first, second, detached) = listen_handle.join().unwrap();
    assert_eq!(first["args"], json!([4]));
    assert_eq!(second["args"], json!([5]));
    assert_eq!(detached["event"], "detached");
    assert_eq!(detached["reason"], "reload");

    // Messages publish; the second bind on a live socket fails instead of
    // replacing it, and stale sockets can be reused.
    assert!(IpcServer::bind(&path, "inst").is_err());
    let stale_dir = path.parent().unwrap().join("stale.sock");
    std::fs::write(&stale_dir, b"stale").unwrap();
    let stale = IpcServer::bind(&stale_dir, "inst").unwrap();
    drop(stale);
    assert!(!stale_dir.exists());
    drop(runtime);
    server.shutdown();
    drop(server);
    let _ = std::fs::remove_dir_all(path.ancestors().nth(3).unwrap());
}

