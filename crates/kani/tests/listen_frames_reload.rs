//! CLI regressions for `ipc listen` across reload generations, `frames start
//! FILE` JSONL logging and `memory reclaim` over the real Unix socket.

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use kani_runtime::{IpcServer, Runtime, RuntimeConfig};
use kani_runtime::serde_json::{self, Value};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct TempEnv {
    root: PathBuf,
}
impl TempEnv {
    fn new() -> Self {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "kani-cli-gaps-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Self { root }
    }
    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
    fn cmd(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_Kani"));
        cmd.env("HOME", self.path("home"))
            .env("XDG_CONFIG_HOME", self.path("config"))
            .env("XDG_CONFIG_DIRS", self.path("config-dirs"))
            .env("XDG_DATA_HOME", self.path("data"))
            .env("XDG_CACHE_HOME", self.path("cache"))
            .env("XDG_STATE_HOME", self.path("state"))
            .env("XDG_RUNTIME_DIR", self.path("run"))
            .env("KANI_HEADLESS", "1")
            .env("NO_COLOR", "1")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY")
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("QS_CONFIG_PATH")
            .env_remove("QS_CONFIG_NAME")
            .env_remove("QS_MANIFEST");
        cmd
    }
}
impl Drop for TempEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const QML: &str = r#"
import QtQuick
import Quickshell
import Quickshell.Io
ShellRoot {
    id: root
    PanelWindow { implicitWidth: 100; implicitHeight: 20 }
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
    }
    function spam() {
        Quickshell.execDetached(["/bin/true"]);
        Quickshell.execDetached(["/bin/false"]);
    }
}
"#;

struct Live {
    runtime: Runtime,
    server: IpcServer,
    _lock: std::fs::File,
    env: TempEnv,
}

fn setup() -> Live {
    let env = TempEnv::new();
    let base = env.path("run/quickshell");
    let id = "testinst";
    let dir = base.join("by-id").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let info = format!(
        "instance_id={id}\nconfig_path={}\nshell_id=test\napp_id=org.quickshell\ndisplay=unk\nlaunch_time_ms=1700000000000\npid={}\n",
        env.path("shell.qml").display(),
        std::process::id()
    );
    std::fs::write(dir.join("instance.info"), &info).unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(dir.join("instance.lock"))
        .unwrap();
    lock.set_len(0).unwrap();
    (&lock).write_all(info.as_bytes()).unwrap();
    let mut flock: libc::flock = unsafe { std::mem::zeroed() };
    flock.l_type = libc::F_WRLCK as libc::c_short;
    flock.l_whence = libc::SEEK_SET as libc::c_short;
    assert_eq!(
        unsafe { libc::fcntl(lock.as_raw_fd(), libc::F_SETLK, &flock) },
        0
    );
    std::fs::create_dir_all(base.join("by-pid")).unwrap();
    std::os::unix::fs::symlink(
        std::fs::canonicalize(&dir).unwrap(),
        base.join("by-pid").join(std::process::id().to_string()),
    )
    .unwrap();
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime.load_str(QML).unwrap();
    let server = IpcServer::bind(dir.join("ipc.sock"), id).unwrap();
    runtime.attach_ipc_server(server.clone());
    runtime.ipc_sync();
    Live {
        runtime,
        server,
        _lock: lock,
        env,
    }
}

fn pump_child(live: &mut Live, child: &mut std::process::Child) -> std::process::ExitStatus {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        live.runtime.poll_ipc();
        live.runtime.engine_mut().flush();
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        assert!(Instant::now() < deadline, "timed out waiting for Kani child");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn finish(mut child: std::process::Child, status: std::process::ExitStatus) -> Output {
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    if let Some(mut pipe) = child.stdout.take() {
        let _ = pipe.read_to_end(&mut stdout);
    }
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_end(&mut stderr);
    }
    Output {
        status,
        stdout,
        stderr,
    }
}

