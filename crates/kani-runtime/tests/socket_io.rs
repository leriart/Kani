use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use kani_runtime::{Runtime, RuntimeConfig};
use qml_runtime::{ObjectId, QmlValue};

static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serialize() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kani-socket-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn escape_qml(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn find_id(runtime: &Runtime, id_name: &str) -> ObjectId {
    runtime
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            runtime
                .engine()
                .object(*id)
                .and_then(|object| object.id_name.as_deref())
                == Some(id_name)
        })
        .unwrap_or_else(|| panic!("id {id_name} not found"))
}

fn number(runtime: &Runtime, object: ObjectId, name: &str) -> f64 {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::Number(value) => value,
        other => panic!("expected number {name}, got {other:?}"),
    }
}

fn string(runtime: &Runtime, object: ObjectId, name: &str) -> String {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::String(value) => value,
        other => panic!("expected string {name}, got {other:?}"),
    }
}

fn bool_prop(runtime: &Runtime, object: ObjectId, name: &str) -> bool {
    runtime
        .engine()
        .get_property(object, name)
        .unwrap()
        .is_truthy()
}

fn lines(runtime: &Runtime, object: ObjectId, name: &str) -> Vec<String> {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::Array(items) => items
            .into_iter()
            .map(|item| item.to_js_string())
            .collect(),
        other => panic!("expected array {name}, got {other:?}"),
    }
}

