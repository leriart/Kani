// SPDX-License-Identifier: AGPL-3.0-only
//! Pure-Rust shell startup: pragma parsing, `check`, multi-window headless
//! session smoke and the live Wayland multi-window host.
//!
//! Headless mode is the default whenever `KANI_HEADLESS=1` is set or no
//! Wayland display is available. It loads the shell with `kani-runtime`
//! (Quickshell API types), builds the window manifest plan, drives a real
//! `kani_session::Session<EventLoop>` with deterministic ticks and never writes
//! to user directories or connects to a compositor.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::cli::{Cli, Command};
use crate::instance;
use crate::launch;
use crate::log;
use crate::scan;
use kani_engine::{ManifestSessionPlan, ObjectId, ShellRuntime, screens_from_env};
use kani_host::{
    HeadlessReport, HeadlessShell, ShellHost, X11LiveController, fallback_window_config,
    screens_from_outputs,
};
use kani_runtime::{AudioBackendConfig, AudioPlayerKind, QmlCacheConfig, RuntimeConfig};
use kani_session::{PopupRequest, ScreenInfo, SessionPlan, WindowId};
use kani_wayland::{KeyState, PopupId, SurfacePhase};

pub struct ConfigInspection {
    pub report: HeadlessReport,
    pub windows: Vec<String>,
}

fn xdg_user_dir(variable: &str, home_suffix: &str) -> Option<PathBuf> {
    if let Ok(value) = std::env::var(variable) {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    let home = std::env::var("HOME").ok()?;
    let home = home.trim();
    if home.is_empty() {
        return None;
    }
    Some(PathBuf::from(home).join(home_suffix))
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn env_first(names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| env_nonempty(name))
}

fn session_bus_from_environment() -> Option<String> {
    if let Some(address) = env_first(&[
        "KANI_SERVICE_BUS_SESSION",
        "KANI_DBUS_SESSION",
        "KANI_DBUS_SESSION_ADDRESS",
        "KANI_DBUS_SESSION_BUS_ADDRESS",
    ]) {
        return Some(address);
    }
    if let Some(address) = env_nonempty("DBUS_SESSION_BUS_ADDRESS") {
        return Some(address);
    }
    let current_uid = || {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status.lines().find_map(|line| {
                    let rest = line.strip_prefix("Uid:")?;
                    rest.split_whitespace().next()?.parse::<u32>().ok()
                })
            })
            .unwrap_or(1000)
    };
    let runtime_dir = env_nonempty("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .or_else(|| env_nonempty("UID").map(|uid| PathBuf::from(format!("/run/user/{uid}"))))
        .or_else(|| Some(PathBuf::from(format!("/run/user/{}", current_uid()))));
    let candidate = runtime_dir
        .map(|dir| dir.join("bus"))
        .unwrap_or_else(|| PathBuf::from("/run/user/1000/bus"));
    candidate
        .exists()
        .then(|| format!("unix:path={}", candidate.display()))
}

fn system_bus_from_environment() -> Option<String> {
    if let Some(address) = env_first(&[
        "KANI_SERVICE_BUS_SYSTEM",
        "KANI_DBUS_SYSTEM",
        "KANI_DBUS_SYSTEM_ADDRESS",
        "KANI_DBUS_SYSTEM_BUS_ADDRESS",
    ]) {
        return Some(address);
    }
    if let Some(address) = env_nonempty("DBUS_SYSTEM_BUS_ADDRESS") {
        return Some(address);
    }
    let candidate = Path::new("/run/dbus/system_bus_socket");
    candidate
        .exists()
        .then(|| format!("unix:path={}", candidate.display()))
}

fn greetd_socket_from_environment() -> Option<PathBuf> {
    for name in ["KANI_GREETD_SOCKET", "GREETD_SOCK"] {
        if let Some(value) = env_nonempty(name) {
            let path = PathBuf::from(value);
            if path.exists() {
                return Some(path);
            }
        }
    }
    let standard = PathBuf::from("/run/greetd.sock");
    standard.exists().then_some(standard)
}