fn run(live: &mut Live, args: &[&str]) -> Output {
    let mut child = live
        .env
        .cmd()
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let status = pump_child(live, &mut child);
    finish(child, status)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn ipc_listen_resubscribes_across_reload_and_exits_cleanly() {
    let mut live = setup();
    let mut child = live
        .env
        .cmd()
        .args(["ipc", "--id", "testinst", "listen", "demo", "changed"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while live.runtime.ipc_stats().subscriptions == 0 {
        live.runtime.poll_ipc();
        live.runtime.engine_mut().flush();
        assert!(Instant::now() < deadline, "listen never subscribed");
        std::thread::sleep(Duration::from_millis(5));
    }
    live.runtime
        .ipc_call("demo", "increment", &[serde_json::json!(1)])
        .unwrap();
    live.runtime.poll_ipc();

    // Real reload: registry/server generation increments and the listening
    // client must re-subscribe automatically and keep receiving events.
    let generation_before = live.server.generation();
    live.runtime.reload_str(QML).unwrap();
    assert!(live.server.generation() > generation_before);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        live.runtime.poll_ipc();
        live.runtime.engine_mut().flush();
        if live.runtime.ipc_stats().subscriptions == 1 {
            break;
        }
        assert!(Instant::now() < deadline, "listen did not re-subscribe after reload");
        std::thread::sleep(Duration::from_millis(5));
    }
    // No duplicate subscriptions: exactly one active listener.
    assert_eq!(live.runtime.ipc_stats().subscriptions, 1);
    live.runtime
        .ipc_call("demo", "increment", &[serde_json::json!(2)])
        .unwrap();
    live.runtime.poll_ipc();
    // Let the second event flush through the socket.
    for _ in 0..20 {
        live.runtime.poll_ipc();
        std::thread::sleep(Duration::from_millis(5));
    }
    // Ctrl-C exits cleanly with code 0.
    unsafe {
        libc::kill(child.id() as i32, libc::SIGINT);
    }
    let status = pump_child(&mut live, &mut child);
    let out = finish(child, status);
    assert!(out.status.success(), "stderr: {}", text(&out.stderr));
    let rendered = text(&out.stdout);
    let lines: Vec<&str> = rendered.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    assert_eq!(lines, vec!["3", "4"], "stdout: {rendered:?}");
    assert!(live.runtime.ipc_stats().subscriptions <= 1);
}

#[test]
fn ipc_listen_eof_exits_cleanly_after_bounded_retries() {
    let mut live = setup();
    let mut child = live
        .env
        .cmd()
        .args(["ipc", "--id", "testinst", "listen", "demo", "changed"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while live.runtime.ipc_stats().subscriptions == 0 {
        live.runtime.poll_ipc();
        live.runtime.engine_mut().flush();
        assert!(Instant::now() < deadline, "listen never subscribed");
        std::thread::sleep(Duration::from_millis(5));
    }
    live.server.shutdown();
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        live.runtime.poll_ipc();
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "listen did not exit on EOF");
        std::thread::sleep(Duration::from_millis(5));
    };
    let out = finish(child, status);
    assert!(out.status.success(), "stderr: {}", text(&out.stderr));
}

#[test]
fn cli_frames_file_logging_and_memory_reclaim_over_ipc() {
    let mut live = setup();
    let log = live.env.path("frames.jsonl");
    let log_str = log.to_str().unwrap().to_string();

    let out = run(&mut live, &["frames", "--id", "testinst", "start", &log_str]);
    assert!(out.status.success(), "stderr: {}", text(&out.stderr));
    assert!(text(&out.stdout).contains("file="), "{}", text(&out.stdout));
    assert_eq!(std::fs::metadata(&log).unwrap().len(), 0);

    live.runtime.tick(16.0);
    live.runtime.tick(16.0);
    let out = run(&mut live, &["frames", "--id", "testinst", "stats"]);
    assert!(out.status.success(), "stderr: {}", text(&out.stderr));
    let stats = text(&out.stdout);
    assert!(stats.contains("logging=true"), "{stats}");
    assert!(stats.contains("lines="), "{stats}");
    let lines: Vec<Value> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    for line in &lines {
        assert!(line["timestamp_ms"].as_u64().unwrap() > 0);
        assert_eq!(line["frame_ms"], serde_json::json!(16.0));
        assert!(line["window"].is_object());
    }

    // Reload preserves the frame log (open file + enabled meter).
    live.runtime.reload_str(QML).unwrap();
    live.runtime.tick(16.0);
    let out = run(&mut live, &["frames", "--id", "testinst", "stop"]);
    assert!(out.status.success(), "stderr: {}", text(&out.stderr));
    assert!(text(&out.stdout).contains("enabled=false"));
    assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 3);

    // memory reclaim runs over IPC and reports before/after cache stats.
    let root = live.runtime.root().unwrap();
    live.runtime
        .engine_mut()
        .invoke(root, "spam", vec![])
        .unwrap();
    live.runtime.engine_mut().flush();
    assert_eq!(live.runtime.exec_log().len(), 2);
    let out = run(&mut live, &["memory", "--id", "testinst", "reclaim"]);
    assert!(out.status.success(), "stderr: {}", text(&out.stderr));
    let rendered = text(&out.stdout);
    assert!(rendered.contains("memory reclaim"), "{rendered}");
    assert!(rendered.contains("caches 2 -> 0 entries") || rendered.contains("reclaimed"), "{rendered}");
    assert!(live.runtime.exec_log().is_empty());
}

#[allow(dead_code)]
fn _unused(_: &Path) {}
