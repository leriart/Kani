//! Local management commands for the pure-Rust `Kani` binary: `paths`/`self path`,
//! `uninstall`/`self uninstall` and `doctor`.
//!
//! Everything here is headless-safe: it only inspects the filesystem/environment, and the
//! uninstall path refuses to touch anything that is not a Kani release bundle (`bin/Kani` plus
//! license/source markers), so a source checkouts' `target/` build is never deleted.

use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub exe: PathBuf,
    pub home: PathBuf,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub state_dir: PathBuf,
    pub runtime_dir: PathBuf,
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from)
}

impl Layout {
    pub fn from_env() -> Self {
        let home = env_path("HOME").unwrap_or_else(|| PathBuf::from("/"));
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("Kani"));
        let config_home = env_path("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        let data_home = env_path("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
        let cache_home = env_path("XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache"));
        let state_home = env_path("XDG_STATE_HOME").unwrap_or_else(|| home.join(".local/state"));
        let runtime_home = env_path("XDG_RUNTIME_DIR").unwrap_or_else(|| {
            // SAFETY: getuid is a thread-safe libc call.
            PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() }))
        });
        Self {
            exe,
            home,
            config_dir: config_home.join("quickshell"),
            data_dir: data_home.join("kani"),
            cache_dir: cache_home.join("kani").join("qml-cache"),
            state_dir: state_home.join("kani"),
            runtime_dir: runtime_home.join("quickshell"),
        }
    }

    fn cache_root(&self) -> &Path {
        self.cache_dir.parent().unwrap_or(&self.cache_dir)
    }
}

fn has_bundle_markers(root: &Path) -> bool {
    root.join("SOURCES").is_file()
        || root.join("share").join("licenses").is_dir()
        || root.join("share").join("kani").is_dir()
}

fn is_bundle_dir(root: &Path) -> bool {
    root.is_dir()
        && !root.symlink_metadata().map(|m| m.file_type().is_symlink()).unwrap_or(false)
        && root.join("bin").join("Kani").is_file()
        && has_bundle_markers(root)
}

/// If `exe` is `<bundle>/bin/Kani` inside a Kani release bundle, return `<bundle>`.
/// A `target/release/Kani` build or any other layout returns `None`.
pub fn bundle_root(exe: &Path) -> Option<PathBuf> {
    if exe.file_name()? != "Kani" {
        return None;
    }
    let bin = exe.parent()?;
    if bin.file_name()? != "bin" {
        return None;
    }
    let root = bin.parent()?;
    if root.as_os_str().is_empty() || !is_bundle_dir(root) {
        return None;
    }
    Some(root.to_path_buf())
}

fn read_install_meta(root: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let path = root.join("share").join("kani").join("install.conf");
    let Ok(text) = std::fs::read_to_string(path) else {
        return map;
    };
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    map
}

fn symlink_points_to(link_path: &Path, target_path: &Path) -> bool {
    let Ok(link) = std::fs::read_link(link_path) else {
        return false;
    };
    let resolved = if link.is_absolute() {
        link
    } else {
        link_path.parent().unwrap_or(Path::new("")).join(link)
    };
    match (std::fs::canonicalize(&resolved), std::fs::canonicalize(target_path)) {
        (Ok(a), Ok(b)) => a == b,
        _ => resolved == target_path,
    }
}

fn find_launcher(root: &Path, layout: &Layout) -> Option<PathBuf> {
    let bundle_exe = root.join("bin").join("Kani");
    let meta = read_install_meta(root);
    let mut candidates = Vec::new();
    if let Some(launcher) = meta.get("launcher").filter(|v| !v.is_empty()) {
        candidates.push(PathBuf::from(launcher));
    }
    if let Some(bin_dir) = meta.get("bin_dir").filter(|v| !v.is_empty()) {
        candidates.push(PathBuf::from(bin_dir).join("Kani"));
    }
    candidates.push(layout.home.join(".local").join("bin").join("Kani"));
    candidates.into_iter().find(|candidate| {
        candidate != &bundle_exe
            && candidate
                .symlink_metadata()
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
            && symlink_points_to(candidate, &bundle_exe)
    })
}

