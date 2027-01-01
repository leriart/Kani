//! Pure-Rust `Kani` binary (Quickshell-compatible CLI).
//!
//! No Qt, no cxx-qt, no QRhi: `check`/`launch` use `qml-runtime` + `kani-engine` + `kani-shell`
//! and, when a Wayland display is available and headless mode is not forced, `kani-wayland` +
//! `kani-render`. Without a display the shell runs a deterministic headless load/tick smoke.

mod cli;
mod command;
mod errors;
mod instance;
mod ipc;
mod launch;
mod log;
mod manage;
mod scan;
mod shell;

use launch::kani_env;
use std::time::Instant;

/// El vendor PCI de un texto `0x....` (0x10de, 0x1002, 0x8086): nombre o `desconocida`.
fn gpu_vendor_from_id(text: &str) -> (&'static str, String) {
    let id = text.trim().to_string();
    let name = match id.to_ascii_lowercase().as_str() {
        "0x10de" => "NVIDIA",
        "0x1002" => "AMD",
        "0x8086" => "Intel",
        _ => "desconocida",
    };
    (name, id)
}

/// La primera tarjeta primaria de `/sys/class/drm/card*/device/vendor` (descarta `renderD*`):
/// (vendor, id, fuente) o ("desconocida", "-", "sysfs") si no hay ninguna legible.
fn detect_gpu_vendor() -> (String, String, String) {
    let read_dir = || -> Vec<std::path::PathBuf> {
        std::fs::read_dir("/sys/class/drm").map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default()
    };
    let mut cards: Vec<std::path::PathBuf> = read_dir().into_iter().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("card"))).collect();
    cards.sort_by_key(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
    for card in cards {
        let Ok(text) = std::fs::read_to_string(card.join("device/vendor")) else { continue };
        let (name, id) = gpu_vendor_from_id(&text);
        return (name.to_string(), id, "sysfs".to_string());
    }
    ("desconocida".to_string(), "-".to_string(), "sysfs".to_string())
}

/// Env `KANI_GPU_VENDOR` (alias legado `QSRS_GPU_VENDOR`): un texto legible de vendor/id o vacío (si no se aplica).
fn gpu_vendor_from_env(text: &str) -> Option<(String, String, String)> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let (name, id) = gpu_vendor_from_id(text);
    Some((name.to_string(), if id.is_empty() { "-".to_string() } else { id }, "env".to_string()))
}

fn probe_gpu() {
    let (vendor, id, source) = kani_env("GPU_VENDOR").and_then(|v| gpu_vendor_from_env(&v)).unwrap_or_else(detect_gpu_vendor);
    log::emit(log::Level::Info, "quickshell.kani", format!("kani gpu: {vendor} ({id}) [de {source}]"));
}

/// Auto-reclaim env parsing kept from the Qt build so `KANI_AUTO_RECLAIM*`/`QSRS_*` remain
/// accepted; the pure-Rust binary has no jemalloc arena purge and ignores the passes.
#[allow(dead_code)]
const AUTO_RECLAIM_AFTER: u64 = 25;
#[allow(dead_code)]
const AUTO_RECLAIM_SECOND_AFTER: u64 = 90;

#[allow(dead_code)]
fn reclaim_passes(first: &str, second: &str) -> Vec<u64> {
    let parse = |s: &str| s.trim().parse::<u64>().ok().unwrap_or(0);
    let first = parse(first);
    let second = parse(second);
    let mut out = Vec::new();
    if first > 0 {
        out.push(first);
    }
    if second > 0 && (out.is_empty() || second > first) {
        out.push(second);
    }
    out
}

/// `-d`: write end of the pipe the waiting parent reads the launch result from.
static DAEMON_PIPE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

/// Forks like upstream's `--daemonize`: the child leaves the session and goes on; the parent
/// exits with the code the child reports once the shell reported its result.
fn daemonize() {
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } == -1 {
        eprintln!("Failed to create messaging pipes for daemon: {}", std::io::Error::last_os_error());
        std::process::exit(1);
    }
    match unsafe { libc::fork() } {
        -1 => {
            eprintln!("Failed to fork daemon: {}", std::io::Error::last_os_error());
            std::process::exit(1);
        }
        0 => {
            unsafe { libc::close(fds[0]) };
            DAEMON_PIPE.store(fds[1], std::sync::atomic::Ordering::Relaxed);
            if unsafe { libc::setsid() } == -1 {
                eprintln!("Failed to setsid: {}", std::io::Error::last_os_error());
                std::process::exit(1);
            }
        }
        _ => {
            unsafe { libc::close(fds[1]) };
            let mut code: i32 = 0;
            let n = unsafe { libc::read(fds[0], (&raw mut code).cast(), size_of::<i32>()) };
            if n != size_of::<i32>() as isize {
                eprintln!("Failed to wait for daemon launch (it may have crashed)");
                std::process::exit(1);
            }
            std::process::exit(code);
        }
    }
}

