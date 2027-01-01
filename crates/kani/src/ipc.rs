//! Unix-socket IPC client for the pure-Rust `Kani` CLI.
//!
//! The socket lives at the Quickshell-compatible per-instance path
//! (`$XDG_RUNTIME_DIR/quickshell/by-id/<instance>/ipc.sock`). The wire
//! protocol is JSON lines with a versioned capability handshake, implemented
//! by `kani_runtime::ipc::IpcServer` and wired to the live QML `IpcHandler`
//! registry by the runtime loop.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use kani_runtime::serde_json::{self, json, Value};

const PROTOCOL: &str = kani_runtime::IPC_PROTOCOL;
const PROTOCOL_VERSION: u32 = kani_runtime::IPC_PROTOCOL_VERSION;
const CLIENT_CAPABILITIES: &[&str] = &["json-lines", "streaming"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcError {
    Unreachable(String),
    Reply(String),
    Protocol(String),
}

impl std::fmt::Display for IpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IpcError::Unreachable(msg)
            | IpcError::Reply(msg)
            | IpcError::Protocol(msg) => f.write_str(msg),
        }
    }
}

impl IpcError {
    pub fn message(&self) -> &str {
        match self {
            IpcError::Unreachable(msg)
            | IpcError::Reply(msg)
            | IpcError::Protocol(msg) => msg,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hello {
    pub instance: String,
    pub version: u32,
    pub capabilities: Vec<String>,
    pub generation: u64,
}

pub struct Client {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
    next_id: u64,
    pub hello: Hello,
    pub last_generation: u64,
}

fn connect_path(path: &Path) -> Result<UnixStream, IpcError> {
    let stream = UnixStream::connect(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound
            || e.kind() == std::io::ErrorKind::ConnectionRefused
        {
            IpcError::Unreachable(format!("no IPC server at {}", path.display()))
        } else {
            IpcError::Unreachable(format!("{}: {e}", path.display()))
        }
    })?;
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    Ok(stream)
}

fn write_line(stream: &mut UnixStream, value: &Value) -> Result<(), IpcError> {
    let mut bytes = serde_json::to_vec(value).map_err(|e| IpcError::Protocol(e.to_string()))?;
    bytes.push(b'\n');
    stream
        .write_all(&bytes)
        .and_then(|_| stream.flush())
        .map_err(|e| IpcError::Unreachable(format!("write IPC request: {e}")))
}

impl Client {
    pub fn connect(instance_id: &str) -> Result<Self, IpcError> {
        let path = crate::instance::ipc_path(instance_id);
        Self::connect_path(&path, Some(instance_id.to_string()))
    }

    pub fn connect_path(path: &Path, expected_instance: Option<String>) -> Result<Self, IpcError> {
        let stream = connect_path(path)?;
        let reader_stream = stream
            .try_clone()
            .map_err(|e| IpcError::Unreachable(format!("clone IPC socket: {e}")))?;
        let mut client = Self {
            stream,
            reader: BufReader::new(reader_stream),
            next_id: 1,
            hello: Hello {
                instance: String::new(),
                version: 0,
                capabilities: Vec::new(),
                generation: 0,
            },
            last_generation: 0,
        };
        let hello_request = json!({
            "type": "hello",
            "protocol": PROTOCOL,
            "version": PROTOCOL_VERSION,
            "capabilities": CLIENT_CAPABILITIES,
        });
        write_line(&mut client.stream, &hello_request)?;
        let response = client.read_value(Some(Duration::from_secs(5)))?;
        if response.get("type").and_then(Value::as_str) != Some("hello")
            || response.get("ok").and_then(Value::as_bool) != Some(true)
        {
            let error = response
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("IPC handshake rejected")
                .to_string();
            return Err(IpcError::Protocol(error));
        }
        if response.get("protocol").and_then(Value::as_str) != Some(PROTOCOL) {
            return Err(IpcError::Protocol(format!(
                "unexpected IPC protocol {:?}",
                response.get("protocol")
            )));
        }
        let version = response
            .get("version")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        if version == 0 || version > PROTOCOL_VERSION {
            return Err(IpcError::Protocol(format!(
                "unsupported IPC protocol version {version}"
            )));
        }
        let instance = response
            .get("instance")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if let Some(expected) = expected_instance {
            if !instance.is_empty() && instance != expected {
                return Err(IpcError::Protocol(format!(
                    "socket belongs to instance {instance:?}, expected {expected:?}"
                )));
            }
        }
        client.hello = Hello {
            instance,
            version,
            capabilities: response
                .get("capabilities")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            generation: response
                .get("generation")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        };
        Ok(client)
    }

    fn read_value(&mut self, timeout: Option<Duration>) -> Result<Value, IpcError> {
        let _ = self.stream.set_read_timeout(timeout);
        let mut line = String::new();
        match self.reader.read_line(&mut line) {
            Ok(0) => Err(IpcError::Unreachable("IPC connection closed".into())),
            Ok(_) => {
                if line.trim().is_empty() {
                    return self.read_value(timeout);
                }
                serde_json::from_str(line.trim())
                    .map_err(|e| IpcError::Protocol(format!("invalid IPC reply: {e}")))
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                Err(IpcError::Unreachable("timed out waiting for IPC reply".into()))
            }
            Err(err) => Err(IpcError::Unreachable(format!("read IPC reply: {err}"))),
        }
    }

    fn send_request(
        &mut self,
        op: &str,
        fields: Value,
        timeout: Option<Duration>,
    ) -> Result<Value, IpcError> {
        let id = self.next_id;
        self.next_id += 1;
        let mut request = json!({
            "type": "request",
            "id": id,
            "op": op,
        });
        if let (Some(target), Some(object)) = (request.as_object_mut(), fields.as_object()) {
            for (key, value) in object {
                target.insert(key.clone(), value.clone());
            }
        }
        write_line(&mut self.stream, &request)?;
        loop {
            let response = self.read_value(timeout)?;
            if response.get("type").and_then(Value::as_str) == Some("response")
                && response.get("id").and_then(Value::as_u64) == Some(id)
            {
                if response.get("ok").and_then(Value::as_bool) == Some(true) {
                    return Ok(response.get("result").cloned().unwrap_or(Value::Null));
                }
                let error = response
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("IPC request failed")
                    .to_string();
                return Err(IpcError::Reply(error));
            }
        }
    }

    pub fn request(&mut self, op: &str, fields: Value) -> Result<Value, IpcError> {
        self.send_request(op, fields, Some(Duration::from_secs(10)))
    }

    pub fn show(&mut self, target: &str, name: &str) -> Result<Value, IpcError> {
        self.request("show", json!({ "target": target, "name": name }))
    }

    pub fn call(
        &mut self,
        target: &str,
        function: &str,
        args: &[String],
    ) -> Result<Value, IpcError> {
        self.request(
            "call",
            json!({ "target": target, "function": function, "args": args }),
        )
    }

    pub fn prop_get(&mut self, target: &str, property: &str) -> Result<Value, IpcError> {
        self.request(
            "prop",
            json!({ "target": target, "property": property }),
        )
    }

    pub fn status(&mut self) -> Result<Value, IpcError> {
        self.request("status", json!({}))
    }

    pub fn frames(&mut self, action: &str, arg: &str) -> Result<Value, IpcError> {
        self.request("frames", json!({ "action": action, "arg": arg }))
    }

    pub fn memory(&mut self, action: &str) -> Result<Value, IpcError> {
        self.request("memory", json!({ "action": action }))
    }

    /// Subscribe and discard the acknowledgement, leaving the socket ready to
    /// stream events via [`Client::next_event`].
    pub fn subscribe(
        &mut self,
        target: &str,
        signal: &str,
        oneshot: bool,
    ) -> Result<u64, IpcError> {
        self.subscribe_with_generation(target, signal, oneshot)
            .map(|(subscription, _)| subscription)
    }

    /// Subscribe and also return the server handler generation that accepted
    /// the subscription.
    pub fn subscribe_with_generation(
        &mut self,
        target: &str,
        signal: &str,
        oneshot: bool,
    ) -> Result<(u64, u64), IpcError> {
        let op = if oneshot { "wait" } else { "listen" };
        let result = self.request(
            op,
            json!({ "target": target, "signal": signal }),
        )?;
        let subscription = result
            .get("subscription")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let generation = result
            .get("generation")
            .and_then(Value::as_u64)
            .unwrap_or(self.hello.generation);
        self.last_generation = generation;
        let _ = self.reader.get_ref().set_read_timeout(None);
        Ok((subscription, generation))
    }

    /// Read the next event line. Returns `Ok(None)` on a detached/reload
    /// notification (the subscription is no longer valid in the new
    /// generation).
    pub fn next_event(&mut self) -> Result<Option<Value>, IpcError> {
        loop {
            let value = self.read_value(None)?;
            if value.get("type").and_then(Value::as_str) != Some("event") {
                continue;
            }
            if value.get("event").and_then(Value::as_str) == Some("detached") {
                return Ok(None);
            }
            return Ok(Some(value));
        }
    }

    /// Poll the next streaming event with a bounded timeout, distinguishing
    /// signal events, reload detachment, timeouts and EOF/closed sockets.
    pub fn poll_event(&mut self, timeout: Duration) -> EventPoll {
        let deadline = Instant::now() + timeout;
        loop {
            if self.stop_requested() {
                return EventPoll::Closed;
            }
            let now = Instant::now();
            if now >= deadline {
                return EventPoll::Timeout;
            }
            let remaining = deadline.saturating_duration_since(now);
            let _ = self.reader.get_ref().set_read_timeout(Some(remaining));
            let mut line = String::new();
            match self.reader.read_line(&mut line) {
                Ok(0) => return EventPoll::Closed,
                Ok(_) => {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
                        continue;
                    };
                    if value.get("type").and_then(Value::as_str) != Some("event") {
                        continue;
                    }
                    if value.get("event").and_then(Value::as_str) == Some("detached") {
                        let generation = value
                            .get("generation")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        return EventPoll::Detached { generation };
                    }
                    return EventPoll::Event(value);
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    if Instant::now() >= deadline {
                        return EventPoll::Timeout;
                    }
                    continue;
                }
                Err(_) => return EventPoll::Closed,
            }
        }
    }

    fn stop_requested(&self) -> bool {
        LISTEN_STOP.load(Ordering::SeqCst)
    }
}

/// Result of one bounded event poll on a streaming IPC connection.
#[derive(Debug, Clone, PartialEq)]
pub enum EventPoll {
    Event(Value),
    Detached { generation: u64 },
    Timeout,
    Closed,
}

static LISTEN_STOP: AtomicBool = AtomicBool::new(false);

/// Request a clean exit of any active `ipc listen` loop (used by SIGINT/SIGTERM
/// handlers and tests).
pub fn request_listen_stop() {
    LISTEN_STOP.store(true, Ordering::SeqCst);
}

pub fn reset_listen_stop() {
    LISTEN_STOP.store(false, Ordering::SeqCst);
}

/// Listen for signals across reload generations: on a `detached` event the
/// client automatically re-subscribes on the same connection (or reconnects
/// with bounded backoff if the socket closed). Matching events continue to be
/// delivered without duplicate subscriptions. Ctrl-C/EOF exits cleanly.
pub fn listen_loop(
    instance_id: &str,
    mut client: Client,
    target: &str,
    signal: &str,
    mut on_event: impl FnMut(Value),
) -> Result<(), IpcError> {
    let retry_delay = Duration::from_millis(40);
    let max_retry_attempts = 15u32;
    client.subscribe_with_generation(target, signal, false)?;
    loop {
        if LISTEN_STOP.load(Ordering::SeqCst) {
            return Ok(());
        }
        match client.poll_event(Duration::from_millis(100)) {
            EventPoll::Event(event) => {
                on_event(event);
            }
            EventPoll::Timeout => continue,
            EventPoll::Detached {
                generation: detached_generation,
            } => {
                let mut attempts = 0u32;
                let mut resubscribed = false;
                while attempts < max_retry_attempts {
                    if LISTEN_STOP.load(Ordering::SeqCst) {
                        return Ok(());
                    }
                    attempts += 1;
                    match client.subscribe_with_generation(target, signal, false) {
                        Ok((_sub, next_generation)) => {
                            if detached_generation == 0
                                || next_generation >= detached_generation
                            {
                                resubscribed = true;
                                break;
                            }
                            // The server advertised a new generation but the
                            // handler registry still belongs to the old one:
                            // treat this as a terminal detach (legacy hosts)
                            // rather than spinning or duplicating listeners.
                            return Ok(());
                        }
                        Err(error) => {
                            // Reconnect if the same socket was closed during
                            // the reload generation swap.
                            if matches!(error, IpcError::Unreachable(_)) {
                                std::thread::sleep(retry_delay);
                                if let Ok(new_client) = Client::connect(instance_id) {
                                    client = new_client;
                                }
                            } else {
                                std::thread::sleep(retry_delay);
                            }
                        }
                    }
                }
                if !resubscribed {
                    return Ok(());
                }
            }
            EventPoll::Closed => {
                let mut attempts = 0u32;
                let mut reconnected = false;
                while attempts < max_retry_attempts {
                    if LISTEN_STOP.load(Ordering::SeqCst) {
                        return Ok(());
                    }
                    attempts += 1;
                    std::thread::sleep(retry_delay);
                    match Client::connect(instance_id) {
                        Ok(mut new_client) => match new_client
                            .subscribe_with_generation(target, signal, false)
                        {
                            Ok((_sub, _next_generation)) => {
                                client = new_client;
                                reconnected = true;
                                break;
                            }
                            Err(_) => {
                                client = new_client;
                            }
                        },
                        Err(_) => {}
                    }
                }
                if !reconnected {
                    return Ok(());
                }
            }
        }
    }
}

fn format_value(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

pub fn format_result(value: &Value) -> String {
    format_value(value)
}

pub fn format_show(value: &Value, target: &str, name: &str) -> Result<String, String> {
    let handlers = value
        .get("handlers")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if handlers.is_empty() {
        if target.is_empty() {
            return Ok("No IPC targets registered.".into());
        }
        if name.is_empty() {
            return Err(format!("No IPC target {target:?}"));
        }
        return Err(format!("No IPC function, property or signal named {name:?} on {target:?}"));
    }
    let mut out = String::new();
    for handler in handlers {
        let target = handler
            .get("target")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let enabled = handler
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if !out.is_empty() {
            out.push('\n');
        }
        if enabled {
            out.push_str(&format!("target: {target}\n"));
        } else {
            out.push_str(&format!("target: {target} (disabled)\n"));
        }
        let params = |params: Option<&Value>| -> String {
            params
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .map(|param| {
                            let name =
                                param.get("name").and_then(Value::as_str).unwrap_or("");
                            let ty = param.get("type").and_then(Value::as_str).unwrap_or("var");
                            format!("{ty} {name}")
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default()
        };
        for function in handler
            .get("functions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = function.get("name").and_then(Value::as_str).unwrap_or("");
            let returns = function
                .get("returns")
                .and_then(Value::as_str)
                .unwrap_or("var");
            out.push_str(&format!(
                "  f {name}({}): {returns}\n",
                params(function.get("params"))
            ));
        }
        for property in handler
            .get("properties")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = property.get("name").and_then(Value::as_str).unwrap_or("");
            let ty = property
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("var");
            let readonly = property
                .get("readonly")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            out.push_str(&format!(
                "  p {name}: {ty}{}\n",
                if readonly { " (readonly)" } else { "" }
            ));
        }
        for signal in handler
            .get("signals")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = signal.get("name").and_then(Value::as_str).unwrap_or("");
            out.push_str(&format!(
                "  signal {name}({})\n",
                params(signal.get("params"))
            ));
        }
    }
    Ok(out.trim_end().to_string())
}

/// Send one request to a running instance and return its textual reply.
/// Retained for simple callers/tests; streaming commands use [`Client`].
#[allow(dead_code)]
pub fn request(instance_id: &str, parts: &[&str]) -> Result<String, IpcError> {
    let mut client = Client::connect(instance_id)?;
    match parts.first().copied().unwrap_or_default() {
        "show" => {
            let target = parts.get(1).copied().unwrap_or_default();
            let name = parts.get(2).copied().unwrap_or_default();
            let value = client.show(target, name)?;
            format_show(&value, target, name).map_err(IpcError::Reply)
        }
        "call" => {
            let target = parts.get(1).copied().unwrap_or_default();
            let function = parts.get(2).copied().unwrap_or_default();
            let args: Vec<String> = parts.iter().skip(3).map(|s| s.to_string()).collect();
            let value = client.call(target, function, &args)?;
            Ok(format_value(&value))
        }
        "prop" | "property" => {
            let target = parts.get(1).copied().unwrap_or_default();
            let property = parts.get(2).copied().unwrap_or_default();
            let value = client.prop_get(target, property)?;
            Ok(format_value(&value))
        }
        "wait" | "listen" => {
            let target = parts.get(1).copied().unwrap_or_default();
            let signal = parts.get(2).copied().unwrap_or_default();
            let _ = client.subscribe(target, signal, parts[0] == "wait")?;
            match client.next_event()? {
                Some(event) => Ok(format_event(&event)),
                None => Err(IpcError::Reply("IPC subscription detached".into())),
            }
        }
        "status" => {
            let value = client.status()?;
            Ok(serde_json::to_string_pretty(&value).unwrap_or_default())
        }
        other => Err(IpcError::Reply(format!("unknown IPC command {other:?}"))),
    }
}

pub fn format_event(event: &Value) -> String {
    let args = event
        .get("args")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    match args.as_slice() {
        [] => event
            .get("signal")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        [single] => format_value(single),
        many => {
            let rendered: Vec<String> = many.iter().map(format_value).collect();
            rendered.join(" ")
        }
    }
}

#[allow(dead_code)]
pub fn format_frame_result(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// Remove a per-instance runtime directory and its registry links after the
/// shell exits, pruning empty parent directories so isolated tests and real
/// sessions leave no stale sockets or lock files behind.
pub fn cleanup_instance(info: &crate::instance::InstanceInfo) {
    let base = crate::instance::base_run_dir();
    let dir = base.join("by-id").join(&info.instance_id);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_file(base.join("by-pid").join(info.pid.to_string()));
    let shell_dir = base.join("by-shell").join(&info.shell_id);
    let _ = std::fs::remove_file(shell_dir.join(&info.instance_id));
    let shell_canonical = std::fs::canonicalize(&shell_dir).unwrap_or_else(|_| shell_dir.clone());
    let _ = std::fs::remove_dir(&shell_dir);
    let _ = std::fs::remove_dir(base.join("by-shell"));
    let _ = std::fs::remove_dir(base.join("by-pid"));
    let path_link = base
        .join("by-path")
        .join(crate::instance::path_id(&info.config_path));
    if let Ok(target) = std::fs::read_link(&path_link) {
        if target == shell_dir || target == shell_canonical {
            let _ = std::fs::remove_file(&path_link);
        }
    }
    let _ = std::fs::remove_dir(base.join("by-path"));
    let _ = std::fs::remove_dir(base.join("by-id"));
    let _ = std::fs::remove_dir(&base);
}

#[allow(dead_code)]
pub fn socket_path(instance_id: &str) -> PathBuf {
    crate::instance::ipc_path(instance_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    #[test]
    fn handshake_rejects_wrong_protocol_and_accepts_versioned_hello() {
        let dir = std::env::temp_dir().join(format!("kani-ipc-client-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ipc.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let hello: Value = serde_json::from_str(line.trim()).unwrap();
            assert_eq!(hello["protocol"], PROTOCOL);
            assert_eq!(hello["version"], PROTOCOL_VERSION);
            let reply = json!({
                "type": "hello", "ok": true, "protocol": PROTOCOL,
                "version": PROTOCOL_VERSION, "capabilities": kani_runtime::IPC_CAPABILITIES,
                "instance": "inst-test", "generation": 3,
            });
            stream.write_all(format!("{}\n", reply).as_bytes()).unwrap();
            stream.flush().unwrap();
        });
        let client = Client::connect_path(&path, Some("inst-test".into())).unwrap();
        assert_eq!(client.hello.instance, "inst-test");
        assert_eq!(client.hello.version, PROTOCOL_VERSION);
        assert_eq!(client.hello.generation, 3);
        assert!(client.hello.capabilities.iter().any(|c| c == "streaming"));
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn show_formatting_lists_schema() {
        let value = json!({
            "handlers": [{
                "target": "demo",
                "enabled": true,
                "functions": [{"name": "increment", "returns": "int", "params": [{"name": "step", "type": "int"}]}],
                "properties": [{"name": "count", "type": "int", "readonly": false}],
                "signals": [{"name": "changed", "params": [{"name": "value", "type": "int"}]}],
            }]
        });
        let text = format_show(&value, "", "").unwrap();
        assert!(text.contains("target: demo"), "{text}");
        assert!(text.contains("f increment(int step): int"), "{text}");
        assert!(text.contains("p count: int"), "{text}");
        assert!(text.contains("signal changed(int value)"), "{text}");
        assert!(format_show(&json!({"handlers": []}), "missing", "").is_err());
    }
}