/// Paths report shared by `Kani paths` and `Kani self path`.
pub fn paths_report(layout: &Layout) -> String {
    let mut out = String::new();
    out.push_str(&format!("binary: {}\n", layout.exe.display()));
    match bundle_root(&layout.exe) {
        Some(root) => {
            out.push_str(&format!("install: {}\n", root.display()));
            match find_launcher(&root, layout) {
                Some(launcher) => out.push_str(&format!("launcher: {}\n", launcher.display())),
                None => out.push_str("launcher: not found\n"),
            }
        }
        None => out.push_str("install: not installed from a bundle\n"),
    }
    out.push_str(&format!("config: {}\n", layout.config_dir.display()));
    out.push_str(&format!("data: {}\n", layout.data_dir.display()));
    out.push_str(&format!("cache: {}\n", layout.cache_dir.display()));
    out.push_str(&format!("state: {}\n", layout.state_dir.display()));
    out.push_str(&format!("runtime: {}\n", layout.runtime_dir.display()));
    out
}

pub fn paths() -> i32 {
    let layout = Layout::from_env();
    print!("{}", paths_report(&layout));
    0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UninstallOptions {
    pub yes: bool,
    pub purge: bool,
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UninstallPlan {
    pub root: PathBuf,
    pub launcher: Option<PathBuf>,
    pub purge_dirs: Vec<PathBuf>,
}

/// Build a safe uninstall plan. `exe` must live at `<bundle>/bin/Kani` inside a Kani bundle.
pub fn plan_uninstall(exe: &Path, layout: &Layout, purge: bool) -> Result<UninstallPlan, String> {
    let root = bundle_root(exe).ok_or_else(|| {
        format!(
            "{} is not inside an installed Kani bundle (bin/Kani); refusing to remove anything",
            exe.display()
        )
    })?;
    let canonical_root = std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
    if canonical_root == Path::new("/")
        || (!layout.home.as_os_str().is_empty() && canonical_root == layout.home)
    {
        return Err(format!("refusing unsafe install root {}", root.display()));
    }
    let launcher = find_launcher(&root, layout);
    let mut purge_dirs = Vec::new();
    if purge {
        for dir in [
            layout.config_dir.clone(),
            layout.cache_root().to_path_buf(),
            layout.state_dir.clone(),
            layout.runtime_dir.clone(),
        ] {
            if !dir.as_os_str().is_empty()
                && dir != Path::new("/")
                && dir != layout.home
                && !purge_dirs.contains(&dir)
            {
                purge_dirs.push(dir);
            }
        }
    }
    Ok(UninstallPlan { root, launcher, purge_dirs })
}

fn remove_path(path: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() => {
            std::fs::remove_dir_all(path)?;
            Ok(true)
        }
        Ok(_) => {
            std::fs::remove_file(path)?;
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

pub fn apply_uninstall(plan: &UninstallPlan, dry_run: bool) -> Result<(), String> {
    let remove = |path: &Path, label: &str| -> Result<(), String> {
        if dry_run {
            println!("Would remove {label} {}", path.display());
            Ok(())
        } else {
            let existed = remove_path(path).map_err(|e| format!("could not remove {}: {e}", path.display()))?;
            if existed {
                println!("Removed {label} {}", path.display());
            }
            Ok(())
        }
    };
    if let Some(launcher) = &plan.launcher {
        remove(launcher, "launcher")?;
    }
    remove(&plan.root, "install directory")?;
    for dir in &plan.purge_dirs {
        remove(dir, "user data")?;
    }
    Ok(())
}

pub fn uninstall(options: UninstallOptions) -> i32 {
    let layout = Layout::from_env();
    let plan = match plan_uninstall(&layout.exe, &layout, options.purge) {
        Ok(plan) => plan,
        Err(message) => {
            eprintln!("{message}");
            return 1;
        }
    };
    if options.dry_run {
        if let Err(message) = apply_uninstall(&plan, true) {
            eprintln!("{message}");
            return 1;
        }
        if !options.purge {
            println!("Would preserve user config at {}", layout.config_dir.display());
        }
        return 0;
    }
    if !options.yes {
        if !std::io::stdin().is_terminal() {
            eprintln!("Refusing to uninstall without --yes (stdin is not a terminal).");
            return 2;
        }
        print!("Remove Kani installation at {}? [y/N] ", plan.root.display());
        let _ = std::io::stdout().flush();
        let mut answer = String::new();
        if std::io::stdin().read_line(&mut answer).is_err() {
            eprintln!("Could not read confirmation; nothing removed.");
            return 1;
        }
        if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            println!("Cancelled; nothing removed.");
            return 1;
        }
    }
    if let Err(message) = apply_uninstall(&plan, false) {
        eprintln!("{message}");
        return 1;
    }
    if !options.purge {
        println!("Preserved user config at {}", layout.config_dir.display());
        println!("Use --purge to also remove user config, cache and state.");
    }
    0
}

fn ldd_summary(exe: &Path) -> (String, String) {
    let output = match Command::new("ldd").arg(exe).output() {
        Ok(output) => output,
        Err(_) => return ("unknown".into(), "ldd not available (binary is built without Qt/QRhi)".into()),
    };
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let qt: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| l.contains("libQt") || l.contains("libQRhi"))
        .collect();
    let unresolved = lines.iter().filter(|l| l.contains("not found")).count();
    if !qt.is_empty() {
        return (
            "no".into(),
            format!("ldd shows Qt/QRhi linkage: {}", qt.iter().take(3).copied().collect::<Vec<_>>().join("; ")),
        );
    }
    if text.contains("not a dynamic executable") || text.contains("statically linked") {
        return ("yes".into(), "statically linked, no Qt/QRhi".into());
    }
    let libs = lines.iter().filter(|l| l.contains("=>") || l.trim_start().starts_with('/')).count();
    if unresolved > 0 {
        return (
            "yes".into(),
            format!("{libs} dynamic libraries, no Qt/QRhi, {unresolved} unresolved"),
        );
    }
    ("yes".into(), format!("{libs} dynamic libraries, no Qt/QRhi"))
}

fn wayland_status_from(display: Option<&str>, socket: Option<&str>, runtime: Option<&Path>) -> String {
    if let Some(display) = display.filter(|d| !d.is_empty()) {
        let path = if Path::new(display).is_absolute() {
            PathBuf::from(display)
        } else if let Some(runtime) = runtime.filter(|r| !r.as_os_str().is_empty()) {
            runtime.join(display)
        } else {
            PathBuf::from(display)
        };
        if path.exists() {
            format!("available (WAYLAND_DISPLAY={display}, socket {})", path.display())
        } else {
            format!(
                "unavailable (WAYLAND_DISPLAY={display}, socket {} not found; Kani falls back to headless)",
                path.display()
            )
        }
    } else if socket.filter(|s| !s.is_empty()).is_some() {
        "available (WAYLAND_SOCKET is set)".into()
    } else {
        "unavailable (WAYLAND_DISPLAY is not set; Kani falls back to headless)".into()
    }
}

fn wayland_status() -> String {
    let display = std::env::var("WAYLAND_DISPLAY").ok();
    let socket = std::env::var("WAYLAND_SOCKET").ok();
    let runtime = env_path("XDG_RUNTIME_DIR");
    wayland_status_from(display.as_deref(), socket.as_deref(), runtime.as_deref())
}

pub fn doctor_report(layout: &Layout, qt_free: &str, ldd: &str, wayland: &str) -> String {
    let mut out = String::new();
    out.push_str("Kani doctor\n");
    out.push_str(&format!("version: Quickshell {}\n", crate::command::version()));
    out.push_str(&format!("executable: {}\n", layout.exe.display()));
    match bundle_root(&layout.exe) {
        Some(root) => out.push_str(&format!("install: {}\n", root.display())),
        None => out.push_str("install: not installed from a bundle\n"),
    }
    out.push_str(&format!("qt-free: {qt_free} (ldd: {ldd})\n"));
    for (label, path) in [
        ("config", &layout.config_dir),
        ("data", &layout.data_dir),
        ("cache", &layout.cache_dir),
        ("state", &layout.state_dir),
        ("runtime", &layout.runtime_dir),
    ] {
        let state = if path.exists() { "exists" } else { "missing" };
        out.push_str(&format!("{label}: {} ({state})\n", path.display()));
    }
    out.push_str(&format!("wayland: {wayland}\n"));
    out
}

pub fn doctor() -> i32 {
    let layout = Layout::from_env();
    let (qt_free, ldd) = ldd_summary(&layout.exe);
    let wayland = wayland_status();
    print!("{}", doctor_report(&layout, &qt_free, &ldd, &wayland));
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct Temp {
        root: PathBuf,
    }

    impl Temp {
        fn new() -> Self {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!("kani-manage-test-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            Self { root }
        }

        fn layout(&self, exe: PathBuf) -> Layout {
            Layout {
                exe,
                home: self.root.join("home"),
                config_dir: self.root.join("config/quickshell"),
                data_dir: self.root.join("data/kani"),
                cache_dir: self.root.join("cache/kani/qml-cache"),
                state_dir: self.root.join("state/kani"),
                runtime_dir: self.root.join("run/quickshell"),
            }
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn fake_bundle(temp: &Temp, rel: &str) -> PathBuf {
        let root = temp.root.join(rel);
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::create_dir_all(root.join("share/licenses")).unwrap();
        std::fs::create_dir_all(root.join("share/kani/assets")).unwrap();
        let exe = root.join("bin/Kani");
        std::fs::write(&exe, b"#!/bin/sh\n").unwrap();
        std::fs::write(root.join("SOURCES"), "fixture\n").unwrap();
        std::fs::write(root.join("share/licenses/LICENSE"), "license\n").unwrap();
        exe
    }

    fn link_launcher(layout: &Layout, target: &Path) -> PathBuf {
        let bin = layout.home.join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let launcher = bin.join("Kani");
        std::os::unix::fs::symlink(target, &launcher).unwrap();
        launcher
    }

    #[test]
    fn bundle_root_requires_bundle_bin_kani() {
        let temp = Temp::new();
        let exe = fake_bundle(&temp, "install");
        assert_eq!(bundle_root(&exe), Some(temp.root.join("install")));

        let checkout = temp.root.join("src/target/release/Kani");
        std::fs::create_dir_all(checkout.parent().unwrap()).unwrap();
        std::fs::write(&checkout, b"binary").unwrap();
        // Even if a marker file happened to sit nearby, target/release/Kani is not bin/Kani.
        std::fs::write(temp.root.join("src/SOURCES"), "source\n").unwrap();
        assert_eq!(bundle_root(&checkout), None);
    }

    #[test]
    fn paths_report_lists_install_and_xdg_paths() {
        let temp = Temp::new();
        let exe = fake_bundle(&temp, "install");
        let layout = temp.layout(exe.clone());
        let launcher = link_launcher(&layout, &exe);
        let report = paths_report(&layout);
        assert!(report.contains(&format!("binary: {}", exe.display())), "{report}");
        assert!(report.contains(&format!("install: {}", temp.root.join("install").display())), "{report}");
        assert!(report.contains(&format!("launcher: {}", launcher.display())), "{report}");
        assert!(report.contains(&format!("config: {}", layout.config_dir.display())), "{report}");
        assert!(report.contains(&format!("data: {}", layout.data_dir.display())), "{report}");
        assert!(report.contains(&format!("cache: {}", layout.cache_dir.display())), "{report}");
    }

    #[test]
    fn dry_run_and_uninstall_keep_user_config() {
        let temp = Temp::new();
        let exe = fake_bundle(&temp, "install");
        let layout = temp.layout(exe.clone());
        let launcher = link_launcher(&layout, &exe);
        std::fs::create_dir_all(&layout.config_dir).unwrap();
        std::fs::write(layout.config_dir.join("shell.qml"), "import QtQuick\n").unwrap();
        std::fs::create_dir_all(&layout.cache_dir).unwrap();
        std::fs::write(layout.cache_dir.join("entry"), "cache").unwrap();

        let plan = plan_uninstall(&exe, &layout, false).unwrap();
        assert_eq!(plan.root, temp.root.join("install"));
        assert_eq!(plan.launcher.as_deref(), Some(launcher.as_path()));
        assert!(plan.purge_dirs.is_empty());

        apply_uninstall(&plan, true).unwrap();
        assert!(exe.exists());
        assert!(launcher.symlink_metadata().is_ok());
        assert!(layout.config_dir.join("shell.qml").exists());

        apply_uninstall(&plan, false).unwrap();
        assert!(!temp.root.join("install").exists());
        assert!(launcher.symlink_metadata().is_err());
        assert!(layout.config_dir.join("shell.qml").exists());
        assert!(layout.cache_dir.join("entry").exists());
    }

    #[test]
    fn purge_removes_user_data_and_unrelated_symlink_is_kept() {
        let temp = Temp::new();
        let exe = fake_bundle(&temp, "install");
        let layout = temp.layout(exe.clone());
        std::fs::create_dir_all(&layout.config_dir).unwrap();
        std::fs::create_dir_all(&layout.cache_dir).unwrap();
        std::fs::create_dir_all(&layout.state_dir).unwrap();
        std::fs::create_dir_all(&layout.runtime_dir).unwrap();
        let other = temp.root.join("other/Kani");
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        std::fs::write(&other, "other").unwrap();
        let launcher = link_launcher(&layout, &other);

        let plan = plan_uninstall(&exe, &layout, true).unwrap();
        assert_eq!(plan.launcher, None);
        assert!(plan.purge_dirs.contains(&layout.config_dir));
        assert!(plan.purge_dirs.contains(&layout.cache_root().to_path_buf()));
        assert!(plan.purge_dirs.contains(&layout.state_dir));
        assert!(plan.purge_dirs.contains(&layout.runtime_dir));

        apply_uninstall(&plan, false).unwrap();
        assert!(!temp.root.join("install").exists());
        assert!(launcher.symlink_metadata().is_ok());
        assert!(!layout.config_dir.exists());
        assert!(!layout.cache_dir.exists());
        assert!(!layout.state_dir.exists());
        assert!(!layout.runtime_dir.exists());
    }

    #[test]
    fn uninstall_refuses_non_bundle_executable() {
        let temp = Temp::new();
        let exe = temp.root.join("repo/target/release/Kani");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "binary").unwrap();
        let layout = temp.layout(exe.clone());
        let err = plan_uninstall(&exe, &layout, true).unwrap_err();
        assert!(err.contains("not inside an installed Kani bundle"), "{err}");
        assert!(exe.exists());
    }

    #[test]
    fn doctor_report_includes_required_fields() {
        let temp = Temp::new();
        let exe = fake_bundle(&temp, "install");
        let layout = temp.layout(exe);
        let report = doctor_report(&layout, "yes", "5 dynamic libraries, no Qt/QRhi", "unavailable (headless)");
        assert!(report.contains("version: Quickshell 0.3.2"), "{report}");
        assert!(report.contains("executable:"), "{report}");
        assert!(report.contains("qt-free: yes"), "{report}");
        assert!(report.contains(&format!("config: {}", layout.config_dir.display())), "{report}");
        assert!(report.contains(&format!("cache: {}", layout.cache_dir.display())), "{report}");
        assert!(report.contains("wayland: unavailable"), "{report}");
    }

    #[test]
    fn wayland_status_checks_socket() {
        let temp = Temp::new();
        let socket = temp.root.join("wayland-0");
        let status = wayland_status_from(Some("wayland-0"), None, Some(&temp.root));
        assert!(status.starts_with("unavailable"), "{status}");
        std::fs::write(&socket, "").unwrap();
        let status = wayland_status_from(Some("wayland-0"), None, Some(&temp.root));
        assert!(status.starts_with("available"), "{status}");
        let status = wayland_status_from(None, None, Some(&temp.root));
        assert!(status.starts_with("unavailable"), "{status}");
    }
}