fn runtime_config(isolated: bool) -> RuntimeConfig {
    if isolated {
        RuntimeConfig::isolated()
    } else {
        // The production CLI enables the persistent QML AST cache by default
        // (XDG cache dir, overridable via KANI_QML_CACHE/KANI_QML_CACHE_DIR).
        let cache = QmlCacheConfig {
            enabled: true,
            ..QmlCacheConfig::default()
        }
        .resolve()
        .unwrap_or_default();
        let mut config = RuntimeConfig::default().with_qml_cache(cache);
        // Real sessions persist shell configuration and state through the
        // XDG user directories. Isolated/test configurations remain restricted
        // because they never pass through this branch.
        for root in [
            xdg_user_dir("XDG_CONFIG_HOME", ".config"),
            xdg_user_dir("XDG_DATA_HOME", ".local/share"),
            xdg_user_dir("XDG_STATE_HOME", ".local/state"),
            xdg_user_dir("XDG_CACHE_HOME", ".cache"),
        ]
        .into_iter()
        .flatten()
        {
            config = config.with_write_root(root);
        }

        // Production desktop service wiring. Explicit overrides win; standard
        // bus environment variables and socket paths are auto-detected, and a
        // missing bus simply leaves that service role offline without failing
        // shell startup. `KANI_SERVICE_BUS_ADDRESS` remains the legacy
        // single-address override used for combined/custom buses.
        let legacy = env_nonempty("KANI_SERVICE_BUS_ADDRESS");
        let session = session_bus_from_environment();
        let system = system_bus_from_environment();
        if let Some(address) = legacy.clone() {
            config = config.with_service_bus_address(address);
        } else {
            if let Some(address) = session.clone() {
                config = config.with_service_session_bus_address(address);
            }
            if let Some(address) = system.clone() {
                config = config.with_service_system_bus_address(address);
            }
        }
        if let Some(socket) = greetd_socket_from_environment() {
            config = config.with_greetd_socket(socket);
        }
        if let Some(helper) = kani_shell::services::resolve_pam_helper() {
            let args = kani_shell::services::pam_helper_args_from_env();
            config = config.with_pam_helper(helper, args);
            if let Some(service) = env_nonempty("KANI_PAM_SERVICE") {
                config = config.with_pam_service(service);
            }
        }
        let polkit_enabled = env_nonempty("KANI_POLKIT_AGENT")
            .map(|value| value != "0" && !value.eq_ignore_ascii_case("false"))
            .unwrap_or(true);
        let has_system_bus = system.is_some() || legacy.is_some();
        config = config.with_polkit_agent(polkit_enabled && has_system_bus);
        // Production audio wiring: honour explicit `KANI_AUDIO_SINK` /
        // `KANI_AUDIO_BACKEND` overrides, otherwise auto-detect the first
        // available PCM player (pw-cat/pw-play/paplay/ffplay/aplay/cat).
        // Detection only checks file existence on PATH (or an explicit
        // path); the player child is spawned by the runtime only when real
        // processes are enabled (non-isolated) and is killed/reaped on
        // stop, destroy and reload. When no player is available the runtime
        // deterministically falls back to the capture/null sink.
        if let Some(program) = env_nonempty("KANI_AUDIO_SINK") {
            let file_name = Path::new(&program)
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or(&program)
                .to_string();
            let kind = AudioPlayerKind::from_label(&file_name).unwrap_or(AudioPlayerKind::Generic);
            config = config.with_audio_backend(AudioBackendConfig::Command { program, kind });
        } else if let Some(backend) = env_nonempty("KANI_AUDIO_BACKEND") {
            let lower = backend.trim().to_ascii_lowercase();
            match lower.as_str() {
                "capture" | "off" | "null" | "memory" | "none" => {
                    config = config.with_audio_backend(AudioBackendConfig::Capture);
                }
                "auto" | "detect" => {
                    config = config.with_audio_backend(AudioBackendConfig::Auto);
                }
                _ => {
                    if let Some(kind) = AudioPlayerKind::from_label(&lower) {
                        config = config.with_audio_backend(AudioBackendConfig::Command {
                            program: kind.program_name().to_string(),
                            kind,
                        });
                    } else {
                        config = config.with_audio_backend(AudioBackendConfig::Capture);
                    }
                }
            }
        }
        config
    }
}

fn load_runtime(
    root_file: &Path,
    screens: &[ScreenInfo],
    isolated: bool,
) -> Result<ShellRuntime, String> {
    let config = trace_timed_config(isolated);
    let mut runtime = ShellRuntime::with_screens(config, screens);
    runtime
        .load_file(root_file)
        .map_err(|err| err.to_string())?;
    Ok(runtime)
}

fn trace_timed_config(isolated: bool) -> RuntimeConfig {
    qml_runtime::trace::timed("runtime_config", &format!("isolated={isolated}"), || {
        runtime_config(isolated)
    })
    .with_real_processes(!isolated)
}

fn shell_id_for(config: &Path, pragmas: &launch::Pragmas) -> String {
    pragmas
        .shell_id
        .clone()
        .unwrap_or_else(|| instance::path_id(&config.to_string_lossy()))
}