fn wait_until(
    runtime: &mut Runtime,
    timeout: Duration,
    mut condition: impl FnMut(&Runtime) -> bool,
) {
    let deadline = Instant::now() + timeout;
    loop {
        runtime.engine_mut().flush();
        if condition(runtime) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for socket state; diagnostics: {:?}",
            runtime.diagnostics()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn read_greeting(runtime: &mut Runtime, path: &std::path::Path, expected: &[u8]) {
    let mut stream = UnixStream::connect(path).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_millis(20)))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut received = Vec::new();
    let mut buffer = [0u8; 64];
    loop {
        runtime.engine_mut().flush();
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => received.extend_from_slice(&buffer[..read]),
            Err(err)
                if err.kind() == std::io::ErrorKind::WouldBlock
                    || err.kind() == std::io::ErrorKind::TimedOut => {}
            Err(err) => panic!("read greeting: {err}"),
        }
        if received.len() >= expected.len() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out reading greeting; got {received:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(received, expected);
}

fn fd_count() -> usize {
    std::fs::read_dir("/proc/self/fd")
        .map(|entries| entries.count())
        .unwrap_or(0)
}

#[test]
fn unix_socket_client_connect_read_write_flush_and_disconnect() {
    let _guard = serialize();
    let dir = temp_dir("client");
    let path = dir.join("server.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0u8; 5];
        stream.read_exact(&mut request).unwrap();
        assert_eq!(&request, b"ping\n");
        // Split a text line across reads and include a binary marker line.
        stream.write_all(b"first\nsec").unwrap();
        stream.flush().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        stream.write_all(b"ond\nthird\n").unwrap();
        stream.flush().unwrap();
        let mut rest = [0u8; 16];
        let n = stream.read(&mut rest).unwrap();
        assert_eq!(&rest[..n], b"echo");
    });

    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(&format!(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {{
                id: root
                property var lines: []
                property int connectedEvents: 0
                property int disconnectedEvents: 0
                property int stateChanges: 0
                property int lastState: -1
                property bool connectedFlag: false
                property int errors: 0
                Socket {{
                    id: sock
                    path: "{}"
                    parser: SplitParser {{
                        onRead: function(data) {{ root.lines.push(data); }}
                    }}
                    onConnectionStateChanged: {{
                        root.stateChanges += 1;
                        root.lastState = connectionState;
                        root.connectedFlag = connected;
                    }}
                    onSocketConnected: {{ root.connectedEvents += 1; }}
                    onSocketDisconnected: {{ root.disconnectedEvents += 1; }}
                    onError: function(error) {{ root.errors += 1; }}
                }}
                function connectNow() {{ sock.connected = true; }}
                function sendText(text) {{ sock.write(text); sock.flush(); }}
                function sendBytes() {{ sock.write([0x65, 0x63, 0x68, 0x6f]); sock.flush(); }}
                function disconnectNow() {{ sock.connected = false; }}
            }}
            "#,
            escape_qml(&path.to_string_lossy()),
        ))
        .unwrap();
    let sock = find_id(&runtime, "sock");
    runtime
        .engine_mut()
        .invoke(root, "connectNow", vec![])
        .unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        bool_prop(rt, sock, "connected") && number(rt, root, "connectedEvents") >= 1.0
    });
    assert_eq!(number(&runtime, sock, "connectionState"), 3.0);
    assert!(string(&runtime, sock, "error").is_empty());

    runtime
        .engine_mut()
        .invoke(root, "sendText", vec![QmlValue::String("ping\n".into())])
        .unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        lines(rt, root, "lines") == vec!["first".to_string(), "second".to_string(), "third".to_string()]
    });
    assert!(bool_prop(&runtime, sock, "connected")); // remote still open here
    // The server reads the echoed binary write after the lines.
    runtime.engine_mut().invoke(root, "sendBytes", vec![]).unwrap();
    server.join().unwrap();

    runtime
        .engine_mut()
        .invoke(root, "disconnectNow", vec![])
        .unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        !bool_prop(rt, sock, "connected")
            && number(rt, root, "disconnectedEvents") >= 1.0
            && number(rt, sock, "connectionState") == 0.0
    });
    assert_eq!(number(&runtime, root, "errors"), 0.0);
    assert_eq!(number(&runtime, sock, "connectionState"), 0.0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn wait_for_connected_blocks_until_connection_is_ready() {
    let _guard = serialize();
    let dir = temp_dir("wait");
    let path = dir.join("server.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 2];
        stream.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ok");
        stream.write_all(b"done\n").unwrap();
        stream.flush().unwrap();
    });
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(&format!(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {{
                id: root
                property var lines: []
                Socket {{
                    id: sock
                    path: "{}"
                    parser: SplitParser {{ onRead: function(data) {{ root.lines.push(data); }} }}
                }}
                function waitAndSend() {{
                    if (!sock.waitForConnected(2000)) return false;
                    sock.write("ok");
                    sock.flush();
                    return true;
                }}
            }}
            "#,
            escape_qml(&path.to_string_lossy()),
        ))
        .unwrap();
    let sock = find_id(&runtime, "sock");
    let result = runtime
        .engine_mut()
        .invoke(root, "waitAndSend", vec![])
        .unwrap();
    assert!(result.is_truthy());
    assert!(bool_prop(&runtime, sock, "connected"));
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        lines(rt, root, "lines") == vec!["done".to_string()]
    });
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unix_socket_connect_error_reports_error_and_cleanup() {
    let _guard = serialize();
    let dir = temp_dir("error");
    let path = dir.join("missing.sock");
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(&format!(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {{
                id: root
                property int errors: 0
                property int errorCode: 99
                property int stateChanges: 0
                Socket {{
                    id: sock
                    path: "{}"
                    onError: function(error) {{ root.errors += 1; root.errorCode = error; }}
                    onConnectionStateChanged: root.stateChanges += 1
                }}
                function connectNow() {{ sock.connected = true; }}
            }}
            "#,
            escape_qml(&path.to_string_lossy()),
        ))
        .unwrap();
    let sock = find_id(&runtime, "sock");
    runtime
        .engine_mut()
        .invoke(root, "connectNow", vec![])
        .unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        number(rt, root, "errors") >= 1.0
    });
    assert!(!bool_prop(&runtime, sock, "connected"));
    assert_eq!(number(&runtime, sock, "connectionState"), 0.0);
    assert_ne!(string(&runtime, sock, "error"), "");
    assert!(number(&runtime, root, "errorCode") != 99.0);
    assert!(number(&runtime, root, "stateChanges") >= 2.0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unix_socket_reconnects_and_reports_disconnect() {
    let _guard = serialize();
    let dir = temp_dir("reconnect");
    let path = dir.join("server.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.write_all(b"ready\n");
            let _ = stream.flush();
            let mut buf = [0u8; 1];
            let _ = stream.read(&mut buf);
        }
    });
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(&format!(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {{
                id: root
                property var lines: []
                property int connectedEvents: 0
                property int disconnectedEvents: 0
                Socket {{
                    id: sock
                    path: "{}"
                    parser: SplitParser {{ onRead: function(data) {{ root.lines.push(data); }} }}
                    onSocketConnected: root.connectedEvents += 1
                    onSocketDisconnected: root.disconnectedEvents += 1
                }}
                function connectNow() {{ sock.connected = true; }}
                function disconnectNow() {{ sock.connected = false; }}
            }}
            "#,
            escape_qml(&path.to_string_lossy()),
        ))
        .unwrap();
    let sock = find_id(&runtime, "sock");
    runtime.engine_mut().invoke(root, "connectNow", vec![]).unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        bool_prop(rt, sock, "connected") && number(rt, root, "connectedEvents") >= 1.0
    });
    runtime.engine_mut().invoke(root, "disconnectNow", vec![]).unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        !bool_prop(rt, sock, "connected")
            && number(rt, root, "disconnectedEvents") >= 1.0
    });
    runtime.engine_mut().invoke(root, "connectNow", vec![]).unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        bool_prop(rt, sock, "connected") && number(rt, root, "connectedEvents") >= 2.0
    });
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        lines(rt, root, "lines").len() >= 2
    });
    runtime.engine_mut().invoke(root, "disconnectNow", vec![]).unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        !bool_prop(rt, sock, "connected")
    });
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tcp_socket_round_trip_via_host_port() {
    let _guard = serialize();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 32];
        let n = stream.read(&mut buf).unwrap();
        stream.write_all(&buf[..n]).unwrap();
        stream.write_all(b"\n").unwrap();
        stream.flush().unwrap();
    });
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(&format!(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {{
                id: root
                property var lines: []
                Socket {{
                    id: sock
                    host: "127.0.0.1"
                    port: {}
                    connected: true
                    parser: SplitParser {{ onRead: function(data) {{ root.lines.push(data); }} }}
                }}
                function send() {{ sock.write("tcp"); sock.flush(); }}
            }}
            "#,
            port
        ))
        .unwrap();
    let sock = find_id(&runtime, "sock");
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        bool_prop(rt, sock, "connected")
    });
    runtime.engine_mut().invoke(root, "send", vec![]).unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        lines(rt, root, "lines") == vec!["tcp".to_string()]
    });
    server.join().unwrap();
}

