//! Small pure-Rust logger for the standalone `Kani` CLI.
//!
//! The full Qt build had a binary qslog encoder and per-instance log files on tmpfs. The
//! pure-Rust cutover keeps the same `Level`/`Message` model and the `Kani log`/`Kani errors`
//! commands, with a plain escaped-line log file format instead of the old binary stream.

use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Critical,
    Fatal,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Debug => "DEBUG",
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Critical => "CRITICAL",
            Level::Fatal => "FATAL",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "DEBUG" => Level::Debug,
            "INFO" => Level::Info,
            "WARN" => Level::Warn,
            "CRITICAL" => Level::Critical,
            "FATAL" => Level::Fatal,
            _ => return None,
        })
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Message {
    pub level: Level,
    pub category: String,
    pub body: String,
    /// Milliseconds since the epoch.
    pub time: i64,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn escape_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn unescape_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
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

fn encode_line(m: &Message) -> String {
    format!(
        "{}\t{}\t{}\t{}\n",
        m.level.as_str(),
        m.time,
        escape_field(&m.category),
        escape_field(&m.body)
    )
}

fn decode_line(line: &str) -> Option<Message> {
    let mut parts = line.splitn(4, '\t');
    let level = Level::parse(parts.next()?)?;
    let time = parts.next()?.parse().ok()?;
    let category = unescape_field(parts.next()?);
    let body = unescape_field(parts.next()?);
    Some(Message { level, category, body, time })
}

struct Logger {
    verbosity: u32,
    color: bool,
    timestamps: bool,
    sparse: bool,
    file: Option<PathBuf>,
}

impl Default for Logger {
    fn default() -> Self {
        Self { verbosity: 0, color: false, timestamps: false, sparse: false, file: None }
    }
}

fn logger() -> &'static Mutex<Logger> {
    static L: OnceLock<Mutex<Logger>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(Logger::default()))
}

/// Options from the command line (upstream `--log-rules`, `-v`, `--no-color`, `--log-times`).
pub fn configure(_extra_rules: &str, verbosity: u32, color: bool, timestamps: bool, sparse: bool) {
    if let Ok(mut l) = logger().lock() {
        l.verbosity = verbosity;
        l.color = color;
        l.timestamps = timestamps;
        l.sparse = sparse;
    }
}

/// Point the logger at the current instance's plain text log file.
pub fn init_file(path: PathBuf) {
    if let Ok(mut l) = logger().lock() {
        l.file = Some(path);
    }
}

pub fn format(msg: &Message, color: bool, timestamp: bool) -> String {
    let mut s = String::new();
    if timestamp {
        if color {
            s.push_str("\x1b[90m");
        }
        s.push_str(&format!("[{:>7}]", msg.time));
        if color {
            s.push_str("\x1b[0m ");
        } else {
            s.push(' ');
        }
    }
    if color && msg.level >= Level::Warn {
        s.push_str(if msg.level >= Level::Critical { "\x1b[31m" } else { "\x1b[33m" });
    }
    s.push_str(&msg.body);
    if color && msg.level >= Level::Warn {
        s.push_str("\x1b[0m");
    }
    s
}

/// A message from the CLI or shell.
pub fn emit(level: Level, category: &str, body: String) {
    let m = Message { level, category: category.to_string(), body, time: now_ms() };
    let l = match logger().lock() {
        Ok(l) => l,
        Err(e) => e.into_inner(),
    };
    let threshold = match l.verbosity {
        0 => Level::Warn,
        1 => Level::Info,
        _ => Level::Debug,
    };
    let shown = level >= threshold;
    if shown {
        println!("{}", format(&m, l.color, l.timestamps));
    }
    if let Some(path) = l.file.clone()
        && (shown || !l.sparse)
    {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = f.write_all(encode_line(&m).as_bytes());
        }
    }
}

/// Read the last `tail` lines (or all when `tail == 0`). A small polling follow mode keeps the
/// old CLI surface; it terminates when the file disappears.
pub fn read_file(path: &Path, tail: usize, follow: bool, _rules: &str, color: bool, timestamps: bool) -> i32 {
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("Could not open log {}: {e}", path.display());
            return 255;
        }
    };
    let mut text = String::new();
    if let Err(e) = file.read_to_string(&mut text) {
        eprintln!("Could not read log {}: {e}", path.display());
        return 255;
    }
    let lines: Vec<&str> = text.lines().collect();
    let skip = if tail > 0 && lines.len() > tail { lines.len() - tail } else { 0 };
    for line in &lines[skip..] {
        if let Some(m) = decode_line(line) {
            println!("{}", format(&m, color, timestamps));
        } else if !line.is_empty() {
            println!("{line}");
        }
    }
    if !follow {
        return 0;
    }
    let mut offset = text.len() as u64;
    loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        if !path.exists() {
            return 0;
        }
        let Ok(mut f) = std::fs::File::open(path) else { return 0 };
        if f.seek(SeekFrom::Start(offset)).is_err() {
            return 0;
        }
        let mut fresh = String::new();
        if f.read_to_string(&mut fresh).is_err() {
            return 0;
        }
        if fresh.is_empty() {
            continue;
        }
        offset += fresh.len() as u64;
        for line in fresh.lines() {
            if let Some(m) = decode_line(line) {
                println!("{}", format(&m, color, timestamps));
            } else if !line.is_empty() {
                println!("{line}");
            }
        }
    }
}

/// Replay every plain-log message. `follow` is accepted for API compatibility with `Kani errors`;
/// the CLI reads a snapshot (the old binary stream does not exist in the pure-Rust build).
pub fn each_message(path: &Path, _follow: bool, mut each: impl FnMut(&Message)) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("Could not read log {}: {e}", path.display()))?;
    for line in text.lines() {
        if let Some(m) = decode_line(line) {
            each(&m);
        }
    }
    Ok(())
}