/// `check`: parse every reachable QML file and load the root leniently with
/// the Quickshell/Kabuto runtime types, reporting errors in
/// `path:line:col: message` form and returning 1 when any error was found.
fn check_shell(root_file: &Path) -> i32 {
    let scan = match scan::Scan::new(root_file) {
        Ok(scan) => scan,
        Err(e) => {
            eprintln!(
                "Could not scan config at {:?}: {e}",
                root_file.display().to_string()
            );
            return 255;
        }
    };
    let mut errors = Vec::new();
    let mut files = 0usize;
    let mut root_parsed = true;
    for file in scan
        .files
        .iter()
        .filter(|f| f.extension().is_some_and(|e| e == "qml"))
    {
        let Ok(rel) = file.strip_prefix(&scan.root) else {
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        files += 1;
        if let Err(error) = qml_syntax::parse_file(file) {
            if file == root_file {
                root_parsed = false;
            }
            match error {
                qml_syntax::Error::Parse(parse) => {
                    errors.push(format!(
                        "{rel}:{}:{}: {}",
                        parse.line, parse.column, parse.message
                    ));
                }
                qml_syntax::Error::Io { message, .. } => {
                    errors.push(format!("{rel}: {message}"));
                }
            }
        }
    }
    let root_rel = root_file
        .strip_prefix(&scan.root)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| root_file.to_string_lossy().into_owned());
    if root_parsed {
        let screens = screens_from_env();
        let mut runtime = ShellRuntime::with_screens(runtime_config(true), &screens);
        match runtime.load_file(root_file) {
            Ok(_) => {
                for diagnostic in runtime.diagnostics() {
                    if diagnostic.severity == qml_runtime::Severity::Error {
                        errors.push(format!("{root_rel}: {diagnostic}"));
                    }
                }
                let manifest = runtime.manifest();
                let plan = runtime.session_plan(&screens);
                if !plan.entries.is_empty() {
                    let roles = plan.entries.iter().map(|entry| entry.role).fold(
                        BTreeMap::new(),
                        |mut counts, role| {
                            *counts.entry(role).or_insert(0usize) += 1;
                            counts
                        },
                    );
                    let summary = roles
                        .iter()
                        .map(|(role, count)| format!("{role:?}={count}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    println!(
                        "Runtime plan: {} windows ({}), {} popups, {} screens",
                        plan.entries.len(),
                        summary,
                        plan.popups.len(),
                        screens.len()
                    );
                }
                let _ = manifest;
            }
            Err(error) => {
                errors.push(format!("{root_rel}: {error}"));
            }
        }
    }
    errors.sort();
    errors.dedup();
    for error in &errors {
        println!("{error}");
    }
    println!("{files} files checked, {} errors", errors.len());
    i32::from(!errors.is_empty())
}

fn headless_shell(
    root_file: &Path,
    config: &Path,
    shell_id: &str,
    app_id: Option<&str>,
    screens: &[ScreenInfo],
    ticks: u32,
    verbose: bool,
    started: Instant,
) -> i32 {
    let mut headless = qml_runtime::trace::timed("headless_new", "", || {
        HeadlessShell::new(runtime_config(false), screens.to_vec())
    });
    if let Err(error) = headless.load_file(root_file) {
        eprintln!("kani: failed to load {:?}: {error}", root_file.display());
        return 1;
    }
    qml_runtime::trace::phase("headless_shell_loaded", "");
    if verbose {
        for diagnostic in headless.runtime().diagnostics() {
            log::emit(log::Level::Warn, "kani.qml", diagnostic.to_string());
        }
    }
    // Headless sessions get the same per-instance runtime socket/log layout as
    // Wayland sessions, and clean it up before exiting.
    let info = instance::new_info(&config.to_string_lossy(), shell_id, app_id);
    let instance_dir = match instance::create(info.clone()) {
        Ok(dir) => {
            log::init_file(dir.join("log.log"));
            Some(dir)
        }
        Err(e) => {
            eprintln!("kani: could not create instance runtime dir: {e}");
            None
        }
    };
    let ipc_server = instance_dir.as_ref().and_then(|dir| {
        match kani_runtime::IpcServer::bind(dir.join("ipc.sock"), info.instance_id.clone()) {
            Ok(server) => {
                headless
                    .runtime_mut()
                    .runtime_mut()
                    .attach_ipc_server(server.clone());
                Some(server)
            }
            Err(e) => {
                eprintln!("kani: could not start IPC server: {e}");
                None
            }
        }
    });
    if ipc_server.is_some() {
        qml_runtime::trace::phase("ipc_ready", "mode=headless");
    }
    if let Some(path) = env_nonempty("KANI_FRAMES_FILE") {
        if let Err(error) = headless.runtime_mut().start_frame_log(&path) {
            eprintln!("kani: could not start frame log: {error}");
        }
    }
    headless.run_ticks(ticks);
    qml_runtime::trace::phase("first_frame_presented_headless", &format!("ticks={ticks}"));
    let report = headless.report();
    println!(
        "Configuration loaded: {} ({} objects, {} diagnostics) [rs headless]",
        report.root_type, report.objects, report.diagnostics
    );
    println!(
        "Session: {} windows, {} popups ({} planned popups), {} screens, {} manifest windows, {} ticks, {} frames",
        report.session_windows,
        report.session_popups,
        report.plan_popups,
        report.screens,
        report.manifest_windows,
        ticks,
        report.frames_presented
    );
    if report.manifest_windows > 0 {
        match qml_runtime::trace::timed("offscreen_render", "", || {
            headless.render_offscreen(1, 256)
        }) {
            Ok(summary) => println!("Offscreen render: {} window scene(s)", summary.rendered),
            Err(_) => println!("Offscreen render: skipped (no wgpu adapter)"),
        }
    }
    let _ = headless.shutdown();
    drop(headless);
    if let Some(server) = ipc_server {
        server.shutdown();
        drop(server);
    }
    if instance_dir.is_some() {
        crate::ipc::cleanup_instance(&info);
    }
    if verbose {
        log::emit(
            log::Level::Info,
            "kani",
            format!(
                "Configuration loaded in {} ms",
                started.elapsed().as_millis()
            ),
        );
    }
    0
}

fn report_engine_env() {
    let requested = launch::kani_env("ENGINE").unwrap_or_default();
    let requested = requested.trim();
    if requested.eq_ignore_ascii_case("qt") {
        eprintln!(
            "kani: KANI_ENGINE=qt is not available in this pure-Rust build; falling back to rs"
        );
    } else if !requested.is_empty()
        && !requested.eq_ignore_ascii_case("rs")
        && !requested.eq_ignore_ascii_case("rust")
    {
        eprintln!("kani: unknown KANI_ENGINE={requested:?}; falling back to rs");
    }
}

fn shell_files_mtimes(root_file: &Path) -> BTreeMap<PathBuf, u64> {
    let mut out = BTreeMap::new();
    let mut files = vec![root_file.to_path_buf()];
    if let Ok(scan) = scan::Scan::new(root_file) {
        files.extend(scan.files);
    }
    for file in files {
        let stamp = std::fs::metadata(&file)
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| {
                time.duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .map(|duration| duration.as_nanos() as u64)
            })
            .unwrap_or(0);
        out.insert(file, stamp);
    }
    out
}