#[test]
fn socket_server_creates_handler_instances_for_concurrent_clients_and_cleans_up() {
    let _guard = serialize();
    let dir = temp_dir("server");
    let path = dir.join("listen.sock");
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let source = format!(
        r#"
        import QtQuick
        import Quickshell.Io
        QtObject {{
            id: root
            property var lines: []
            property int newConnections: 0
            property int handlerConnected: 0
            SocketServer {{
                id: server
                active: true
                path: "{}"
                onNewConnection: root.newConnections += 1
                handler: Component {{
                    Socket {{
                        parser: SplitParser {{ onRead: function(data) {{ root.lines.push(data); }} }}
                        onSocketConnected: {{
                            root.handlerConnected += 1;
                            write("welcome\n");
                            flush();
                        }}
                    }}
                }}
            }}
            function stopServer() {{ server.active = false; }}
        }}
        "#,
        escape_qml(&path.to_string_lossy())
    );
    let root = runtime.load_str(&source).unwrap();
    let server = find_id(&runtime, "server");
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        bool_prop(rt, server, "active") && path.exists()
    });

    let mut clients = Vec::new();
    for index in 0..2 {
        let path = path.clone();
        clients.push(std::thread::spawn(move || {
            let mut stream = UnixStream::connect(&path).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut greeting = [0u8; 8];
            stream.read_exact(&mut greeting).unwrap();
            assert_eq!(&greeting, b"welcome\n");
            write!(stream, "client-{index}\n").unwrap();
            stream.flush().unwrap();
            let mut extra = [0u8; 1];
            let _ = stream.read(&mut extra);
        }));
    }
    wait_until(&mut runtime, Duration::from_secs(4), |rt| {
        let received = lines(rt, root, "lines");
        number(rt, root, "newConnections") >= 2.0
            && number(rt, root, "handlerConnected") >= 2.0
            && received.contains(&"client-0".to_string())
            && received.contains(&"client-1".to_string())
    });
    runtime
        .engine_mut()
        .invoke(root, "stopServer", vec![])
        .unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        !bool_prop(rt, server, "active") && !path.exists()
    });
    for client in clients {
        client.join().unwrap();
    }
    // Restart existing server object, then reload to verify cleanup/re-bind.
    runtime
        .engine_mut()
        .set_property(server, "active", QmlValue::Bool(true))
        .unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        bool_prop(rt, server, "active") && path.exists()
    });
    read_greeting(&mut runtime, &path, b"welcome\n");
    std::thread::sleep(Duration::from_millis(20));

    runtime.reload_str(&source).unwrap();
    wait_until(&mut runtime, Duration::from_secs(4), |rt| {
        rt.root().is_some() && path.exists()
    });
    let new_root = runtime.root().unwrap();
    let new_server = find_id(&runtime, "server");
    wait_until(&mut runtime, Duration::from_secs(3), |rt| {
        bool_prop(rt, new_server, "active")
    });
    read_greeting(&mut runtime, &path, b"welcome\n");
    let _ = new_root;

    runtime.unload_root();
    wait_until(&mut runtime, Duration::from_secs(3), |_rt| !path.exists());
    assert!(!path.exists(), "socket file must be removed after reload/unload");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn datastream_split_markers_and_collectors_from_process_stdout() {
    let _guard = serialize();
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated().with_real_processes(true));
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {
                id: root
                property var marked: []
                property var wrapped: []
                property string streaming: ""
                property string endOnly: ""
                property int finished: 0
                Process {
                    id: proc
                    command: ["/bin/sh", "-c", "printf 'a::b:'; sleep 0.05; printf ':c::d::'; printf 'stream'; sleep 0.05; printf -- '-tail'"]
                    stdout: SplitParser {
                        splitMarker: "::"
                        onRead: function(data) { root.marked.push(data); }
                    }
                    stderr: DataStream {
                        parser: StdioCollector {
                            waitForEnd: false
                            onDataChanged: root.streaming = text
                        }
                    }
                }
                Process {
                    id: collectorProc
                    command: ["/bin/sh", "-c", "printf 'part1'; sleep 0.05; printf 'part2'"]
                    stdout: StdioCollector {
                        waitForEnd: true
                        onDataChanged: root.endOnly = text
                        onStreamFinished: root.finished += 1
                    }
                }
                function start() {
                    proc.running = true;
                    collectorProc.running = true;
                }
            }
            "#,
        )
        .unwrap();
    runtime
        .engine_mut()
        .invoke(root, "start", vec![])
        .unwrap();
    wait_until(&mut runtime, Duration::from_secs(4), |rt| {
        let marked = lines(rt, root, "marked");
        marked == vec![
            "a".to_string(),
            "b".to_string(),
            "c".to_string(),
            "d".to_string(),
            "stream-tail".to_string(),
        ] && string(rt, root, "endOnly") == "part1part2"
            && number(rt, root, "finished") >= 1.0
    });
    assert_eq!(string(&runtime, root, "streaming"), "");
    // Feed DataStream through a Process's stdout parser and verify exact bytes.
    let root2 = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {
                id: root
                property var parts: []
                property string collected: ""
                Process {
                    id: proc
                    command: ["/bin/sh", "-c", "printf 'x\\ny\\n'"]
                    stdout: DataStream {
                        parser: SplitParser { onRead: function(data) { root.parts.push(data); } }
                    }
                    stderr: DataStream {
                        parser: StdioCollector { waitForEnd: false; onDataChanged: root.collected = text }
                    }
                }
                function start() { proc.running = true; }
            }
            "#,
        )
        .unwrap();
    runtime
        .engine_mut()
        .invoke(root2, "start", vec![])
        .unwrap();
    wait_until(&mut runtime, Duration::from_secs(4), |rt| {
        lines(rt, root2, "parts") == vec!["x".to_string(), "y".to_string()]
    });
    let _ = &root;
}

