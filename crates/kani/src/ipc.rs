//! Minimal Unix-socket IPC for the pure-Rust `Kani` CLI.
//!
//! The socket lives at the same Quickshell-compatible path as the Qt build
//! (`$XDG_RUNTIME_DIR/quickshell/by-id/<instance>/ipc.sock`) but speaks a small line protocol
//! instead of the old binary QDataStream framing. IpcHandler registration is not wired into the
//! pure-Rust runtime yet, so `show` reports no targets and `call`/`prop`/`wait`/`listen` answer
//! with a clear "not available" error instead of silently failing.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r")
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn encode_request(parts: &[&str]) -> String {
    parts.iter().map(|p| escape(p)).collect::<Vec<_>>().join("\t") + "\n"
}

fn decode_request(line: &str) -> Vec<String> {
    line.trim_end_matches(['\n', '\r']).split('\t').map(unescape).collect()
}

fn handle_line(line: &str) -> String {
    let fields = decode_request(line);
    let Some(command) = fields.first().map(String::as_str) else { return "ok\n".into() };
    match command {
        "show" => {
            let target = fields.get(1).map(String::as_str).unwrap_or_default();
            if target.is_empty() {
                "no IPC targets registered (pure-Rust engine stub)\n".into()
            } else {
                format!("error\tNo IPC target {target:?} (pure-Rust engine stub: IpcHandler bridge pending)\n")
            }
        }
        "call" => {
            let target = fields.get(1).map(String::as_str).unwrap_or_default();
            let function = fields.get(2).map(String::as_str).unwrap_or_default();
            format!("error\tIPC call to {target}.{function} is not available in the pure-Rust engine yet (IpcHandler bridge pending)\n")
        }
        "prop" => {
            let target = fields.get(1).map(String::as_str).unwrap_or_default();
            let property = fields.get(2).map(String::as_str).unwrap_or_default();
            format!("error\tIPC property {target}.{property} is not available in the pure-Rust engine yet (IpcHandler bridge pending)\n")
        }
        "wait" | "listen" => {
            let target = fields.get(1).map(String::as_str).unwrap_or_default();
            let signal = fields.get(2).map(String::as_str).unwrap_or_default();
            format!("error\tIPC signal {target}.{signal} is not available in the pure-Rust engine yet (IpcHandler bridge pending)\n")
        }
        other => format!("error\tunknown IPC command {other:?}\n"),
    }
}

/// Start accepting CLI IPC requests on `path` in a detached thread.
pub fn start_server(path: PathBuf) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    std::thread::Builder::new().name("Kani-ipc".into()).spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let _ = serve_stream(stream);
        }
    })?;
    Ok(())
}

fn serve_stream(mut stream: UnixStream) -> std::io::Result<()> {
    let reader_stream = stream.try_clone()?;
    let mut reader = BufReader::new(reader_stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let response = handle_line(&line);
    stream.write_all(response.as_bytes())?;
    stream.flush()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcError {
    Unreachable(String),
    Reply(String),
}

impl std::fmt::Display for IpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IpcError::Unreachable(msg) | IpcError::Reply(msg) => f.write_str(msg),
        }
    }
}

fn connect(instance_id: &str) -> Result<UnixStream, String> {
    let path = crate::instance::ipc_path(instance_id);
    UnixStream::connect(&path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound || e.kind() == std::io::ErrorKind::ConnectionRefused {
            format!("no IPC server at {} (pure-Rust engine stub)", path.display())
        } else {
            format!("{}: {e}", path.display())
        }
    })
}

/// Send one request to a running instance and return its text reply.
pub fn request(instance_id: &str, parts: &[&str]) -> Result<String, IpcError> {
    let mut stream = connect(instance_id).map_err(IpcError::Unreachable)?;
    let line = encode_request(parts);
    stream.write_all(line.as_bytes()).map_err(|e| IpcError::Unreachable(format!("write IPC request: {e}")))?;
    stream.flush().map_err(|e| IpcError::Unreachable(format!("flush IPC request: {e}")))?;
    let mut reply = String::new();
    use std::io::Read;
    stream.read_to_string(&mut reply).map_err(|e| IpcError::Unreachable(format!("read IPC reply: {e}")))?;
    if let Some(rest) = reply.strip_prefix("error\t") {
        Err(IpcError::Reply(rest.trim_end().to_string()))
    } else {
        Ok(reply.trim_end().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_protocol_round_trips_tabs_and_newlines() {
        let line = encode_request(&["call", "dev", "open", "a\tb\nc"]);
        let decoded = decode_request(&line);
        assert_eq!(decoded, vec!["call", "dev", "open", "a\tb\nc"]);
    }

    #[test]
    fn show_without_targets_reports_stub() {
        let reply = handle_line("show");
        assert!(reply.contains("no IPC targets"), "{reply}");
        let err = handle_line("call\tcli\techo\tx");
        assert!(err.starts_with("error\t"), "{err}");
    }
}
