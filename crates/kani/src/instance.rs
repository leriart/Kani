//! Per-instance runtime layout for the pure-Rust `Kani` CLI.
//!
//! The layout matches Quickshell/kani so `Kani list`/`status` style tooling can find instances:
//! `$XDG_RUNTIME_DIR/quickshell/by-id/<instance>/{instance.lock,instance.info,ipc.sock}` with
//! symlinks `by-shell/<shell id>/<instance>`, `by-pid/<pid>` and `by-path/<path id>`.
//!
//! The old implementation encoded `InstanceInfo` with Qt's QDataStream and relied on the Qt
//! runtime. This pure-Rust version keeps the same directory layout and fcntl lock semantics but
//! stores the metadata as a tiny escaped text record.

use std::fs::File;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InstanceInfo {
    pub instance_id: String,
    pub config_path: String,
    pub shell_id: String,
    pub app_id: String,
    pub launch_time_ms: i64,
    pub pid: i32,
    pub display: String,
}

fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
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

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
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

impl InstanceInfo {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = String::new();
        let fields = [
            ("instance_id", self.instance_id.as_str()),
            ("config_path", self.config_path.as_str()),
            ("shell_id", self.shell_id.as_str()),
            ("app_id", self.app_id.as_str()),
            ("display", self.display.as_str()),
        ];
        for (key, value) in fields {
            out.push_str(key);
            out.push('=');
            out.push_str(&escape(value));
            out.push('\n');
        }
        out.push_str(&format!("launch_time_ms={}\npid={}\n", self.launch_time_ms, self.pid));
        out.into_bytes()
    }

    pub fn decode(data: &[u8]) -> Result<Self, String> {
        let text = std::str::from_utf8(data).map_err(|e| format!("instance metadata is not UTF-8: {e}"))?;
        let mut info = InstanceInfo::default();
        let mut seen = [false; 7];
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            match key {
                "instance_id" => {
                    info.instance_id = unescape(value);
                    seen[0] = true;
                }
                "config_path" => {
                    info.config_path = unescape(value);
                    seen[1] = true;
                }
                "shell_id" => {
                    info.shell_id = unescape(value);
                    seen[2] = true;
                }
                "app_id" => {
                    info.app_id = unescape(value);
                    seen[3] = true;
                }
                "launch_time_ms" => {
                    info.launch_time_ms = value.parse().map_err(|_| "invalid launch_time_ms".to_string())?;
                    seen[4] = true;
                }
                "pid" => {
                    info.pid = value.parse().map_err(|_| "invalid pid".to_string())?;
                    seen[5] = true;
                }
                "display" => {
                    info.display = unescape(value);
                    seen[6] = true;
                }
                _ => {}
            }
        }
        if seen.iter().all(|s| *s) {
            Ok(info)
        } else {
            Err("incomplete instance metadata".into())
        }
    }
}

/// `$XDG_RUNTIME_DIR/quickshell` (or `/run/user/<uid>/quickshell`).
pub fn base_run_dir() -> PathBuf {
    let runtime = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })),
    };
    runtime.join("quickshell")
}

pub fn ipc_path(instance_id: &str) -> PathBuf {
    base_run_dir().join("by-id").join(instance_id).join("ipc.sock")
}

/// Same string upstream records and filters instances by.
pub fn display_connection() -> String {
    let get = |v| std::env::var(v).ok().filter(|s| !s.is_empty());
    match (get("WAYLAND_DISPLAY"), get("DISPLAY")) {
        (Some(w), _) => format!("wayland/{w}"),
        (None, Some(x)) => format!("x11/{x}"),
        _ => "unk".into(),
    }
}

/// Absolute path without resolving symlinks or `..` through them (QFileInfo::absoluteFilePath).
pub fn absolute_path(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(path) };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// Deterministic path id (FNV-1a 64-bit hex). The old build hashed with MD5 for Qt's cache;
/// pure-Rust registry only needs a stable, collision-resistant directory name.
pub fn path_id(config_path: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in config_path.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// Least significant digit first, as upstream's base36Encode.
fn base36(mut n: u64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut s = String::new();
    loop {
        s.push(DIGITS[(n % 36) as usize] as char);
        n /= 36;
        if n == 0 {
            return s;
        }
    }
}

pub fn new_info(config_path: &str, shell_id: &str, app_id: Option<&str>) -> InstanceInfo {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let pid = std::process::id();
    InstanceInfo {
        instance_id: base36(pid as u64) + &base36(now.as_secs()),
        config_path: config_path.into(),
        shell_id: shell_id.into(),
        app_id: app_id.unwrap_or("org.quickshell").into(),
        launch_time_ms: now.as_millis() as i64,
        pid: pid as i32,
        display: display_connection(),
    }
}

struct Current {
    dir: PathBuf,
    _lock: File,
}

static CURRENT: OnceLock<Current> = OnceLock::new();

#[allow(dead_code)]
pub fn current() -> Option<&'static Path> {
    CURRENT.get().map(|c| c.dir.as_path())
}