#[test]
fn socket_destroy_releases_fds_and_unix_path() {
    let _guard = serialize();
    let dir = temp_dir("cleanup");
    let path = dir.join("cleanup.sock");
    let baseline = fd_count();
    for index in 0..4 {
        let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
        let socket_path = dir.join(format!("cleanup-{index}.sock"));
        runtime
            .load_str(&format!(
                r#"
                import QtQuick
                import Quickshell.Io
                QtObject {{
                    property int newConnections: 0
                    SocketServer {{
                        active: true
                        path: "{}"
                        onNewConnection: newConnections += 1
                        handler: Component {{
                            Socket {{
                                parser: SplitParser {{ onRead: function(data) {{}} }}
                            }}
                        }}
                    }}
                }}
                "#,
                escape_qml(&socket_path.to_string_lossy())
            ))
            .unwrap();
        wait_until(&mut runtime, Duration::from_secs(3), |_rt| {
            socket_path.exists()
        });
        let stream = UnixStream::connect(&socket_path).unwrap();
        runtime.engine_mut().flush();
        std::thread::sleep(Duration::from_millis(20));
        runtime.engine_mut().flush();
        drop(stream);
        runtime.unload_root();
        runtime.engine_mut().flush();
        assert!(!socket_path.exists());
    }
    let after = fd_count();
    assert!(
        after <= baseline + 2,
        "file descriptors leaked: baseline {baseline}, after {after}"
    );
    let _ = &path;
    let _ = std::fs::remove_dir_all(&dir);
}