fn open_live_popups(
    host: &mut ShellHost,
    plan: &ManifestSessionPlan,
    window_objects: &BTreeMap<WindowId, ObjectId>,
) -> Vec<PopupId> {
    let mut object_to_window = BTreeMap::new();
    for (window, object) in window_objects {
        object_to_window.insert(*object, *window);
    }
    let fallback_parent = window_objects
        .iter()
        .find(|(window, _)| {
            host.adapter()
                .session()
                .window(**window)
                .is_some_and(|record| record.config.role == kani_session::WindowRole::Bar)
        })
        .map(|(window, _)| *window)
        .or_else(|| window_objects.keys().next().copied());
    let mut opened = Vec::new();
    for entry in &plan.popups {
        if !entry.config.visible {
            continue;
        }
        let (width, height) = entry.config.size.unwrap_or((0, 0));
        if width == 0 || height == 0 {
            continue;
        }
        let anchor = entry.popup.clone().unwrap_or_default();
        let parent = anchor
            .parent_object
            .and_then(|object| object_to_window.get(&object).copied())
            .or(fallback_parent);
        let Some(parent) = parent else { continue };
        let mut request = PopupRequest::new(parent, width, height)
            .anchor_rect(
                anchor.anchor_x,
                anchor.anchor_y,
                anchor.anchor_width,
                anchor.anchor_height,
            )
            .offset(anchor.offset_x, anchor.offset_y)
            .gravity(anchor.anchor_gravity, anchor.popup_gravity)
            .grab(anchor.grab)
            .namespace(entry.config.namespace.clone());
        request.focusable = entry.config.focusable;
        request.visible = entry.config.visible;
        if let Ok(id) = host.adapter_mut().session_mut().open_popup(request) {
            opened.push(id);
        }
    }
    opened
}

fn apply_live_plan(
    host: &mut ShellHost,
    runtime: &ShellRuntime,
    plan: &ManifestSessionPlan,
    screens: &[ScreenInfo],
    window_objects: &mut BTreeMap<WindowId, ObjectId>,
) -> Result<(), String> {
    let previous_popups: Vec<PopupId> = host
        .adapter()
        .session()
        .popups()
        .map(|popup| popup.id)
        .collect();
    for popup in previous_popups {
        let _ = host.adapter_mut().session_mut().close_popup(popup);
    }
    let fallback = plan.plan.is_empty() && plan.popups.is_empty();
    let session_plan: SessionPlan = if fallback {
        SessionPlan::from_windows(vec![fallback_window_config(
            screens.first().map(|screen| screen.name.as_str()),
        )])
    } else {
        plan.plan.clone()
    };
    let ids = host
        .apply_plan(&session_plan)
        .map_err(|err| err.to_string())?;
    window_objects.clear();
    if fallback {
        let root = runtime
            .engine()
            .root()
            .ok_or_else(|| "shell has no QML root".to_string())?;
        for id in ids {
            window_objects.insert(id, root);
        }
    } else {
        for record in host.adapter().windows() {
            if let Some(entry) = plan.entry_for_key(&record.key) {
                window_objects.insert(record.id, entry.object);
            }
        }
    }
    Ok(())
}

fn reattach_live_ipc(runtime: &mut ShellRuntime, ipc_server: Option<&kani_runtime::IpcServer>) {
    if let Some(server) = ipc_server {
        let next_generation = server.generation().saturating_add(1);
        server.set_generation(next_generation);
        server.notify_reload(next_generation);
        runtime.runtime_mut().attach_ipc_server(server.clone());
    }
}

fn live_escape_or_closed(host: &ShellHost) -> bool {
    let state = host.adapter().session().backend().state();
    if let Some(key) = state.last_key() {
        if key.key == 1 && key.state == KeyState::Pressed {
            return true;
        }
    }
    let surfaces: Vec<_> = host
        .adapter()
        .windows()
        .filter_map(|record| record.surface)
        .collect();
    if surfaces.is_empty() {
        return false;
    }
    surfaces.iter().all(|surface| {
        matches!(
            state.surface(*surface).map(|record| record.phase),
            Some(SurfacePhase::Closed) | Some(SurfacePhase::Destroyed)
        )
    })
}

