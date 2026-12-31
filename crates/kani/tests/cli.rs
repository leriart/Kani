//! CLI and headless-launch tests for the pure-Rust `kani` binary.
//!
//! Every invocation gets a throwaway HOME/XDG tree and `KANI_HEADLESS=1`, with session variables
//! removed, so tests never touch a live Wayland compositor, D-Bus session or user directory.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct TempEnv {
    root: PathBuf,
}

impl TempEnv {
    fn new() -> Self {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("kani-cli-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn write(&self, rel: &str, contents: &str) -> PathBuf {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, contents).unwrap();
        path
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
            // Mesa's Vulkan/GL drivers write shader caches under
            // XDG_CACHE_HOME even for offscreen probes; tests assert that
            // Kani itself leaves user directories untouched.
            .env("MESA_SHADER_CACHE_DISABLE", "true")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY")
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("KANI_ENGINE")
            .env_remove("KANI_TICKS")
            .env_remove("KANI_SCREENS")
            .env_remove("KANI_QML_DEBUG")
            .env_remove("QS_CONFIG_PATH")
            .env_remove("QS_CONFIG_NAME")
            .env_remove("QS_MANIFEST")
            .env_remove("QS_APP_ID")
            .env_remove("QS_ICON_THEME");
        cmd
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd().args(args).output().expect("run kani")
    }
}

impl Drop for TempEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn assert_ok(out: &Output) {
    assert!(out.status.success(), "expected success, got {:?}\nstdout: {}\nstderr: {}", out.status, stdout(out), stderr(out));
}

const GOOD_QML: &str = "import QtQuick\nRectangle {\n    width: 10\n    height: 10\n}\n";

#[test]
fn version_and_help_surface() {
    let env = TempEnv::new();
    let out = env.run(&["--version"]);
    assert_ok(&out);
    let text = stdout(&out);
    assert!(text.starts_with("Quickshell 0.3.2 "), "{text}");
    assert!(text.contains("distributed by kani"), "{text}");

    let out = env.run(&["-v", "--version"]);
    assert_ok(&out);
    let text = stdout(&out);
    assert!(text.contains("Engine: rs (pure Rust, no Qt)"), "{text}");
    assert!(text.contains("Compiler:"), "{text}");
    assert!(text.contains("Compile Flags:"), "{text}");

    let out = env.run(&["--help"]);
    assert_ok(&out);
    let text = stdout(&out);
    assert!(text.contains("Kani [OPTIONS] [SUBCOMMAND]"), "{text}");
    assert!(text.contains("--check"), "{text}");

    let out = env.run(&["check", "--help"]);
    assert_ok(&out);
    assert!(stdout(&out).contains("Kani check [OPTIONS]"), "{}", stdout(&out));

    let out = env.run(&["--private-check-compat"]);
    assert_ok(&out);
    assert!(stdout(&out).is_empty());
}

#[test]
fn check_reports_ok_and_syntax_errors() {
    let env = TempEnv::new();
    let good = env.write("shell.qml", GOOD_QML);
    let out = env.run(&["-p", good.to_str().unwrap(), "check"]);
    assert_ok(&out);
    assert!(stdout(&out).contains("1 files checked, 0 errors"), "{}", stdout(&out));

    let out = env.run(&["-p", good.to_str().unwrap(), "--check"]);
    assert_ok(&out);
    assert!(stdout(&out).contains("1 files checked, 0 errors"), "{}", stdout(&out));

    let broken = env.write("broken/shell.qml", "import QtQuick\nRectangle {\n    width: 10\n");
    let out = env.run(&["-p", broken.to_str().unwrap(), "check"]);
    assert_eq!(out.status.code(), Some(1), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("shell.qml:"), "{text}");
    assert!(text.contains("1 files checked, 1 errors"), "{text}");

    // Syntax errors in a file that is scanned but never instantiated are still reported.
    let dir = env.path("tree");
    env.write(
        "tree/shell.qml",
        "import QtQuick\nimport \"parts\"\nRectangle {\n    width: 10\n}\n",
    );
    env.write("tree/parts/Broken.qml", "import QtQuick\nRectangle {\n    width: 10\n");
    let out = env.run(&["-p", dir.join("shell.qml").to_str().unwrap(), "check"]);
    assert_eq!(out.status.code(), Some(1));
    let text = stdout(&out);
    assert!(text.contains("parts/Broken.qml:"), "{text}");
    assert!(text.contains("2 files checked, 1 errors"), "{text}");
}

#[test]
fn missing_config_and_invalid_pragma_exit_codes() {
    let env = TempEnv::new();
    let missing = env.path("does-not-exist.qml");
    let out = env.run(&["-p", missing.to_str().unwrap(), "check"]);
    assert_eq!(out.status.code(), Some(255));
    assert!(stdout(&out).contains("Could not open config file"), "{}", stdout(&out));

    let bad_pragma = env.write("bad/shell.qml", "//@ pragma Env NOPE\nimport QtQuick\nRectangle {}\n");
    let out = env.run(&["-p", bad_pragma.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("not in the form"), "{}", stderr(&out));
}

#[test]
fn headless_launch_is_deterministic_and_lean() {
    let env = TempEnv::new();
    let shell = env.write("shell.qml", GOOD_QML);
    let out = env.run(&["-p", shell.to_str().unwrap()]);
    assert_ok(&out);
    let text = stdout(&out);
    assert!(text.contains("Configuration loaded: Rectangle"), "{text}");
    assert!(text.contains("[rs headless]"), "{text}");
    // Headless launch must not write into user/session directories.
    assert!(!env.path("run/quickshell").exists());
    assert!(!env.path("data").exists());
    assert!(!env.path("state").exists());
    assert!(!env.path("cache").exists());

    let out = env
        .cmd()
        .env("KANI_TICKS", "0")
        .args(["-p", shell.to_str().unwrap()])
        .output()
        .unwrap();
    assert_ok(&out);
    assert!(stdout(&out).contains("Configuration loaded: Rectangle"));
}

#[test]
fn kani_engine_qt_warns_and_falls_back_to_rs() {
    let env = TempEnv::new();
    let shell = env.write("shell.qml", GOOD_QML);
    let out = env
        .cmd()
        .env("KANI_ENGINE", "qt")
        .args(["-p", shell.to_str().unwrap()])
        .output()
        .unwrap();
    assert_ok(&out);
    assert!(stderr(&out).contains("KANI_ENGINE=qt is not available"), "{}", stderr(&out));
    assert!(stdout(&out).contains("Configuration loaded: Rectangle"), "{}", stdout(&out));

    let out = env
        .cmd()
        .env("KANI_ENGINE", "rs")
        .args(["-p", shell.to_str().unwrap()])
        .output()
        .unwrap();
    assert_ok(&out);
    assert!(!stderr(&out).contains("KANI_ENGINE"), "{}", stderr(&out));
}

#[test]
fn named_config_lookup_uses_xdg_config_home() {
    let env = TempEnv::new();
    env.write("config/quickshell/demo/shell.qml", GOOD_QML);
    let out = env.run(&["-c", "demo", "check"]);
    assert_ok(&out);
    assert!(stdout(&out).contains("1 files checked, 0 errors"), "{}", stdout(&out));

    let out = env.run(&["-c", "demo"]);
    assert_ok(&out);
    assert!(stdout(&out).contains("Configuration loaded: Rectangle"), "{}", stdout(&out));

    let out = env.run(&["-c", "missing"]);
    assert_eq!(out.status.code(), Some(255));
    assert!(stdout(&out).contains("Could not find \"missing\""), "{}", stdout(&out));
}

#[test]
fn list_ipc_log_and_stubs_work_without_a_session() {
    let env = TempEnv::new();

    let out = env.run(&["list", "--all"]);
    assert_ok(&out);
    assert!(stdout(&out).contains("No running instances."), "{}", stdout(&out));

    let out = env.run(&["list", "--all", "--json"]);
    assert_ok(&out);
    // Preserve upstream's empty-list message even when --json is passed.
    assert!(stdout(&out).contains("No running instances."), "{}", stdout(&out));

    let out = env.run(&["ipc"]);
    assert_eq!(out.status.code(), Some(106));
    assert!(stderr(&out).contains("A subcommand is required"), "{}", stderr(&out));

    let out = env.run(&["ipc", "--pid", "999999", "show"]);
    assert_eq!(out.status.code(), Some(255));
    assert!(stdout(&out).contains("No instance found for pid 999999"), "{}", stdout(&out));

    let out = env.run(&["kill", "--pid", "999999"]);
    assert_eq!(out.status.code(), Some(255));

    let out = env.run(&["memory"]);
    assert_ok(&out);
    assert!(stdout(&out).contains("pure-Rust"), "{}", stdout(&out));

    let out = env.run(&["frames"]);
    assert_ok(&out);
    assert!(stdout(&out).contains("frame meter"), "{}", stdout(&out));

    let out = env.run(&["ui"]);
    assert_ok(&out);
    assert!(stdout(&out).contains("headless"), "{}", stdout(&out));

    let log = env.write("cli.log", "WARN\t1700000000000\tqml\tfile:///tmp/x.qml:1: oops\n");
    let out = env.run(&["log", log.to_str().unwrap()]);
    assert_ok(&out);
    assert!(stdout(&out).contains("oops"), "{}", stdout(&out));

    let out = env.run(&["log", env.path("nope.log").to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(255));
}

#[test]
fn cli_parse_errors_keep_cli11_codes() {
    let env = TempEnv::new();
    let out = env.run(&["list", "--bogus"]);
    assert_eq!(out.status.code(), Some(109));
    let out = env.run(&["-p", "/a", "-c", "b"]);
    assert_eq!(out.status.code(), Some(108));
    let out = env.run(&["ipc", "call", "audio", "step", "-5"]);
    // Valid negative-number argument, but no instance exists in the isolated runtime dir.
    assert_eq!(out.status.code(), Some(255));
}

#[test]
fn fixture_shell_check_smoke() {
    // Keep the CLI usable on a plain directory path (it appends shell.qml).
    let env = TempEnv::new();
    let dir = env.path("dir-shell");
    env.write("dir-shell/shell.qml", GOOD_QML);
    assert!(Path::new(&dir).is_dir());
    let out = env.run(&["-p", dir.to_str().unwrap(), "check"]);
    assert_ok(&out);
    assert!(stdout(&out).contains("1 files checked, 0 errors"), "{}", stdout(&out));
}


const MULTI_WINDOW_QML: &str = r##"
import QtQuick
import Quickshell
import Quickshell.Wayland

ShellRoot {
    PanelWindow {
        id: bar
        screen: Quickshell.screens[0]
        color: "#101010"
        exclusiveZone: 40
        implicitWidth: 1920
        implicitHeight: 40
        anchors { top: true; left: true; right: true }
        WlrLayershell.layer: WlrLayer.Top
        WlrLayershell.namespace: "panel"
        Rectangle { x: 4; y: 4; width: 10; height: 10; color: "#ff0000" }
    }
    PanelWindow {
        id: wallpaper
        screen: Quickshell.screens[0]
        color: "transparent"
        exclusiveZone: -2
        implicitWidth: 1920
        implicitHeight: 1080
        anchors { top: true; bottom: true; left: true; right: true }
        WlrLayershell.layer: WlrLayer.Background
        WlrLayershell.namespace: "wallpaper"
        mask: Region { x: 0; y: 0; width: 0; height: 0 }
        Rectangle { x: 2; y: 2; width: 20; height: 20; color: "#00ff00" }
    }
    PopupWindow {
        id: menu
        visible: true
        implicitWidth: 100
        implicitHeight: 60
        grabFocus: true
        anchor.item: bar
        anchor.rect.x: 10
        anchor.rect.y: 40
        anchor.rect.width: 20
        anchor.rect.height: 10
        anchor.gravity: Edges.Bottom
    }
}
"##;

#[test]
fn headless_multi_window_session_and_status_commands() {
    let env = TempEnv::new();
    let shell = env.write("multi/shell.qml", MULTI_WINDOW_QML);
    let two_screens = "DP-1:1920x1080@1,HDMI-A-1:2560x1440@1.5";

    let out = env
        .cmd()
        .env("KANI_SCREENS", two_screens)
        .args(["-p", shell.to_str().unwrap()])
        .output()
        .unwrap();
    assert_ok(&out);
    let text = stdout(&out);
    assert!(text.contains("Configuration loaded: ShellRoot"), "{text}");
    assert!(
        text.contains(
            "Session: 2 windows, 1 popups (1 planned popups), 2 screens, 3 manifest windows"
        ),
        "{text}"
    );
    assert!(text.contains("Offscreen render:"), "{text}");
    assert!(!env.path("run/quickshell").exists());
    assert!(!env.path("data").exists());
    assert!(!env.path("state").exists());
    assert!(!env.path("cache").exists());

    let out = env
        .cmd()
        .env("KANI_SCREENS", two_screens)
        .args(["-p", shell.to_str().unwrap(), "check"])
        .output()
        .unwrap();
    assert_ok(&out);
    let text = stdout(&out);
    assert!(text.contains("Runtime plan: 3 windows"), "{text}");
    assert!(text.contains("Bar=1"), "{text}");
    assert!(text.contains("Popup=1"), "{text}");
    assert!(text.contains("0 errors"), "{text}");
    assert!(!text.contains("unknown QML type"), "{text}");

    let out = env
        .cmd()
        .env("KANI_SCREENS", two_screens)
        .args(["-p", shell.to_str().unwrap(), "ui"])
        .output()
        .unwrap();
    assert_ok(&out);
    let text = stdout(&out);
    assert!(text.contains("pure-Rust headless session"), "{text}");
    assert!(
        text.contains("2 windows, 1 popups (1 planned popups), 2 screens"),
        "{text}"
    );
    assert!(text.contains("Bar DP-1 bar"), "{text}");
    assert!(text.contains("Wallpaper DP-1 wallpaper"), "{text}");

    let out = env
        .cmd()
        .env("KANI_SCREENS", two_screens)
        .args(["-p", shell.to_str().unwrap(), "frames"])
        .output()
        .unwrap();
    assert_ok(&out);
    let text = stdout(&out);
    assert!(text.contains("frame meter"), "{text}");
    assert!(
        text.contains("2 windows, 1 popups (1 planned popups), 2 screens"),
        "{text}"
    );

    let out = env
        .cmd()
        .env("KANI_SCREENS", two_screens)
        .args(["-p", shell.to_str().unwrap(), "memory"])
        .output()
        .unwrap();
    assert_ok(&out);
    let text = stdout(&out);
    assert!(text.contains("pure-Rust"), "{text}");
    assert!(
        text.contains("2 windows, 1 popups (1 planned popups), 2 screens"),
        "{text}"
    );
}

fn kabuto_root() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("QML_RUNTIME_KABUTO_ROOT").map(PathBuf::from),
        std::env::var_os("QML_SYNTAX_KABUTO_ROOT").map(PathBuf::from),
        Some(PathBuf::from("/home/lerit/Documentos/GitHub/kabuto-shell")),
    ];
    for candidate in candidates.into_iter().flatten() {
        if candidate.join("shell.qml").is_file() {
            return Some(candidate);
        }
    }
    None
}

#[test]
fn headless_kabuto_shell_reports_multi_screen_session() {
    let Some(root) = kabuto_root() else {
        eprintln!("skipping: Kabuto root not found");
        return;
    };
    let env = TempEnv::new();
    let shell = root.join("shell.qml");
    let two_screens = "DP-1:1920x1080@1,HDMI-A-1:2560x1440@1.5";
    let out = env
        .cmd()
        .env("KANI_SCREENS", two_screens)
        .env("KANI_TICKS", "1")
        .args(["-p", shell.to_str().unwrap()])
        .output()
        .expect("run kani on Kabuto");
    assert_ok(&out);
    let text = stdout(&out);
    assert!(text.contains("Configuration loaded: ShellRoot"), "{text}");
    assert!(text.contains("2 screens"), "{text}");
    assert!(text.contains("manifest windows"), "{text}");
    // At least bar+dock+wallpaper+corner strips per screen exist in the plan.
    let session_line = text
        .lines()
        .find(|line| line.starts_with("Session:"))
        .expect("session report line");
    let windows: usize = session_line
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    assert!(windows >= 10, "unexpected Kabuto window count: {session_line}");
    assert!(!env.path("run/quickshell").exists());
    assert!(!env.path("data").exists());
    assert!(!env.path("state").exists());
    // Persistent QML AST cache is the only allowed cache write, confined to
    // the isolated XDG_CACHE_HOME.
    assert!(env.path("cache/kani/qml-cache").is_dir());
}
