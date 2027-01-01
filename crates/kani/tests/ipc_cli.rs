//! End-to-end Unix-socket IPC and live diagnostics tests for the `Kani`
//! binary. A temporary runtime dir and private XDG tree keep every test away
//! from the live session.

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use kani_runtime::{IpcServer, Runtime, RuntimeConfig};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct TempEnv {
    root: PathBuf,
}

impl TempEnv {
    fn new() -> Self {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "kani-ipc-cli-test-{}-{n}",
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
import Quickshell
import Quickshell.Io
QtObject {
    IpcHandler {
        id: ipc
        target: "demo"
        property int count: 2
        signal changed(int value)
        function greet(name: string): string { return "hi " + name; }
        function increment(step: int): int {
            count = count + step;
            changed(count);
            return count;
        }
        function fail() { throw new Error("boom"); }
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
    let rc = unsafe { libc::fcntl(lock.as_raw_fd(), libc::F_SETLK, &flock) };
    assert_eq!(rc, 0, "lock instance.lock");
    std::fs::create_dir_all(base.join("by-pid")).unwrap();
    std::os::unix::fs::symlink(std::fs::canonicalize(&dir).unwrap(), base.join("by-pid").join(std::process::id().to_string())).unwrap();

    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime.load_str(QML).unwrap();
    let server = IpcServer::bind(dir.join("ipc.sock"), id).unwrap();
    runtime.attach_ipc_server(server.clone());
    runtime.ipc_sync();
    Live { runtime, server, _lock: lock, env }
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
    Output { status, stdout, stderr }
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
fn cli_ipc_show_call_prop_wait_listen_and_errors() {
    let mut live = setup();
    let out = run(&mut live, &["ipc", "--id", "testinst", "show"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let show = text(&out.stdout);
    assert!(show.contains("target: demo"), "{show}");
    assert!(show.contains("greet("), "{show}");
    assert!(show.contains("): string"), "{show}");
    assert!(show.contains("increment("), "{show}");
    assert!(show.contains("): int"), "{show}");
    assert!(show.contains("p count: int"), "{show}");
    assert!(show.contains("signal changed("), "{show}");

    let out = run(&mut live, &["ipc", "--id", "testinst", "show", "demo", "greet"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("greet"), "{}", text(&out.stdout));

    let out = run(&mut live, &["ipc", "--id", "testinst", "call", "demo", "greet", "bob"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout).trim(), "hi bob");

    let out = run(&mut live, &["ipc", "--id", "testinst", "prop", "get", "demo", "count"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout).trim(), "2");

    let out = run(&mut live, &["ipc", "--id", "testinst", "call", "demo", "increment", "3"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout).trim(), "5");

    let out = run(&mut live, &["ipc", "--id", "testinst", "call", "demo", "missing"]);
    assert_eq!(out.status.code(), Some(255));
    assert!(text(&out.stderr).contains("not found"), "{}", text(&out.stderr));

    // wait for one signal, triggered while the CLI child is connected.
    let mut child = live
        .env
        .cmd()
        .args(["ipc", "--id", "testinst", "wait", "demo", "changed"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while live.runtime.ipc_stats().subscriptions == 0 {
        live.runtime.poll_ipc();
        live.runtime.engine_mut().flush();
        assert!(Instant::now() < deadline, "wait never subscribed");
        std::thread::sleep(Duration::from_millis(5));
    }
    live.runtime.ipc_call("demo", "increment", &[kani_runtime::serde_json::json!(1)]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        live.runtime.poll_ipc();
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "wait did not finish");
        std::thread::sleep(Duration::from_millis(5));
    };
    let out = finish(child, status);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout).trim(), "6");

    // listen streams multiple events until a reload detaches the listener.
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
    live.runtime.ipc_call("demo", "increment", &[kani_runtime::serde_json::json!(1)]).unwrap();
    live.runtime.poll_ipc();
    live.runtime.ipc_call("demo", "increment", &[kani_runtime::serde_json::json!(1)]).unwrap();
    live.runtime.poll_ipc();
    live.server
        .notify_reload(live.server.generation().saturating_add(1));
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        live.runtime.poll_ipc();
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "listen did not detach");
        std::thread::sleep(Duration::from_millis(5));
    };
    let out = finish(child, status);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let rendered = text(&out.stdout);
    let lines: Vec<&str> = rendered.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    assert_eq!(lines, vec!["7", "8"]);
}

#[test]
fn cli_live_diagnostics_report_real_runtime_stats() {
    let mut live = setup();

    let out = run(&mut live, &["list", "--all"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let text_out = text(&out.stdout);
    assert!(text_out.contains("Instance testinst:"), "{text_out}");
    assert!(text_out.contains("Runtime: RSS "), "{text_out}");
    assert!(text_out.contains("objects"), "{text_out}");
    assert!(text_out.contains("IPC: 1 handler(s)"), "{text_out}");

    let out = run(&mut live, &["list", "--all", "--json"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let parsed: kani_runtime::serde_json::Value =
        kani_runtime::serde_json::from_str(&text(&out.stdout)).unwrap();
    let item = &parsed.as_array().unwrap()[0];
    assert_eq!(item["id"], "testinst");
    assert!(item["rss_kb"].as_u64().unwrap() > 0);
    assert!(item["objects"].as_u64().unwrap() > 0);
    assert_eq!(item["ipc_handlers"], 1);
    assert!(item["ipc_socket"].as_str().unwrap().ends_with("ipc.sock"));

    let out = run(&mut live, &["memory", "--id", "testinst"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let memory = text(&out.stdout);
    assert!(memory.contains("RSS "), "{memory}");
    assert!(memory.contains("live objects"), "{memory}");
    assert!(memory.contains("IPC 1 handler(s)"), "{memory}");

    let out = run(&mut live, &["frames", "--id", "testinst"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let frames = text(&out.stdout);
    assert!(frames.contains("frame meter"), "{frames}");
    assert!(frames.contains("count="), "{frames}");
    assert!(frames.contains("objects"), "{frames}");

    let out = run(&mut live, &["frames", "--id", "testinst", "start"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("enabled=true"), "{}", text(&out.stdout));
    let out = run(&mut live, &["frames", "--id", "testinst"]);
    assert!(text(&out.stdout).contains("enabled=true"), "{}", text(&out.stdout));

    let out = run(&mut live, &["ui", "--id", "testinst"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let ui = text(&out.stdout);
    assert!(ui.contains("pure-Rust headless session"), "{ui}");
    assert!(ui.contains("RSS "), "{ui}");
    assert!(ui.contains("objects"), "{ui}");
}

#[allow(dead_code)]
fn _unused(_: &Path) {}