fn relink(target: &Path, link: &Path) -> std::io::Result<()> {
    let _ = std::fs::remove_file(link);
    std::os::unix::fs::symlink(target, link)
}

/// fcntl write lock over the whole file: F_SETLK takes it, F_GETLK reports who holds it.
fn write_lock(file: &File, cmd: libc::c_int) -> (libc::c_int, libc::flock) {
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    lock.l_type = libc::F_WRLCK as libc::c_short;
    lock.l_whence = libc::SEEK_SET as libc::c_short;
    let ret = unsafe { libc::fcntl(file.as_raw_fd(), cmd, &mut lock) };
    (ret, lock)
}

/// Creates this process's instance dir, lock and links. Returns the instance dir.
pub fn create(info: InstanceInfo) -> std::io::Result<PathBuf> {
    let base = base_run_dir();
    let dir = base.join("by-id").join(&info.instance_id);
    std::fs::create_dir_all(&dir)?;
    let mut lock = File::options().read(true).write(true).create(true).truncate(true).open(dir.join("instance.lock"))?;
    if write_lock(&lock, libc::F_SETLK).0 != 0 {
        return Err(std::io::Error::last_os_error());
    }
    lock.set_len(0)?;
    lock.write_all(&info.encode())?;
    lock.flush()?;
    std::fs::write(dir.join("instance.info"), info.encode())?;
    let canonical = std::fs::canonicalize(&dir)?;
    let shell_dir = base.join("by-shell").join(&info.shell_id);
    std::fs::create_dir_all(&shell_dir)?;
    relink(&canonical, &shell_dir.join(&info.instance_id))?;
    std::fs::create_dir_all(base.join("by-pid"))?;
    relink(&canonical, &base.join("by-pid").join(info.pid.to_string()))?;
    std::fs::create_dir_all(base.join("by-path"))?;
    relink(&std::fs::canonicalize(&shell_dir)?, &base.join("by-path").join(path_id(&info.config_path)))?;
    let _ = CURRENT.set(Current { dir: canonical.clone(), _lock: lock });
    Ok(canonical)
}

/// An instance dir's lock: its InstanceInfo and the pid holding the lock (-1 when dead).
pub fn check_lock(dir: &Path) -> Option<(i32, InstanceInfo)> {
    let file = File::open(dir.join("instance.lock")).ok()?;
    let (_, lock) = write_lock(&file, libc::F_GETLK);
    let pid = if lock.l_type == libc::F_UNLCK as libc::c_short { -1 } else { lock.l_pid };
    let data = std::fs::read(dir.join("instance.info")).ok()?;
    Some((pid, InstanceInfo::decode(&data).ok()?))
}

/// Instances under a by-path/by-shell dir: (live on `display` or any display when empty,
/// live on another display, dead), unsorted, like upstream collectInstances.
pub fn collect(dir: &Path, display: &str) -> (Vec<InstanceInfo>, Vec<InstanceInfo>, Vec<InstanceInfo>) {
    let (mut live, mut other, mut dead) = (vec![], vec![], vec![]);
    let Ok(entries) = std::fs::read_dir(dir) else { return (live, other, dead) };
    for e in entries.flatten() {
        if !e.path().is_dir() {
            continue;
        }
        let Some((pid, info)) = check_lock(&e.path()) else { continue };
        if pid == -1 {
            dead.push(info);
        } else if !display.is_empty() && info.display != display {
            other.push(info);
        } else {
            live.push(info);
        }
    }
    (live, other, dead)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base36_is_least_significant_first() {
        assert_eq!(base36(0), "0");
        assert_eq!(base36(36), "01");
        assert_eq!(base36(37 * 36 + 35), "z11");
    }

    #[test]
    fn info_round_trips() {
        let info = InstanceInfo {
            instance_id: "abc".into(),
            config_path: "/x/shell\nqml".into(),
            shell_id: "inir".into(),
            app_id: "org.quickshell".into(),
            launch_time_ms: 1_760_000_000_000,
            pid: 4242,
            display: "wayland/wayland-1".into(),
        };
        assert_eq!(InstanceInfo::decode(&info.encode()).unwrap(), info);
    }

    #[test]
    fn absolute_keeps_symlinks_and_drops_dots() {
        assert_eq!(absolute_path(Path::new("/a/./b/../c/shell.qml")), PathBuf::from("/a/c/shell.qml"));
    }

    #[test]
    fn path_id_is_stable() {
        assert_eq!(path_id("/x/shell.qml"), path_id("/x/shell.qml"));
        assert_ne!(path_id("/x/shell.qml"), path_id("/y/shell.qml"));
    }
}