fn run_wayland(
    root_file: &Path,
    config: &Path,
    shell_id: &str,
    app_id: Option<&str>,
    verbose: bool,
) -> Result<i32, String> {
    let mut host = ShellHost::connect_bare().map_err(|err| err.to_string())?;
    let mut x11_live = qml_runtime::trace::timed("x11_live_init", "", || {
        X11LiveController::from_environment(true)
    });
    let mut screens: Vec<ScreenInfo> = screens_from_outputs(host.adapter().session().backend());
    if screens.is_empty() {
        screens = screens_from_env();
    }
    for screen in &screens {
        host.add_screen(screen.clone());
    }
    let mut runtime = match load_runtime(root_file, &screens, false) {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("kani: failed to load {:?}: {error}", root_file.display());
            let _ = host.shutdown();
            return Ok(1);
        }
    };
    if verbose {
        for diagnostic in runtime.diagnostics() {
            log::emit(log::Level::Warn, "kani.qml", diagnostic.to_string());
        }
    }
    let mut plan = runtime.session_plan(&screens);
    let mut window_objects = BTreeMap::new();
    apply_live_plan(&mut host, &runtime, &plan, &screens, &mut window_objects)?;
    let _ = runtime.take_manifest_changed();
    let mut popup_ids = open_live_popups(&mut host, &plan, &window_objects);
    qml_runtime::trace::phase("live_popups_open", &format!("count={}", popup_ids.len()));

    let info = instance::new_info(&config.to_string_lossy(), shell_id, app_id);
    let mut ipc_server = None;
    let mut instance_created = false;
    match instance::create(info.clone()) {
        Ok(dir) => {
            instance_created = true;
            let log_path = dir.join("log.log");
            log::init_file(log_path);
            match kani_runtime::IpcServer::bind(dir.join("ipc.sock"), info.instance_id.clone()) {
                Ok(server) => {
                    // Wake the blocking wait as soon as a client request is
                    // queued, so IPC stays responsive without polling.
                    if let Some(wake_tx) = host.wake_sender() {
                        use std::io::Write as _;
                        server.set_request_waker(std::sync::Arc::new(move || {
                            let mut tx = &wake_tx;
                            let _ = tx.write_all(&[1u8]);
                        }));
                    }
                    qml_runtime::trace::phase("live_ipc_bound", "mode=live");
                    runtime.runtime_mut().attach_ipc_server(server.clone());
                    qml_runtime::trace::phase("live_ipc_attached", "mode=live");
                    ipc_server = Some(server);
                }
                Err(e) => eprintln!("kani: could not start IPC server: {e}"),
            }
        }
        Err(e) => eprintln!("kani: could not create instance runtime dir: {e}"),
    }
    qml_runtime::trace::phase("live_instance_created", &format!("created={instance_created} ipc={}", ipc_server.is_some()));
    log::emit(
        log::Level::Info,
        "kani",
        format!("Configuration Loaded: {}", root_file.display()),
    );
    if ipc_server.is_some() {
        qml_runtime::trace::phase("ipc_ready", "mode=live");
    }
    if let Some(path) = env_nonempty("KANI_FRAMES_FILE") {
        if let Err(error) = runtime.start_frame_log(&path) {
            log::emit(
                log::Level::Warn,
                "kani",
                format!("Could not start frame log: {error}"),
            );
        }
    }

    // Present one frame with native process polling paused so bulk helper
    // output (for example the first icon index build) cannot delay mapping.
    qml_runtime::trace::phase("live_initial_begin", "mode=live");
    runtime.set_flush_hooks(false);
    for record in host.adapter().windows().cloned().collect::<Vec<_>>() {
        if !record.visible || record.surface.is_none() {
            continue;
        }
        let Some(object) = window_objects.get(&record.id).copied() else {
            continue;
        };
        let (width, height) = host
            .renderers()
            .get(&record.id)
            .map(|surface| (surface.width, surface.height))
            .unwrap_or_else(|| {
                let (width, height, _) = kani_host::window_render_size(&record, &screens);
                (width, height)
            });
        runtime.set_window_size(object, width, height);
    }
    qml_runtime::trace::phase("live_window_sizes_set", "mode=live");
    runtime.flush();
    qml_runtime::trace::phase("live_initial_flush_done", "mode=live");
    {
        let actions = runtime.runtime_mut().wayland_take_actions();
        let _ = host.apply_runtime_protocol_actions(actions);
        host.poll_protocol_to_runtime(runtime.runtime_mut());
    }
    qml_runtime::trace::phase("live_protocol_pumped", "mode=live");
    let initial_records: Vec<_> = host.adapter().windows().cloned().collect();
    let initial_revision = runtime.scene_revision();
    for record in initial_records {
        if !record.visible || record.surface.is_none() {
            continue;
        }
        let Some(object) = window_objects.get(&record.id).copied() else {
            continue;
        };
        let (width, height) = host
            .renderers()
            .get(&record.id)
            .map(|surface| (surface.width, surface.height))
            .unwrap_or_else(|| {
                let (width, height, _) = kani_host::window_render_size(&record, &screens);
                (width, height)
            });
        qml_runtime::trace::phase("live_scene_begin", &format!("id={}", record.id.0));
        let (scene, _) = runtime.window_scene(object, Some(width as f32), Some(height as f32));
        qml_runtime::trace::phase("live_scene_built", &format!("id={}", record.id.0));
        if host.renderers().contains_key(&record.id) {
            host.render_window_keyed(record.id, &scene, initial_revision)
                .map_err(|err| err.to_string())?;
        }
        qml_runtime::trace::phase("live_scene_rendered", &format!("id={}", record.id.0));
    }
    host.adapter_mut().flush().map_err(|err| err.to_string())?;
    qml_runtime::trace::phase("first_frame_presented", "mode=live");
    runtime.take_frame_dirty();
    runtime.set_flush_hooks(true);
    let mut last_tick = Instant::now();
    let frame = Duration::from_millis(16);
    // Idle waits are capped so polled IO (processes/files/sockets) and video
    // stay fresh even when no timer deadline is pending.
    let idle_cap = Duration::from_millis(100);
    let mut mtimes = shell_files_mtimes(root_file);
    let mut last_reload_check = Instant::now();
    let mut frame_stats = kani_host::frame_stats::FrameStats::new();
    let mut last_wait_outcome = String::new();
    loop {
        frame_stats.on_tick();
        let loop_start = Instant::now();
        if let Some(worker) = x11_live.as_mut() {
            let _ = worker.pump(runtime.runtime_mut());
        }
        let _ = host.poll().map_err(|err| err.to_string())?;
        let routed = host.route_pending_input(runtime.engine_mut(), &window_objects);
        if routed > 0 {
            runtime.flush();
        }
        if live_escape_or_closed(&host) {
            break;
        }
        for record in host.adapter().windows().cloned().collect::<Vec<_>>() {
            if !record.visible || record.surface.is_none() {
                continue;
            }
            let Some(object) = window_objects.get(&record.id).copied() else {
                continue;
            };
            let (width, height) = host
                .renderers()
                .get(&record.id)
                .map(|surface| (surface.width, surface.height))
                .unwrap_or_else(|| {
                    let (width, height, _) = kani_host::window_render_size(&record, &screens);
                    (width, height)
                });
            runtime.set_window_size(object, width, height);
        }
        let elapsed = last_tick.elapsed();
        last_tick = Instant::now();
        let tick_start = Instant::now();
        runtime.tick(elapsed.as_secs_f64() * 1000.0);
        runtime.flush();
        frame_stats.on_flush(tick_start.elapsed());
        {
            let actions = runtime.runtime_mut().wayland_take_actions();
            let _ = host.apply_runtime_protocol_actions(actions);
            host.poll_protocol_to_runtime(runtime.runtime_mut());
        }
        // Stage QML lock-scene content (WlSessionLockSurface subtree) for the
        // CPU rasterizer while locked; the host pushes it into the live
        // ext-session-lock shm buffers. No-op when no lock surface exists.
        {
            let lock_objects: Vec<ObjectId> = runtime
                .engine()
                .object_ids()
                .into_iter()
                .filter(|id| runtime.engine().type_name(*id) == Some("WlSessionLockSurface"))
                .collect();
            if !lock_objects.is_empty() {
                let revision = runtime.scene_revision();
                for object in lock_objects {
                    let engine = runtime.engine();
                    let width = engine
                        .get_property(object, "width")
                        .ok()
                        .and_then(|v| v.as_f64())
                        .filter(|w| *w > 0.0)
                        .unwrap_or(1920.0) as u32;
                    let height = engine
                        .get_property(object, "height")
                        .ok()
                        .and_then(|v| v.as_f64())
                        .filter(|h| *h > 0.0)
                        .unwrap_or(1080.0) as u32;
                    let background = engine
                        .get_property(object, "color")
                        .ok()
                        .and_then(|v| match v {
                            kani_engine::QmlValue::String(text) => {
                                kani_render::Color::parse(&text).ok()
                            }
                            _ => None,
                        })
                        .map(|c| c.to_rgba8());
                    let (scene, _) = runtime.object_scene(object);
                    let content = kani_host::lock_raster::scene_to_lock_content(
                        &scene, width, height, background,
                    );
                    host.stage_lock_content(object.0, revision, content);
                }
            }
        }
        if let Some(worker) = x11_live.as_mut() {
            let _ = worker.pump(runtime.runtime_mut());
        }
        runtime.runtime_mut().poll_ipc();

        // Quickshell.reload() (or any host-managed reload) completed inside
        // ShellRuntime::tick; reconcile the live session against the new plan.
        if runtime.take_manifest_changed() {
            let new_plan = runtime.session_plan(&screens);
            if let Err(error) = apply_live_plan(
                &mut host,
                &runtime,
                &new_plan,
                &screens,
                &mut window_objects,
            ) {
                log::emit(
                    log::Level::Warn,
                    "kani",
                    format!("Configuration reload failed: {error}"),
                );
            } else {
                host.invalidate_presented();
                reattach_live_ipc(&mut runtime, ipc_server.as_ref());
                runtime.runtime_mut().poll_ipc();
                plan = new_plan;
                for popup in popup_ids.drain(..) {
                    let _ = host.adapter_mut().session_mut().close_popup(popup);
                }
                popup_ids = open_live_popups(&mut host, &plan, &window_objects);
                log::emit(
                    log::Level::Info,
                    "kani",
                    format!("Configuration reloaded: {}", root_file.display()),
                );
            }
        }

        if last_reload_check.elapsed() >= Duration::from_millis(250) {
            last_reload_check = Instant::now();
            let current = shell_files_mtimes(root_file);
            if current != mtimes {
                mtimes = current;
                if runtime.watch_files_enabled() {
                    match runtime.reload_from_source() {
                        Ok(()) => {
                            let new_plan = runtime.session_plan(&screens);
                            match apply_live_plan(
                                &mut host,
                                &runtime,
                                &new_plan,
                                &screens,
                                &mut window_objects,
                            ) {
                                Ok(()) => {
                                    host.invalidate_presented();
                                    reattach_live_ipc(&mut runtime, ipc_server.as_ref());
                                    runtime.runtime_mut().poll_ipc();
                                    plan = new_plan;
                                    for popup in popup_ids.drain(..) {
                                        let _ = host.adapter_mut().session_mut().close_popup(popup);
                                    }
                                    popup_ids = open_live_popups(&mut host, &plan, &window_objects);
                                    log::emit(
                                        log::Level::Info,
                                        "kani",
                                        format!("Configuration reloaded: {}", root_file.display()),
                                    );
                                }
                                Err(error) => {
                                    log::emit(
                                        log::Level::Warn,
                                        "kani",
                                        format!("Configuration reload failed: {error}"),
                                    );
                                }
                            }
                        }
                        Err(error) => {
                            log::emit(
                                log::Level::Warn,
                                "kani",
                                format!("Configuration reload failed: {error}"),
                            );
                        }
                    }
                }
            }
        }

        // Present only windows whose own revision/size is stale. A
        // per-window revision means an animation/video update in one
        // window no longer rebuilds or re-presents every other window.
        // `window_scene` itself is cached per window, so a stale window
        // whose visuals did not move still skips the bridge build.
        let _ = runtime.take_frame_dirty();
        let records: Vec<_> = host.adapter().windows().cloned().collect();
        for record in records {
            if !record.visible || record.surface.is_none() {
                continue;
            }
            let Some(object) = window_objects.get(&record.id).copied() else {
                continue;
            };
            let window_revision = runtime.window_revision(object);
            if host.is_scene_current(record.id, window_revision) {
                frame_stats.on_present_skip();
                continue;
            }
            let (width, height) = host
                .renderers()
                .get(&record.id)
                .map(|surface| (surface.width, surface.height))
                .unwrap_or_else(|| {
                    let (width, height, _) = kani_host::window_render_size(&record, &screens);
                    (width, height)
                });
            let build_start = Instant::now();
            let (built, reused) = {
                let before = runtime.scene_cache_stats();
                let (scene, _diagnostics) =
                    runtime.window_scene(object, Some(width as f32), Some(height as f32));
                let after = runtime.scene_cache_stats();
                (scene, after.1 > before.1)
            };
            if reused {
                frame_stats.on_scene_reuse();
            } else {
                frame_stats.on_scene_build(build_start.elapsed());
            }
            if host.renderers().contains_key(&record.id) {
                let render_start = Instant::now();
                let presented = host
                    .render_window_keyed(record.id, &built, window_revision)
                    .map_err(|err| err.to_string())?;
                if presented {
                    frame_stats.on_present(render_start.elapsed());
                } else {
                    frame_stats.on_present_skip();
                }
            }
        }
        host.adapter_mut().flush().map_err(|err| err.to_string())?;

        // Block until the next meaningful wakeup instead of busy-looping:
        // Wayland events (input/frame callbacks, also picked up above),
        // IPC wakeups, the earliest timer/animation deadline, or the frame
        // interval while animations are running. Idle shells sleep here.
        // The engine deadline paces infinite animations at their natural
        // cadence rather than forcing a 16ms tick for every window.
        let immediate_stream_work = runtime.runtime().engine().immediate_wakeup();
        let wait_timeout = if immediate_stream_work {
            Duration::ZERO
        } else {
            match runtime.next_frame_deadline_ms() {
                Some(0.0) => frame.saturating_sub(last_tick.elapsed()),
                Some(ms) => Duration::from_secs_f64(ms / 1000.0).min(idle_cap),
                None => idle_cap,
            }
        };
        if live_escape_or_closed(&host) {
            break;
        }
        let wait_start = Instant::now();
        let outcome = host
            .wait(Some(wait_timeout))
            .map_err(|err| err.to_string())?;
        let outcome_name = match outcome {
            kani_host::HostWait::WaylandReady => "wayland",
            kani_host::HostWait::Wakeup => "wakeup",
            kani_host::HostWait::Timeout => "timeout",
        };
        if outcome_name != last_wait_outcome {
            last_wait_outcome = outcome_name.to_string();
        }
        frame_stats.on_wait(outcome_name);
        let _ = wait_start;
        frame_stats.log_if_due();
        let _ = loop_start;
    }
    for popup in popup_ids {
        let _ = host.adapter_mut().session_mut().close_popup(popup);
    }
    if let Some(mut worker) = x11_live.take() {
        worker.shutdown();
    }
    let _ = host.shutdown();
    if let Some(server) = &ipc_server {
        server.shutdown();
    }
    runtime.runtime_mut().shutdown_ipc_server();
    drop(ipc_server);
    if instance_created {
        crate::ipc::cleanup_instance(&info);
    }
    Ok(0)
}