/// Reports `code` to the parent of a daemonized instance and detaches stdio. No-op otherwise.
fn exit_daemon(code: i32) {
    let fd = DAEMON_PIPE.swap(-1, std::sync::atomic::Ordering::Relaxed);
    if fd == -1 {
        return;
    }
    unsafe {
        libc::write(fd, (&raw const code).cast(), size_of::<i32>());
        libc::close(fd);
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
        if null != -1 {
            for std_fd in 0..3 {
                libc::dup2(null, std_fd);
            }
            libc::close(null);
        }
    }
}

fn main() {
    let started = Instant::now();
    // Opt-in startup tracing (KANI_TRACE_STARTUP=1): origin at process start.
    qml_runtime::trace::init_with_origin(started);
    qml_runtime::trace::phase("process_start", "backend=rust");
    let argv: Vec<String> = std::env::args().collect();
    // Keep the process name stable at `Kani` for instance tooling (`pgrep -x Kani`).
    if std::fs::read_to_string("/proc/self/comm").is_ok_and(|c| c.trim() != "Kani") {
        let _ = std::fs::write("/proc/self/comm", "Kani");
    }
    let cli = match cli::parse(argv.into_iter().skip(1)) {
        Ok(c) => c,
        Err(cli::Exit { code: 0, text }) => {
            println!("{text}");
            return;
        }
        Err(cli::Exit { code, text }) => {
            eprintln!("{text}");
            std::process::exit(code);
        }
    };
    if cli.check_compat {
        // Pure-Rust build: there is no Qt library version to check compatibility against.
        return;
    }
    let launching = !cli.version && cli.cmd == cli::Command::Launch;
    // Before the fork: an instance already running ends here, like upstream's child would.
    let located = if launching || (!cli.version && cli.cmd == cli::Command::Check) {
        match command::locate_config_file(&cli) {
            Ok(c) => Some(c),
            Err(()) => std::process::exit(255),
        }
    } else {
        None
    };
    if launching && cli.no_duplicate && command::select_instance(&cli, false, false).is_ok() {
        println!("An instance of this configuration is already running.");
        return;
    }
    if cli.daemonize && launching {
        daemonize();
    }
    let color = !cli.no_color && std::env::var("NO_COLOR").map_or(true, |v| v.is_empty());
    log::configure(&cli.log_rules, cli.verbosity, color, cli.log_times, cli.sparse);
    if launching {
        probe_gpu();
    }
    let code = match &cli.cmd {
        _ if cli.version => command::print_version(cli.verbosity),
        cli::Command::Log { file, tail, follow, rules } => command::log(&cli, file.as_deref(), *tail, *follow, rules),
        cli::Command::Errors { follow, static_check } => command::errors(&cli, *follow, *static_check),
        cli::Command::Frames { action, arg } => command::frames(&cli, action, arg),
        cli::Command::List => command::list(&cli),
        cli::Command::Kill => command::kill(&cli),
        cli::Command::Ipc(ipc) => command::ipc(&cli, ipc),
        cli::Command::Paths => manage::paths(),
        cli::Command::Uninstall { yes, purge, dry_run } => manage::uninstall(manage::UninstallOptions { yes: *yes, purge: *purge, dry_run: *dry_run }),
        cli::Command::Doctor => manage::doctor(),
        cli::Command::Launch | cli::Command::Check => shell::run_shell(&cli, located.unwrap(), started),
    };
    exit_daemon(code);
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_vendor_from_id_maps_known_ids() {
        assert_eq!(gpu_vendor_from_id("0x10de"), ("NVIDIA", "0x10de".to_string()));
        assert_eq!(gpu_vendor_from_id("0x1002"), ("AMD", "0x1002".to_string()));
        assert_eq!(gpu_vendor_from_id("0x8086"), ("Intel", "0x8086".to_string()));
        assert_eq!(gpu_vendor_from_id("0x1234"), ("desconocida", "0x1234".to_string()));
        assert_eq!(gpu_vendor_from_id(""), ("desconocida", "".to_string()));
        assert_eq!(gpu_vendor_from_id(" 0x10DE\n"), ("NVIDIA", "0x10DE".to_string()));
    }

    #[test]
    fn gpu_vendor_from_env_uses_env() {
        assert_eq!(gpu_vendor_from_env("0x10de"), Some(("NVIDIA".to_string(), "0x10de".to_string(), "env".to_string())));
        assert_eq!(gpu_vendor_from_env(""), None);
        assert_eq!(gpu_vendor_from_env("  "), None);
    }

    #[test]
    fn reclaim_passes_env_logic() {
        assert_eq!(reclaim_passes("25", "90"), vec![25u64, 90]);
        assert_eq!(reclaim_passes("0", "90"), vec![90u64]);
        assert_eq!(reclaim_passes("25", "0"), vec![25u64]);
        assert_eq!(reclaim_passes("0", "0"), Vec::<u64>::new());
        assert_eq!(reclaim_passes("abc", "90"), vec![90u64]);
        assert_eq!(reclaim_passes("25", "abc"), vec![25u64]);
        assert_eq!(reclaim_passes("90", "25"), vec![90u64]);
    }
}