/// Inspect a config in-process for `frames`/`ui`/`memory` status stubs: loads
/// the shell headlessly, builds its manifest plan/session and returns real
/// window/popup/screen counts. Returns `None` when no config can be located.
pub fn inspect_config(cli: &Cli) -> Option<ConfigInspection> {
    let config = crate::command::try_locate_config_file(cli)?;
    let screens = screens_from_env();
    let mut headless = HeadlessShell::new(runtime_config(true), screens);
    headless.load_file(&config).ok()?;
    headless.run_ticks(0);
    let report = headless.report();
    let windows = headless
        .session()
        .windows()
        .map(|record| {
            format!(
                "{:?} {} {}",
                record.config.role,
                record.config.screen.as_deref().unwrap_or("-"),
                record.config.instance
            )
        })
        .collect();
    Some(ConfigInspection { report, windows })
}

pub fn run_shell(cli: &Cli, config: PathBuf, started: Instant) -> i32 {
    report_engine_env();
    let root_file = match std::fs::canonicalize(&config) {
        Ok(real) => real,
        Err(e) => {
            eprintln!(
                "Could not open config file at {:?}: {e}",
                config.display().to_string()
            );
            return 255;
        }
    };
    let text = match std::fs::read_to_string(&root_file) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("Could not read {:?}: {e}", root_file.display().to_string());
            return 255;
        }
    };
    let mut pragmas = match launch::parse(&text) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    drop(text);
    // Upstream launch.cpp: QS_APP_ID and QS_ICON_THEME are the defaults the pragmas override.
    pragmas.app_id = pragmas
        .app_id
        .take()
        .or_else(|| std::env::var("QS_APP_ID").ok().filter(|v| !v.is_empty()));
    pragmas.icon_theme = pragmas.icon_theme.take().or_else(|| {
        std::env::var("QS_ICON_THEME")
            .ok()
            .filter(|v| !v.is_empty())
    });
    launch::apply_env(&pragmas);
    if pragmas.enable_webengine {
        eprintln!(
            "kani: pragma EnableQtWebEngineQuick is ignored (no Qt WebEngine in the pure-Rust engine)"
        );
    }
    let shell_id = shell_id_for(&config, &pragmas);

    if cli.cmd == Command::Check {
        return check_shell(&root_file);
    }

    let verbose = cli.verbosity > 0;
    let forced_headless = launch::kani_env("HEADLESS").is_some_and(|v| v.trim() != "0");
    let has_wayland = std::env::var("WAYLAND_DISPLAY")
        .ok()
        .is_some_and(|v| !v.is_empty());
    if !forced_headless && has_wayland {
        match run_wayland(
            &root_file,
            &config,
            &shell_id,
            pragmas.app_id.as_deref(),
            verbose,
        ) {
            Ok(code) => return code,
            Err(error) => {
                eprintln!("kani: Wayland window unavailable ({error}); falling back to headless");
            }
        }
    }

    let ticks = launch::kani_env("TICKS")
        .and_then(|v| v.trim().parse::<u32>().ok())
        .unwrap_or(3);
    let screens = screens_from_env();
    headless_shell(
        &root_file,
        &config,
        &shell_id,
        pragmas.app_id.as_deref(),
        &screens,
        ticks,
        verbose,
        started,
    )
}

#[cfg(test)]
mod runtime_config_tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct EnvGuard {
        saved: Vec<(String, Option<std::ffi::OsString>)>,
    }

    impl EnvGuard {
        fn new() -> Self {
            Self { saved: Vec::new() }
        }
        fn set(&mut self, key: &str, value: Option<&str>) {
            self.saved.push((key.to_string(), std::env::var_os(key)));
            match value {
                Some(value) => unsafe { std::env::set_var(key, value) },
                None => unsafe { std::env::remove_var(key) },
            }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (key, value) in self.saved.drain(..).rev() {
                match value {
                    Some(value) => unsafe { std::env::set_var(key, value) },
                    None => unsafe { std::env::remove_var(key) },
                }
            }
        }
    }

    #[test]
    fn production_config_enables_split_buses_from_environment_overrides() {
        let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut env = EnvGuard::new();
        for key in [
            "KANI_SERVICE_BUS_ADDRESS",
            "KANI_DBUS_SESSION",
            "KANI_DBUS_SESSION_ADDRESS",
            "KANI_DBUS_SYSTEM",
            "KANI_DBUS_SYSTEM_ADDRESS",
            "DBUS_SESSION_BUS_ADDRESS",
            "DBUS_SYSTEM_BUS_ADDRESS",
            "KANI_GREETD_SOCKET",
            "GREETD_SOCK",
            "KANI_PAM_HELPER",
            "KANI_POLKIT_AGENT",
        ] {
            env.set(key, None);
        }
        env.set(
            "KANI_SERVICE_BUS_SESSION",
            Some("unix:path=/tmp/kani-test-session.sock"),
        );
        env.set(
            "KANI_SERVICE_BUS_SYSTEM",
            Some("unix:path=/tmp/kani-test-system.sock"),
        );
        let dir = std::env::temp_dir().join(format!("kani-greetd-config-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let socket = dir.join("greetd.sock");
        let _ = std::fs::write(&socket, b"");
        env.set("KANI_GREETD_SOCKET", Some(socket.to_str().unwrap()));
        let config = runtime_config(false);
        assert_eq!(
            config.service_session_bus_address.as_deref(),
            Some("unix:path=/tmp/kani-test-session.sock")
        );
        assert_eq!(
            config.service_system_bus_address.as_deref(),
            Some("unix:path=/tmp/kani-test-system.sock")
        );
        assert!(config.service_bus_address.is_none());
        assert_eq!(config.greetd_socket.as_deref(), Some(socket.as_path()));
        assert!(config.polkit_agent_enabled);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_single_address_and_isolated_mode_remain_compatible() {
        let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut env = EnvGuard::new();
        for key in [
            "KANI_SERVICE_BUS_SESSION",
            "KANI_SERVICE_BUS_SYSTEM",
            "KANI_DBUS_SESSION",
            "KANI_DBUS_SESSION_ADDRESS",
            "KANI_DBUS_SYSTEM",
            "KANI_DBUS_SYSTEM_ADDRESS",
            "DBUS_SESSION_BUS_ADDRESS",
            "DBUS_SYSTEM_BUS_ADDRESS",
            "KANI_GREETD_SOCKET",
            "GREETD_SOCK",
            "KANI_PAM_HELPER",
            "KANI_POLKIT_AGENT",
        ] {
            env.set(key, None);
        }
        env.set(
            "KANI_SERVICE_BUS_ADDRESS",
            Some("unix:path=/tmp/kani-test-legacy.sock"),
        );
        let production = runtime_config(false);
        assert_eq!(
            production.service_bus_address.as_deref(),
            Some("unix:path=/tmp/kani-test-legacy.sock")
        );
        let isolated = runtime_config(true);
        assert!(isolated.service_bus_address.is_none());
        assert!(isolated.service_session_bus_address.is_none());
        assert!(isolated.service_system_bus_address.is_none());
        assert!(!isolated.polkit_agent_enabled);
        assert!(isolated.pam_helper.is_none());
        assert!(isolated.greetd_socket.is_none());
    }
}
