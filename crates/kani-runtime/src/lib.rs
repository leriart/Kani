// SPDX-License-Identifier: AGPL-3.0-only
//! Headless Quickshell/Kabuto runtime layer for Kani's pure-Rust QML engine.
//!
//! `kani-runtime` sits on top of `qml-runtime` and `kani-shell` and registers
//! the Quickshell QML API used by Kabuto Shell: the `Quickshell` singleton,
//! window types (`PanelWindow`, `FloatingWindow`, `PopupWindow`, `Variants`,
//! `Region`, `ShellRoot`, `IpcHandler`, `Singleton`), `Quickshell.Io` types
//! with safe/injectable behaviour, and stubbed `Quickshell.Services.*`,
//! `Quickshell.Networking`, `Quickshell.Bluetooth`, `Quickshell.Wayland`,
//! `Quickshell.DBusMenu` and `Quickshell.Widgets` types.
//!
//! No Qt, display, Wayland socket, D-Bus session bus, audio server or network
//! connection is used. Processes are dry-run by default and file writes are
//! limited to injected virtual files or explicitly configured write roots.
//! See `README.md` for the list of stubs and known limitations.

pub mod advanced;
mod greetd;
pub mod io;
pub mod ipc;
mod parity;
mod parity_meta;
mod platform;
pub mod qt;
pub mod qt_controls;
pub mod qt_dialogs;
pub mod qt_effects;
pub mod qt_multimedia;
pub mod qt_kirigami;
pub mod qsmenu;
pub mod quickshell;
mod quickshell_advanced;
mod services;
pub mod state;
pub mod types;
pub mod x11;
pub mod widgets;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

pub use kani_shell::window::{
    Anchors, KeyboardInteractivity, Layer, Margins, WindowSpec,
};
pub use qml_runtime::{
    trace, Diagnostic, Engine, EngineConfig, InputModifiers, KeyEvent as InputKeyEvent, LoadError, ObjectId,
    PointerButton, QmlCacheConfig, QmlValue,
};
pub use serde_json;
pub use quickshell::{
    ManifestWindow, RuntimeManifest, WindowKind, build_manifest,
};
pub use ipc::{
    IpcError, IpcFunctionSpec, IpcHandlerInfo, IpcParam, IpcPropertySpec, IpcRegistry,
    IpcServer, IpcSignalEvent, IpcSignalSpec, IpcSocketOp, IpcSocketRequest, IpcStats, IpcType,
    IPC_CAPABILITIES, IPC_PROTOCOL, IPC_PROTOCOL_VERSION,
};
pub use state::{
    parse_screens, AudioBackendConfig, AudioPlayerKind, ClipboardSelection, RuntimeConfig,
    Screen, WaylandProtocolAction, WaylandProtocolBackend, WaylandProtocolEvent,
    audio_program_available, resolve_audio_backend_config,
};
pub use x11::{
    X11HeadlessAction, X11HeadlessBackend, X11HeadlessPanel, X11HeadlessScreen, X11HeadlessWindow,
};
pub use qt_dialogs::{DialogBackend, DialogFontSelection};

use state::{RuntimeState, SharedState};

/// Append-only JSON-lines frame writer shared by the runtime meter and SDK.
pub struct JsonlFrameLog {
    path: String,
    file: Option<std::fs::File>,
    lines: u64,
    error: String,
}

impl std::fmt::Debug for JsonlFrameLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsonlFrameLog")
            .field("path", &self.path)
            .field("lines", &self.lines)
            .field("open", &self.file.is_some())
            .finish()
    }
}

impl JsonlFrameLog {
    /// Open `path` for writing, truncating any previous contents.
    pub fn create(path: impl Into<String>) -> Result<Self, String> {
        let path = path.into();
        let file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path)
            .map_err(|error| format!("cannot open frame log {path}: {error}"))?;
        Ok(Self {
            path,
            file: Some(file),
            lines: 0,
            error: String::new(),
        })
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn lines(&self) -> u64 {
        self.lines
    }

    pub fn error(&self) -> &str {
        &self.error
    }

    pub fn is_open(&self) -> bool {
        self.file.is_some()
    }

    /// Write one JSON line and flush immediately so readers see frames live.
    pub fn write_value(&mut self, value: &serde_json::Value) {
        let Some(file) = self.file.as_mut() else {
            return;
        };
        use std::io::Write;
        let mut line = match serde_json::to_string(value) {
            Ok(line) => line,
            Err(error) => {
                self.error = format!("frame log serialization failed: {error}");
                return;
            }
        };
        line.push('\n');
        if let Err(error) = file.write_all(line.as_bytes()).and_then(|_| file.flush()) {
            self.error = format!("frame log write failed: {error}");
            self.file = None;
            return;
        }
        self.lines = self.lines.saturating_add(1);
    }

    /// Flush and close the underlying file while preserving counters.
    pub fn close(&mut self) {
        if let Some(file) = self.file.as_mut() {
            use std::io::Write;
            if let Err(error) = file.flush() {
                self.error = format!("frame log flush failed: {error}");
            }
        }
        self.file = None;
    }
}

/// Snapshot of frame-meter state preserved across a host-managed reload.
pub struct FrameMeterState {
    pub enabled: bool,
    pub started_ms: u64,
    pub count: u64,
    pub last_ms: f64,
    pub total_ms: f64,
    pub log: Option<JsonlFrameLog>,
}

/// A configured headless QML/Quickshell runtime.
pub struct Runtime {
    engine: Engine,
    shared: SharedState,
    quickshell: ObjectId,
    hyprland: ObjectId,
    service_singletons: BTreeMap<&'static str, ObjectId>,
    ipc: Arc<Mutex<IpcRegistry>>,
    ipc_server: Option<ipc::IpcServer>,
    root: Option<ObjectId>,
    ticks: u64,
    frame_meter_enabled: bool,
    frame_meter_started_ms: u64,
    frame_meter_count: u64,
    frame_meter_last_ms: f64,
    frame_meter_total_ms: f64,
    frame_log: Option<JsonlFrameLog>,
    x11: Rc<RefCell<x11::X11HeadlessBackend>>,
    x11_pointer: (i16, i16),
}

pub(crate) struct InstalledRuntime {
    pub shared: SharedState,
    pub quickshell: ObjectId,
    pub hyprland: ObjectId,
    pub service_singletons: BTreeMap<&'static str, ObjectId>,
    pub ipc: Arc<Mutex<IpcRegistry>>,
    pub x11: Rc<RefCell<x11::X11HeadlessBackend>>,
}

pub(crate) fn install_runtime_into(
    engine: &mut Engine,
    config: RuntimeConfig,
) -> InstalledRuntime {
    let shared = Rc::new(RefCell::new(RuntimeState::new(config)));
    let x11_backend = Rc::new(RefCell::new(x11::X11HeadlessBackend::new()));
    {
        let screens = shared
            .borrow()
            .screens
            .iter()
            .map(|screen| x11::X11HeadlessScreen {
                name: screen.name.clone(),
                x: screen.x,
                y: screen.y,
                width: screen.width.max(0) as u32,
                height: screen.height.max(0) as u32,
                scale: screen.scale,
                primary: screen.primary,
                refresh_mhz: 60_000,
                rotation: 1,
                output_id: 0,
                crtc_id: 0,
            })
            .collect::<Vec<_>>();
        x11_backend.borrow_mut().set_screens(screens);
    }
    // kani-shell first provides the complete base metadata (signals,
    // methods, defaults); kani-runtime extends it and adds native hooks.
    kani_shell::register_engine_types(engine);
    types::register_qtquick_types(engine);
    types::register_qtquick_native_hooks(engine);
    types::register_qtquick_metric_hooks(engine, shared.clone());
    quickshell::install_quickshell_types(engine);
    io::install_io_types(engine);
    services::install_service_types(engine);
    qt::install_qt_singleton(engine);
    qt_controls::install_controls(engine);
    qt_dialogs::install_dialogs(engine, shared.clone());
    qt_effects::install_effect_types(engine);
    qt_multimedia::install_multimedia(engine);
    qt_kirigami::install_kirigami(engine);
    advanced::install_advanced_types(engine);
    x11::install_x11_types(engine);
    parity::install_parity_types(engine);
    quickshell_advanced::install_quickshell_advanced_types(engine);
    qsmenu::install_qsmenu_types(engine);
    widgets::install_widget_types(engine);
    greetd::install_greetd_types(engine);
    platform::install_platform_types(engine);

    // Install the resolved production audio backend (capture/null in
    // isolated/test configs; a real PCM player child only when real
    // processes are enabled and a command is available).
    {
        let resolved = shared.borrow().config.resolved_audio_backend();
        qt_multimedia::install_audio_backend(resolved);
    }
    crate::trace::phase("runtime_types_registered", "");
    quickshell::register_variants_hooks(engine, shared.clone());
    io::register_io_hooks(engine, shared.clone());
    services::register_service_factories(engine);
    x11::register_x11_hooks(engine, x11_backend.clone());

    let (quickshell, hyprland) =
        quickshell::install_quickshell_singleton(engine, shared.clone());
    let service_singletons =
        services::install_service_singletons(engine, shared.clone());
    services::register_service_runtime_hooks(engine, shared.clone());

    let ipc = Arc::new(Mutex::new(IpcRegistry::new()));
    let ipc_pending = Rc::new(RefCell::new(HashSet::new()));
    ipc::install_ipc_hooks(engine, ipc.clone(), ipc_pending.clone());
    advanced::register_advanced_hooks(engine, shared.clone());
    parity::register_parity_hooks(engine, shared.clone());
    qsmenu::install_desktop_bridge(engine, &shared);
    qsmenu::register_qsmenu_hooks(engine, shared.clone());
    quickshell_advanced::register_quickshell_advanced_hooks(engine, shared.clone());
    platform::register_platform_hooks(engine, shared.clone());
    widgets::register_widget_hooks(engine, shared.clone());
    greetd::register_greetd_hooks(engine, shared.clone());
    crate::trace::phase("runtime_hooks_installed", "");

    {
        let destroy_shared = shared.clone();
        let destroy_ipc = ipc.clone();
        let destroy_pending = ipc_pending.clone();
        engine.register_native_global_destroy_hook(move |_engine, object| {
            {
                let mut state = destroy_shared.borrow_mut();
                state.raw_levels.remove(&object);
                state.variants.remove(&object);
            }
            destroy_pending.borrow_mut().remove(&object);
            let mut registry = ipc::lock_registry(&destroy_ipc);
            registry.unregister_object(object);
        });
    }

    InstalledRuntime {
        shared,
        quickshell,
        hyprland,
        service_singletons,
        ipc,
        x11: x11_backend,
    }
}

/// Install the complete Quickshell/Kabuto runtime layer into an engine owned
/// by an embedder (for example the SDK `QmlDocument` bridge).
pub fn install_into_engine(engine: &mut Engine, config: RuntimeConfig) {
    let _ = install_runtime_into(engine, config);
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

impl Runtime {
    /// Create a runtime with default headless configuration (one 1920x1080
    /// screen, dry-run process execution, real reads allowed, writes blocked).
    pub fn new() -> Self {
        Self::with_config(RuntimeConfig::default())
    }

    /// Create a runtime with an injectable configuration.
    pub fn with_config(config: RuntimeConfig) -> Self {
        let mut engine_config = EngineConfig {
            strict: config.strict,
            qml_cache: config.qml_cache.clone(),
            ..EngineConfig::default()
        };
        engine_config.max_flush_steps = engine_config.max_flush_steps.max(100_000);
        let engine = Engine::with_config(engine_config);
        Self::from_engine(engine, config)
    }

    /// Attach the runtime layer to an existing engine.
    pub fn from_engine(mut engine: Engine, config: RuntimeConfig) -> Self {
        let installed = install_runtime_into(&mut engine, config);

        Self {
            engine,
            shared: installed.shared,
            quickshell: installed.quickshell,
            hyprland: installed.hyprland,
            service_singletons: installed.service_singletons,
            ipc: installed.ipc,
            ipc_server: None,
            root: None,
            ticks: 0,
            frame_meter_enabled: false,
            frame_meter_started_ms: 0,
            frame_meter_count: 0,
            frame_meter_last_ms: 0.0,
            frame_meter_total_ms: 0.0,
            frame_log: None,
            x11: installed.x11,
            x11_pointer: (0, 0),
        }
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn engine_mut(&mut self) -> &mut Engine {
        &mut self.engine
    }

    // ------------------------------------------------------------------
    // Headless input forwarding (window logical coordinates)
    // ------------------------------------------------------------------

    pub fn hit_test(&self, x: f64, y: f64) -> Option<ObjectId> {
        self.engine.hit_test(x, y)
    }

    pub fn hit_test_in(&self, root: Option<ObjectId>, x: f64, y: f64) -> Option<ObjectId> {
        self.engine.hit_test_in(root, x, y)
    }

    pub fn mouse_press(&mut self, x: f64, y: f64, button: PointerButton, modifiers: InputModifiers) -> bool {
        self.engine.mouse_press(x, y, button, modifiers)
    }

    pub fn mouse_press_in(&mut self, root: Option<ObjectId>, x: f64, y: f64, button: PointerButton, modifiers: InputModifiers) -> bool {
        self.engine.mouse_press_in(root, x, y, button, modifiers)
    }

    pub fn mouse_move(&mut self, x: f64, y: f64, buttons: u32, modifiers: InputModifiers) -> bool {
        self.engine.mouse_move(x, y, buttons, modifiers)
    }

    pub fn mouse_move_in(&mut self, root: Option<ObjectId>, x: f64, y: f64, buttons: u32, modifiers: InputModifiers) -> bool {
        self.engine.mouse_move_in(root, x, y, buttons, modifiers)
    }

    pub fn mouse_release(&mut self, x: f64, y: f64, button: PointerButton, modifiers: InputModifiers) -> bool {
        self.engine.mouse_release(x, y, button, modifiers)
    }

    pub fn mouse_release_in(&mut self, root: Option<ObjectId>, x: f64, y: f64, button: PointerButton, modifiers: InputModifiers) -> bool {
        self.engine.mouse_release_in(root, x, y, button, modifiers)
    }

    pub fn hover(&mut self, x: f64, y: f64) -> bool {
        self.engine.hover(x, y)
    }

    pub fn hover_in(&mut self, root: Option<ObjectId>, x: f64, y: f64) -> bool {
        self.engine.hover_in(root, x, y)
    }

    pub fn pointer_leave(&mut self) {
        self.engine.pointer_leave();
    }

    pub fn pointer_leave_in(&mut self, root: Option<ObjectId>) {
        self.engine.pointer_leave_in(root);
    }

    pub fn wheel(&mut self, x: f64, y: f64, delta_x: f64, delta_y: f64, modifiers: InputModifiers) -> bool {
        self.engine.wheel(x, y, delta_x, delta_y, modifiers)
    }

    pub fn wheel_in(&mut self, root: Option<ObjectId>, x: f64, y: f64, delta_x: f64, delta_y: f64, modifiers: InputModifiers) -> bool {
        self.engine.wheel_in(root, x, y, delta_x, delta_y, modifiers)
    }

    pub fn tap(&mut self, x: f64, y: f64, button: PointerButton, modifiers: InputModifiers) -> bool {
        self.engine.tap(x, y, button, modifiers)
    }

    pub fn tap_in(&mut self, root: Option<ObjectId>, x: f64, y: f64, button: PointerButton, modifiers: InputModifiers) -> bool {
        self.engine.tap_in(root, x, y, button, modifiers)
    }

    pub fn touch_begin(&mut self, id: u64, x: f64, y: f64, modifiers: InputModifiers) -> bool {
        self.engine.touch_begin(id, x, y, modifiers)
    }

    pub fn touch_begin_in(&mut self, root: Option<ObjectId>, id: u64, x: f64, y: f64, modifiers: InputModifiers) -> bool {
        self.engine.touch_begin_in(root, id, x, y, modifiers)
    }

    pub fn touch_update(&mut self, id: u64, x: f64, y: f64, modifiers: InputModifiers) -> bool {
        self.engine.touch_update(id, x, y, modifiers)
    }

    pub fn touch_end(&mut self, id: u64) -> bool {
        self.engine.touch_end(id)
    }

    pub fn touch_cancel(&mut self) -> bool {
        self.engine.touch_cancel()
    }

    pub fn key_press_with_modifiers(&mut self, key: u32, text: &str, modifiers: InputModifiers) -> bool {
        self.engine.key_press_with_modifiers(key, text, modifiers)
    }

    pub fn key_release_with_modifiers(&mut self, key: u32, text: &str, modifiers: InputModifiers) -> bool {
        self.engine.key_release_with_modifiers(key, text, modifiers)
    }

    pub fn quickshell_object(&self) -> ObjectId {
        self.quickshell
    }

    pub fn hyprland_object(&self) -> ObjectId {
        self.hyprland
    }

    pub fn service_object(&self, name: &str) -> Option<ObjectId> {
        self.service_singletons.get(name).copied()
    }

    pub fn load_str(&mut self, source: &str) -> Result<ObjectId, LoadError> {
        let root = crate::trace::timed("runtime_load", "", || self.engine.load_str(source))?;
        self.root = Some(root);
        Ok(root)
    }

    pub fn load_file(&mut self, path: impl AsRef<Path>) -> Result<ObjectId, LoadError> {
        let root = crate::trace::timed("runtime_load", &format!("path={}", path.as_ref().display()), || {
            self.engine.load_file(path)
        })?;
        self.root = Some(root);
        Ok(root)
    }

    /// Detach the current IPC generation, destroy the loaded root (if any)
    /// and load `source` as a fresh instance generation.
    ///
    /// Loading is transactional: a parse or load error leaves the previous
    /// root, bindings and IPC handlers untouched instead of leaving the
    /// runtime without a document.
    pub fn reload_str(&mut self, source: &str) -> Result<ObjectId, LoadError> {
        let root = self.engine.load_str(source)?;
        self.finish_reload(root);
        Ok(root)
    }

    /// File counterpart of [`Runtime::reload_str`].
    pub fn reload_file(&mut self, path: impl AsRef<Path>) -> Result<ObjectId, LoadError> {
        let root = self.engine.load_file(path)?;
        self.finish_reload(root);
        Ok(root)
    }

    /// Observable audio backend state/statistics (capture vs real command,
    /// frames routed, child pid/running, diagnostics).
    pub fn audio_backend_stats(&self) -> qt_multimedia::AudioBackendStats {
        qt_multimedia::audio_backend_stats()
    }

    /// Per-MediaPlayer audio statistics for one object id from this
    /// runtime's engine (frames produced / last gain / has clip).
    pub fn player_audio_stats(&self, object: ObjectId) -> qt_multimedia::PlayerAudioStats {
        qt_multimedia::player_audio_stats(object)
    }

    /// Kill/reap any real audio child and drop per-object audio state.
    /// Called automatically on reload/unload; exposed for embedders/tests.
    pub fn shutdown_audio(&mut self) {
        qt_multimedia::shutdown_audio_backend();
    }

    fn finish_reload(&mut self, root: ObjectId) {
        // Reap any real audio child from the previous generation before it
        // is destroyed below (destroy hooks clean up per-object state;
        // this guarantees no orphan player processes after reload).
        qt_multimedia::shutdown_audio_backend();
        self.release_wayland_protocol_resources();
        let previous_root = self.root.replace(root);
        let generation = {
            let mut registry = ipc::lock_registry(&self.ipc);
            registry.next_generation()
        };
        if let Some(server) = &self.ipc_server {
            server.set_generation(generation);
            server.notify_reload(generation);
        }
        if let Some(old_root) = previous_root {
            self.engine.destroy_object(old_root);
        }
        self.engine.flush();
        // `engine.load_*` flushes the new generation before the generation
        // bump above clears the registry; re-register its IpcHandlers now so
        // they carry the new generation and remain callable.
        let ids = self.engine.object_ids();
        let mut registry = ipc::lock_registry(&self.ipc);
        for id in ids {
            if self.engine.type_name(id) == Some("IpcHandler") {
                registry.sync_handler(&self.engine, id);
            }
        }
    }

    fn begin_reload(&mut self) {
        qt_multimedia::shutdown_audio_backend();
        self.release_wayland_protocol_resources();
        let generation = {
            let mut registry = ipc::lock_registry(&self.ipc);
            registry.next_generation()
        };
        if let Some(server) = &self.ipc_server {
            server.set_generation(generation);
            server.notify_reload(generation);
        }
        if let Some(old_root) = self.root.take() {
            self.engine.destroy_object(old_root);
        }
        self.engine.flush();
    }

    /// Unload the current root object and detach IPC listeners.
    pub fn unload_root(&mut self) {
        self.begin_reload();
    }

    pub fn root(&self) -> Option<ObjectId> {
        self.root
    }

    /// Shared handle to the thread-safe IPC registry.
    pub fn ipc_handle(&self) -> Arc<Mutex<IpcRegistry>> {
        self.ipc.clone()
    }

    /// Attach an already-bound Unix-socket IPC server to this runtime. The
    /// server survives runtime replacement on reload as long as the caller
    /// keeps another handle; this runtime only polls and answers requests.
    pub fn attach_ipc_server(&mut self, server: ipc::IpcServer) {
        {
            let mut registry = ipc::lock_registry(&self.ipc);
            registry.sync_generation(server.generation());
        }
        self.ipc_server = Some(server);
        self.ipc_sync();
    }

    /// Bind and attach a Unix-socket IPC server on `path`.
    pub fn start_ipc_server(&mut self, path: impl Into<PathBuf>) -> std::io::Result<()> {
        let path = path.into();
        let instance = path
            .parent()
            .and_then(|parent| parent.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let server = ipc::IpcServer::bind(path, instance)?;
        self.attach_ipc_server(server);
        Ok(())
    }

    /// Detach (and, if this was the last handle, close) the IPC socket server.
    pub fn shutdown_ipc_server(&mut self) {
        if let Some(server) = self.ipc_server.take() {
            server.shutdown();
        }
    }

    pub fn ipc_server(&self) -> Option<&ipc::IpcServer> {
        self.ipc_server.as_ref()
    }

    /// Register handlers created by the last load and process pending socket
    /// requests plus queued signal events. Safe to call every frame; never
    /// blocks on client I/O.
    pub fn poll_ipc(&mut self) {
        let Some(server) = self.ipc_server.clone() else {
            return;
        };
        let requests = server.take_requests();
        for request in requests {
            let client_id = request.client_id;
            let op = request.op.clone();
            let result = match op {
                ipc::IpcSocketOp::Show { target, name } => {
                    self.ipc_sync();
                    Ok(self.ipc_show_json(&target, &name))
                }
                ipc::IpcSocketOp::Call {
                    target,
                    function,
                    args,
                } => {
                    self.ipc_sync();
                    let coerced = self.coerce_call_args(&target, &function, &args);
                    self.ipc_call(&target, &function, &coerced)
                        .map_err(|error| error.to_string())
                }
                ipc::IpcSocketOp::Prop { target, property } => self
                    .ipc_prop_get(&target, &property)
                    .map_err(|error| error.to_string()),
                ipc::IpcSocketOp::Subscribe {
                    target,
                    signal,
                    oneshot,
                } => {
                    self.ipc_connect_client(client_id);
                    self.ipc_sync();
                    let result = if oneshot {
                        self.ipc_subscribe_wait(client_id, &target, &signal)
                    } else {
                        self.ipc_subscribe(client_id, &target, &signal)
                    };
                    let generation = self.ipc_stats().generation;
                    result
                        .map(|subscription| {
                            serde_json::json!({
                                "subscription": subscription,
                                "target": target,
                                "signal": signal,
                                "oneshot": oneshot,
                                "generation": generation,
                            })
                        })
                        .map_err(|error| error.to_string())
                }
                ipc::IpcSocketOp::Status => Ok(self.status_json()),
                ipc::IpcSocketOp::Frames { action, arg } => {
                    Ok(self.frames_action_json(&action, &arg))
                }
                ipc::IpcSocketOp::Memory { action } => {
                    Ok(self.memory_action_json(&action))
                }
                ipc::IpcSocketOp::Disconnect => {
                    let removed = self.ipc_disconnect_client(client_id);
                    server.remove_client(client_id);
                    Ok(serde_json::json!({ "disconnected": true, "subscriptions": removed }))
                }
            };
            request.respond(result);
        }
        // Route queued signal events to their client's streaming thread.
        let events = {
            let mut registry = ipc::lock_registry(&self.ipc);
            registry.take_events(None)
        };
        for event in events {
            let payload = serde_json::json!({
                "type": "event",
                "event": "signal",
                "subscription": event.subscription_id,
                "target": event.target,
                "signal": event.signal,
                "args": event.args,
            });
            if !server.send_event(event.client_id, payload) {
                let mut registry = ipc::lock_registry(&self.ipc);
                registry.disconnect_client(event.client_id);
                server.remove_client(event.client_id);
            }
        }
    }

    fn ipc_show_json(&self, target: &str, name: &str) -> serde_json::Value {
        let handlers = self.ipc_handlers();
        let mut out = Vec::new();
        for handler in handlers {
            if !target.is_empty() && handler.target != target {
                continue;
            }
            let matches_name = |value: &str| name.is_empty() || value == name;
            let functions: Vec<serde_json::Value> = handler
                .functions
                .iter()
                .filter(|f| matches_name(&f.name))
                .map(|f| {
                    serde_json::json!({
                        "name": f.name,
                        "returns": f.returns.as_str(),
                        "params": f.params.iter().map(|p| serde_json::json!({
                            "name": p.name,
                            "type": p.ty.as_str(),
                        })).collect::<Vec<_>>(),
                    })
                })
                .collect();
            let properties: Vec<serde_json::Value> = handler
                .properties
                .iter()
                .filter(|p| matches_name(&p.name))
                .map(|p| {
                    serde_json::json!({
                        "name": p.name,
                        "type": p.ty.as_str(),
                        "readonly": p.readonly,
                    })
                })
                .collect();
            let signals: Vec<serde_json::Value> = handler
                .signals
                .iter()
                .filter(|s| matches_name(&s.name))
                .map(|s| {
                    serde_json::json!({
                        "name": s.name,
                        "params": s.params.iter().map(|p| serde_json::json!({
                            "name": p.name,
                            "type": p.ty.as_str(),
                        })).collect::<Vec<_>>(),
                    })
                })
                .collect();
            if !name.is_empty() && functions.is_empty() && properties.is_empty() && signals.is_empty() {
                continue;
            }
            out.push(serde_json::json!({
                "target": handler.target,
                "enabled": handler.enabled,
                "generation": handler.generation,
                "functions": functions,
                "properties": properties,
                "signals": signals,
            }));
        }
        serde_json::json!({ "handlers": out })
    }

    fn coerce_call_args(
        &self,
        target: &str,
        function: &str,
        args: &[serde_json::Value],
    ) -> Vec<serde_json::Value> {
        use serde_json::Value;
        let handler = self
            .ipc_handlers()
            .into_iter()
            .find(|handler| handler.target == target);
        let spec = handler
            .as_ref()
            .and_then(|handler| handler.functions.iter().find(|f| f.name == function))
            .cloned();
        args.iter()
            .enumerate()
            .map(|(index, arg)| {
                let Value::String(text) = arg else {
                    return arg.clone();
                };
                let ty = spec
                    .as_ref()
                    .and_then(|spec| spec.params.get(index))
                    .map(|param| param.ty)
                    .unwrap_or(IpcType::Any);
                match ty {
                    IpcType::String | IpcType::Color => Value::String(text.clone()),
                    IpcType::Int => text
                        .trim()
                        .parse::<i64>()
                        .map(|n| Value::Number(n.into()))
                        .unwrap_or_else(|_| Value::String(text.clone())),
                    IpcType::Real => text
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .and_then(serde_json::Number::from_f64)
                        .map(Value::Number)
                        .unwrap_or_else(|| Value::String(text.clone())),
                    IpcType::Bool => match text.trim().to_ascii_lowercase().as_str() {
                        "true" | "1" | "yes" | "on" => Value::Bool(true),
                        "false" | "0" | "no" | "off" => Value::Bool(false),
                        _ => Value::String(text.clone()),
                    },
                    IpcType::Void => Value::Null,
                    IpcType::Any => {
                        let trimmed = text.trim();
                        if trimmed.starts_with(['[', '{', '"'])
                            || matches!(trimmed, "true" | "false" | "null")
                            || trimmed.parse::<f64>().is_ok()
                        {
                            serde_json::from_str(trimmed)
                                .unwrap_or_else(|_| Value::String(text.clone()))
                        } else {
                            Value::String(text.clone())
                        }
                    }
                }
            })
            .collect()
    }

    /// Live runtime status snapshot used by diagnostics commands.
    pub fn status_json(&self) -> serde_json::Value {
        let stats = self.ipc_stats();
        let manifest = self.manifest();
        let handlers: Vec<String> = self
            .ipc_handlers()
            .into_iter()
            .map(|handler| handler.target)
            .collect();
        serde_json::json!({
            "pid": std::process::id(),
            "rss_kb": process_rss_kb(),
            "objects": self.engine.object_ids().len(),
            "diagnostics": self.engine.diagnostics().len(),
            "ticks": self.ticks,
            "screens": self.screens().iter().map(|screen| serde_json::json!({
                "name": screen.name,
                "width": screen.width,
                "height": screen.height,
                "scale": screen.scale,
                "primary": screen.primary,
            })).collect::<Vec<_>>(),
            "manifest_windows": manifest.windows.len(),
            "windows": manifest.windows.iter().map(|window| serde_json::json!({
                "type": window.type_name,
                "id": window.id_name,
                "role": window.role,
                "namespace": window.spec.namespace,
                "output": window.spec.output,
                "size": window.spec.size.map(|(w, h)| serde_json::json!([w, h])),
                "visible": window.spec.visible,
            })).collect::<Vec<_>>(),
            "ipc": {
                "generation": stats.generation,
                "handlers": stats.handlers,
                "functions": stats.functions,
                "properties": stats.properties,
                "signals": stats.signals,
                "clients": stats.clients,
                "socket_clients": self.ipc_server.as_ref().map(|s| s.client_count()).unwrap_or(0),
                "subscriptions": stats.subscriptions,
                "pending_events": stats.pending_events,
                "registered_handlers": stats.registered_handlers,
                "unregistered_handlers": stats.unregistered_handlers,
                "subscribed_signals": stats.subscribed_signals,
                "removed_subscriptions": stats.removed_subscriptions,
                "dispatched_signals": stats.dispatched_signals,
                "delivered_events": stats.delivered_events,
                "targets": handlers,
                "socket": self.ipc_server.as_ref().map(|s| s.path().to_string_lossy().into_owned()),
            },
            "frames": self.frames_json(),
            "memory": self.reclaim_stats_json(),
            "x11": self.x11_status_json(),
        })
    }

    fn reclaim_stats_json(&self) -> serde_json::Value {
        let ipc_stats = self.ipc_stats();
        let shared = self.shared.borrow();
        let wayland = &shared.wayland_protocol;
        let last_wayland_entries = wayland.last_corner_actions.len()
            + wayland.last_global_shortcuts.len()
            + wayland.last_effects.len()
            + wayland.last_monitors.len()
            + wayland.last_screencopy.len();
        let cache_entries = shared.exec_log.len()
            + shared.process_log.len()
            + shared.raw_levels.len()
            + shared.variants.len()
            + shared.media.len()
            + shared.files.len()
            + shared.fonts.len()
            + wayland.actions.len()
            + last_wayland_entries
            + ipc_stats.pending_events;
        serde_json::json!({
            "objects": self.engine.object_ids().len(),
            "scopes": self.engine.scope_count(),
            "bindings": self.engine.bindings().len(),
            "async_jobs": self.engine.pending_async_jobs(),
            "diagnostics": self.engine.diagnostics().len(),
            "ipc_pending_events": ipc_stats.pending_events,
            "caches": {
                "exec_log": shared.exec_log.len(),
                "process_log": shared.process_log.len(),
                "raw_levels": shared.raw_levels.len(),
                "variants": shared.variants.len(),
                "media": shared.media.len(),
                "files": shared.files.len(),
                "fonts": shared.fonts.len(),
                "wayland_actions": wayland.actions.len(),
                "wayland_last": last_wayland_entries,
                "total_entries": cache_entries,
            },
        })
    }

    /// Deterministic memory reclaim pass: flush pending object destruction,
    /// clean the persistent QML cache, drop transient process/exec logs and
    /// trim maps referencing objects that no longer exist. Root objects,
    /// active QML services and live IPC subscriptions are preserved.
    pub fn reclaim_memory(&mut self) -> serde_json::Value {
        let before = self.reclaim_stats_json();
        // Flush pending destroy queue / deferred bindings and run the
        // persistent AST cache cleanup hook (JS arena GC if exposed by a
        // future engine build is triggered through the same flush path).
        self.engine.flush();
        let qml_cache_removed = self.engine.cleanup_qml_cache();
        let alive: std::collections::HashSet<ObjectId> = self
            .engine
            .object_ids()
            .into_iter()
            .filter(|id| self.engine.object(*id).is_some_and(|object| !object.destroyed))
            .collect();
        let mut cleared_logs = 0usize;
        let mut trimmed_maps = 0usize;
        {
            let mut shared = self.shared.borrow_mut();
            cleared_logs += shared.exec_log.len() + shared.process_log.len();
            shared.exec_log.clear();
            shared.process_log.clear();
            let before_len = shared.raw_levels.len();
            shared.raw_levels.retain(|object, _| alive.contains(object));
            trimmed_maps += before_len.saturating_sub(shared.raw_levels.len());
            let before_len = shared.variants.len();
            shared.variants.retain(|object, _| alive.contains(object));
            trimmed_maps += before_len.saturating_sub(shared.variants.len());
            let before_len = shared.media.len();
            shared.media.retain(|object, _| alive.contains(object));
            trimmed_maps += before_len.saturating_sub(shared.media.len());
            let alive_u64: std::collections::HashSet<u64> =
                alive.iter().map(|id| id.0).collect();
            let proto = &mut shared.wayland_protocol;
            let before_len = proto.last_corner_actions.len();
            proto.last_corner_actions.retain(|id, _| alive_u64.contains(id));
            proto.last_global_shortcuts.retain(|id, _| alive_u64.contains(id));
            proto.last_effects.retain(|id, _| alive_u64.contains(id));
            proto.last_monitors.retain(|id, _| alive_u64.contains(id));
            proto.last_screencopy.retain(|id, _| alive_u64.contains(id));
            trimmed_maps += before_len.saturating_sub(proto.last_corner_actions.len());
        }
        // Drop finished/pending destroy entries that are already gone and
        // settle any bindings created by trimming.
        self.engine.flush();
        let after = self.reclaim_stats_json();
        let before_caches = before["caches"]["total_entries"].as_u64().unwrap_or(0);
        let after_caches = after["caches"]["total_entries"].as_u64().unwrap_or(0);
        let before_objects = before["objects"].as_u64().unwrap_or(0);
        let after_objects = after["objects"].as_u64().unwrap_or(0);
        let reclaimed_cache_entries = before_caches.saturating_sub(after_caches);
        serde_json::json!({
            "ok": true,
            "action": "reclaim",
            "before": before,
            "after": after,
            "reclaimed_cache_entries": reclaimed_cache_entries,
            "reclaimed_objects": before_objects.saturating_sub(after_objects),
            "qml_cache_removed": qml_cache_removed,
            "cleared_log_entries": cleared_logs,
            "trimmed_map_entries": trimmed_maps,
            "js_gc": "flush",
            "rss_kb": process_rss_kb(),
        })
    }

    fn frames_json(&self) -> serde_json::Value {
        let log = self.frame_log.as_ref();
        let diagnostic = if let Some(log) = log {
            if !log.error().is_empty() {
                log.error().to_string()
            } else if log.lines() == 0 {
                if log.is_open() {
                    "frame log enabled but no frames logged yet".to_string()
                } else {
                    "frame log stopped with no frames logged".to_string()
                }
            } else {
                String::new()
            }
        } else if self.frame_meter_enabled {
            String::new()
        } else {
            String::new()
        };
        serde_json::json!({
            "enabled": self.frame_meter_enabled,
            "count": self.frame_meter_count,
            "ticks": self.ticks,
            "last_ms": self.frame_meter_last_ms,
            "total_ms": self.frame_meter_total_ms,
            "average_ms": if self.frame_meter_count > 0 {
                self.frame_meter_total_ms / self.frame_meter_count as f64
            } else { 0.0 },
            "file": log.map(|log| log.path().to_string()),
            "logging": log.is_some_and(|log| log.is_open()),
            "logged_lines": log.map(|log| log.lines()).unwrap_or(0),
            "log_error": log.map(|log| log.error().to_string()).filter(|e| !e.is_empty()),
            "diagnostic": if diagnostic.is_empty() { serde_json::Value::Null } else { serde_json::Value::String(diagnostic) },
        })
    }

    /// Start logging per-frame records to `path` (truncating existing data)
    /// and enable the frame meter.
    pub fn start_frame_log(&mut self, path: &str) -> Result<(), String> {
        let log = JsonlFrameLog::create(path)?;
        self.frame_log = Some(log);
        self.frame_meter_enabled = true;
        self.frame_meter_started_ms = self.ticks.saturating_mul(16);
        self.frame_meter_count = 0;
        self.frame_meter_last_ms = 0.0;
        self.frame_meter_total_ms = 0.0;
        Ok(())
    }

    /// Flush and close the frame log without discarding its status counters.
    pub fn stop_frame_log(&mut self) {
        if let Some(log) = self.frame_log.as_mut() {
            log.close();
        }
    }

    /// Frame log path/count/error snapshot for diagnostics/tests.
    pub fn frame_log_status(&self) -> Option<(&str, u64, &str, bool)> {
        self.frame_log
            .as_ref()
            .map(|log| (log.path(), log.lines(), log.error(), log.is_open()))
    }

    /// Preserve frame-meter settings and the open log file across a
    /// host-managed runtime replacement/reload.
    pub fn take_frame_state(&mut self) -> FrameMeterState {
        FrameMeterState {
            enabled: self.frame_meter_enabled,
            started_ms: self.frame_meter_started_ms,
            count: self.frame_meter_count,
            last_ms: self.frame_meter_last_ms,
            total_ms: self.frame_meter_total_ms,
            log: self.frame_log.take(),
        }
    }

    pub fn restore_frame_state(&mut self, state: FrameMeterState) {
        self.frame_meter_enabled = state.enabled;
        self.frame_meter_started_ms = state.started_ms;
        self.frame_meter_count = state.count;
        self.frame_meter_last_ms = state.last_ms;
        self.frame_meter_total_ms = state.total_ms;
        self.frame_log = state.log;
    }

    pub fn frames_action_json(&mut self, action: &str, arg: &str) -> serde_json::Value {
        let mut error: Option<String> = None;
        match action {
            "start" | "start-presentation" => {
                if !arg.is_empty() {
                    let path = if action == "start-presentation" {
                        format!("{arg}.presentation.jsonl")
                    } else {
                        arg.to_string()
                    };
                    if let Err(err) = self.start_frame_log(&path) {
                        error = Some(err);
                        self.frame_meter_enabled = false;
                    }
                } else {
                    self.frame_log = None;
                    self.frame_meter_enabled = true;
                    self.frame_meter_started_ms = self.ticks.saturating_mul(16);
                    self.frame_meter_count = 0;
                    self.frame_meter_last_ms = 0.0;
                    self.frame_meter_total_ms = 0.0;
                }
            }
            "reset" => {
                self.frame_meter_count = 0;
                self.frame_meter_last_ms = 0.0;
                self.frame_meter_total_ms = 0.0;
            }
            "stop" => {
                self.frame_meter_enabled = false;
                self.stop_frame_log();
            }
            "memory" => {
                if arg == "reclaim" {
                    let report = self.reclaim_memory();
                    return serde_json::json!({
                        "action": "memory",
                        "arg": arg,
                        "reclaim": report,
                        "frames": self.frames_json(),
                        "status": self.status_json(),
                        "ok": report["ok"],
                    });
                }
            }
            "stats" | "" => {}
            _ => {}
        }
        let frames = self.frames_json();
        let diagnostic = frames
            .get("diagnostic")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        serde_json::json!({
            "action": if action.is_empty() { "stats" } else { action },
            "arg": arg,
            "frames": frames,
            "status": self.status_json(),
            "ok": error.is_none(),
            "error": error,
            "diagnostic": diagnostic,
        })
    }

    /// `memory`/`memory reclaim` IPC action.
    pub fn memory_action_json(&mut self, action: &str) -> serde_json::Value {
        match action {
            "reclaim" => serde_json::json!({
                "action": "reclaim",
                "reclaim": self.reclaim_memory(),
                "status": self.status_json(),
                "ok": true,
            }),
            _ => serde_json::json!({
                "action": if action.is_empty() { "stats" } else { action },
                "rss_kb": process_rss_kb(),
                "stats": self.reclaim_stats_json(),
                "status": self.status_json(),
                "ok": true,
            }),
        }
    }

    /// Flush pending bindings and sync newly created/updated `IpcHandler`s
    /// into the registry.
    pub fn ipc_sync(&mut self) {
        self.engine.flush();
    }

    pub(crate) fn note_frame_tick(&mut self, dt_ms: f64) {
        self.ticks = self.ticks.saturating_add(1);
        if !self.frame_meter_enabled {
            return;
        }
        self.frame_meter_count = self.frame_meter_count.saturating_add(1);
        self.frame_meter_last_ms = dt_ms.max(0.0);
        self.frame_meter_total_ms += dt_ms.max(0.0);
        if self.frame_log.is_none() {
            return;
        }
        let frame_index = self.frame_meter_count;
        let frame_ms = self.frame_meter_last_ms;
        let average_ms = if self.frame_meter_count > 0 {
            self.frame_meter_total_ms / self.frame_meter_count as f64
        } else {
            0.0
        };
        let timestamp_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let manifest = self.manifest();
        let windows: Vec<serde_json::Value> = manifest
            .windows
            .iter()
            .map(|window| {
                serde_json::json!({
                    "type": window.type_name,
                    "id": window.id_name,
                    "role": window.role,
                    "namespace": window.spec.namespace,
                    "output": window.spec.output,
                    "size": window.spec.size.map(|(w, h)| serde_json::json!([w, h])),
                    "visible": window.spec.visible,
                })
            })
            .collect();
        let window_count = windows.len();
        let records: Vec<serde_json::Value> = if windows.is_empty() {
            vec![serde_json::json!({
                "timestamp_ms": timestamp_ms,
                "frame": frame_index,
                "frame_ms": frame_ms,
                "avg_ms": average_ms,
                "window_count": 0,
                "windows": [],
            })]
        } else {
            windows
                .into_iter()
                .enumerate()
                .map(|(index, window)| {
                    serde_json::json!({
                        "timestamp_ms": timestamp_ms,
                        "frame": frame_index,
                        "frame_ms": frame_ms,
                        "avg_ms": average_ms,
                        "window_index": index,
                        "window_count": window_count,
                        "window": window,
                    })
                })
                .collect()
        };
        if let Some(log) = self.frame_log.as_mut() {
            for record in &records {
                log.write_value(record);
            }
        }
    }

    /// Call an IPC handler function. The registry lock is not held while the
    /// engine flushes, so signals can be routed to subscribers safely.
    pub fn ipc_call(
        &mut self,
        target: &str,
        function: &str,
        args: &[serde_json::Value],
    ) -> Result<serde_json::Value, IpcError> {
        let (object, spec, qml_args) = {
            let registry = ipc::lock_registry(&self.ipc);
            registry.prepare_call(target, function, args)?
        };
        let result = self
            .engine
            .invoke(object, function, qml_args)
            .map_err(|error| IpcError::Invoke(error.to_string()))?;
        let value = ipc::encode_call_result(&spec, &result)?;
        self.engine.flush();
        Ok(value)
    }

    /// Read an IPC handler property.
    pub fn ipc_prop_get(
        &mut self,
        target: &str,
        property: &str,
    ) -> Result<serde_json::Value, IpcError> {
        self.engine.flush();
        let registry = ipc::lock_registry(&self.ipc);
        registry.prop_get(&self.engine, target, property)
    }

    /// Subscribe a client to a handler signal.
    pub fn ipc_subscribe(
        &mut self,
        client_id: u64,
        target: &str,
        signal: &str,
    ) -> Result<u64, IpcError> {
        self.ipc_sync();
        let mut registry = ipc::lock_registry(&self.ipc);
        registry.subscribe(client_id, target, signal)
    }

    /// Subscribe for a single (`Kani ipc wait`) signal delivery.
    pub fn ipc_subscribe_wait(
        &mut self,
        client_id: u64,
        target: &str,
        signal: &str,
    ) -> Result<u64, IpcError> {
        self.ipc_sync();
        let mut registry = ipc::lock_registry(&self.ipc);
        registry.subscribe_wait(client_id, target, signal)
    }

    pub fn ipc_unsubscribe(&mut self, subscription_id: u64) -> bool {
        let mut registry = ipc::lock_registry(&self.ipc);
        registry.unsubscribe(subscription_id)
    }

    pub fn ipc_connect_client(&mut self, client_id: u64) -> bool {
        let mut registry = ipc::lock_registry(&self.ipc);
        registry.connect_client(client_id)
    }

    /// Disconnect a client, detaching its subscriptions and dropping queued
    /// events. Returns the number of subscriptions removed.
    pub fn ipc_disconnect_client(&mut self, client_id: u64) -> usize {
        let mut registry = ipc::lock_registry(&self.ipc);
        registry.disconnect_client(client_id)
    }

    /// Drain queued signal events (optionally for one client only).
    pub fn ipc_take_events(&mut self, client_id: Option<u64>) -> Vec<IpcSignalEvent> {
        let mut registry = ipc::lock_registry(&self.ipc);
        registry.take_events(client_id)
    }

    pub fn ipc_stats(&self) -> IpcStats {
        let registry = ipc::lock_registry(&self.ipc);
        registry.stats()
    }

    pub fn ipc_handlers(&self) -> Vec<IpcHandlerInfo> {
        let registry = ipc::lock_registry(&self.ipc);
        registry.handlers()
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        self.engine.diagnostics()
    }

    /// Screen list currently exposed through `Quickshell.screens`.
    pub fn screens(&self) -> Vec<Screen> {
        self.shared.borrow().screens.clone()
    }

    /// Replace the screen list and update the bound `Quickshell.screens`
    /// property (bindings and `Variants` delegates re-evaluate on `flush`).
    pub fn set_screens(&mut self, screens: Vec<Screen>) {
        self.x11.borrow_mut().set_screens(
            screens
                .iter()
                .map(|screen| x11::X11HeadlessScreen {
                    name: screen.name.clone(),
                    x: screen.x,
                    y: screen.y,
                    width: screen.width.max(0) as u32,
                    height: screen.height.max(0) as u32,
                    scale: screen.scale,
                    primary: screen.primary,
                    refresh_mhz: 60_000,
                    rotation: 1,
                    output_id: 0,
                    crtc_id: 0,
                })
                .collect(),
        );
        self.shared.borrow_mut().screens = screens;
        let screens = self.shared.borrow().screens.clone();
        // Replace the previous ShellScreen object set instead of leaking old
        // screen objects across output hotplug cycles.
        if let Ok(QmlValue::Array(previous)) = self.engine.get_property(self.quickshell, "screens") {
            for item in previous {
                if let QmlValue::Object(id) = item {
                    if self.engine.type_name(id) == Some("ShellScreen") {
                        self.engine.destroy_object(id);
                    }
                }
            }
        }
        let value = quickshell_advanced::build_screens_value(&mut self.engine, &screens);
        let _ = self.engine.set_property(self.quickshell, "screens", value);
    }

    /// Apply one live X11 event (snapshot or input) from a host worker.
    pub fn apply_x11_live_event(&mut self, event: x11::X11LiveEvent) {
        match event {
            x11::X11LiveEvent::Snapshot(snapshot) => self.apply_x11_live_snapshot(&snapshot),
            x11::X11LiveEvent::Input(input) => {
                self.dispatch_x11_input(input);
            }
            x11::X11LiveEvent::Diagnostic(message) => {
                {
                    let mut backend = self.x11.borrow_mut();
                    backend.error = message;
                }
                let backend = self.x11.borrow().clone();
                crate::x11::notify_x11_live(&mut self.engine, &backend, &[], &[], None, false);
            }
        }
    }

    /// Merge a live X11 session snapshot into the QML `X11Connection` model
    /// and `X11Window`/spaces state, emitting change signals.
    pub fn apply_x11_live_snapshot(&mut self, snapshot: &x11::X11LiveSnapshot) {
        // Keep Quickshell.screens in sync with real RandR outputs when present.
        if !snapshot.screens.is_empty() {
            let runtime_screens: Vec<Screen> = snapshot
                .screens
                .iter()
                .map(|screen| {
                    let mut out = Screen::new(
                        screen.name.clone(),
                        screen.width.max(1) as i32,
                        screen.height.max(1) as i32,
                        if screen.scale > 0.0 { screen.scale } else { 1.0 },
                        screen.primary,
                    );
                    out.x = screen.x;
                    out.y = screen.y;
                    out
                })
                .collect();
            let changed = {
                let current = &self.shared.borrow().screens;
                current.len() != runtime_screens.len()
                    || current
                        .iter()
                        .zip(runtime_screens.iter())
                        .any(|(a, b)| {
                            a.name != b.name
                                || a.width != b.width
                                || a.height != b.height
                                || a.x != b.x
                                || a.y != b.y
                                || a.scale != b.scale
                                || a.primary != b.primary
                        })
            };
            if changed {
                self.set_screens(runtime_screens);
            }
        }
        let (added, removed, connected_event, reconnected) = {
            let mut backend = self.x11.borrow_mut();
            let was_connected = backend.connected;
            let old_reconnect = backend.reconnect_count;
            let previous_non_panel: Vec<u32> = backend
                .windows
                .keys()
                .copied()
                .filter(|id| {
                    !backend
                        .panels
                        .values()
                        .any(|panel| panel.window_id == *id)
                })
                .collect();
            let incoming_ids: std::collections::BTreeSet<u32> =
                snapshot.windows.iter().map(|window| window.id).collect();
            let panel_ids: std::collections::BTreeSet<u32> = backend
                .panels
                .values()
                .map(|panel| panel.window_id)
                .collect();
            let removed: Vec<u32> = previous_non_panel
                .iter()
                .copied()
                .filter(|id| !incoming_ids.contains(id))
                .collect();
            let added: Vec<u32> = snapshot
                .windows
                .iter()
                .filter(|window| {
                    !panel_ids.contains(&window.id) && !backend.windows.contains_key(&window.id)
                })
                .map(|window| window.id)
                .collect();
            for id in &removed {
                backend.windows.remove(id);
            }
            for window in &snapshot.windows {
                if panel_ids.contains(&window.id) {
                    continue;
                }
                backend.windows.insert(window.id, window.clone());
            }
            backend.connected = snapshot.connected;
            if !snapshot.display.is_empty() {
                backend.display = snapshot.display.clone();
            }
            if !snapshot.server_name.is_empty() {
                backend.name = snapshot.server_name.clone();
            }
            backend.error = snapshot.error.clone();
            if let Some(first) = snapshot.diagnostics.first() {
                if backend.error.is_empty() {
                    backend.error = first.clone();
                }
            }
            if !snapshot.screens.is_empty() {
                backend.screens = snapshot.screens.clone();
            }
            backend.active_window = snapshot.active_window;
            backend.current_workspace = snapshot.current_workspace;
            backend.workspace_count = snapshot.workspace_count.max(1);
            backend.atoms = snapshot.atoms.clone();
            backend.root_properties = snapshot.root_properties.clone();
            backend.extension_status = snapshot.extension_status.clone();
            if !snapshot.keyboard_map.keysyms.is_empty() {
                backend.keyboard_map = snapshot.keyboard_map.clone();
            }
            if !snapshot.randr_output_properties.is_empty() {
                backend.root_properties.extend(
                    snapshot
                        .randr_output_properties
                        .iter()
                        .map(|(key, value)| (format!("RANDR_{key}"), value.clone())),
                );
            }
            if !snapshot.selection_clipboard.is_empty() {
                backend
                    .root_properties
                    .insert("CLIPBOARD".to_string(), snapshot.selection_clipboard.clone());
            }
            if !snapshot.selection_primary.is_empty() {
                backend
                    .root_properties
                    .insert("PRIMARY".to_string(), snapshot.selection_primary.clone());
            }
            let reconnected = snapshot.reconnect_count > old_reconnect || old_reconnect > 0 && snapshot.connected && !was_connected;
            if snapshot.reconnect_count > backend.reconnect_count {
                backend.reconnect_count = snapshot.reconnect_count;
            }
            let connected_event = if was_connected != snapshot.connected {
                Some(snapshot.connected)
            } else {
                None
            };
            (added, removed, connected_event, reconnected)
        };
        let backend = self.x11.borrow().clone();
        crate::x11::notify_x11_live(
            &mut self.engine,
            &backend,
            &added,
            &removed,
            connected_event,
            reconnected,
        );
    }

    /// Dispatch a live X11 key/pointer event into the QML engine.
    pub fn dispatch_x11_input(&mut self, input: x11::X11LiveInput) {
        match input {
            x11::X11LiveInput::Key {
                keycode,
                state,
                pressed,
                keysym,
                base_keysym,
                ..
            } => {
                let modifiers = x11::x11_modifier_mask(state);
                let (key, text) = {
                    let mut backend = self.x11.borrow_mut();
                    let map = backend.keyboard_map.clone();
                    x11::translate_x11_key_with_map(
                        keycode,
                        state,
                        keysym,
                        base_keysym,
                        Some(&map),
                        &mut backend.pending_dead_key,
                    )
                };
                if pressed {
                    self.engine.key_press_with_modifiers(key, &text, modifiers);
                } else {
                    self.engine.key_release_with_modifiers(key, &text, modifiers);
                }
            }
            x11::X11LiveInput::RawKey {
                keycode,
                pressed,
                state,
                ..
            } => {
                let modifiers = x11::x11_modifier_mask(state);
                let (key, text) = {
                    let mut backend = self.x11.borrow_mut();
                    let map = backend.keyboard_map.clone();
                    x11::translate_x11_key_with_map(
                        keycode,
                        state,
                        0,
                        0,
                        Some(&map),
                        &mut backend.pending_dead_key,
                    )
                };
                if pressed {
                    self.engine.key_press_with_modifiers(key, &text, modifiers);
                } else {
                    self.engine
                        .key_release_with_modifiers(key, &text, modifiers);
                }
            }
            x11::X11LiveInput::Button {
                button,
                x,
                y,
                state,
                pressed,
                ..
            } => {
                self.x11_pointer = (x, y);
                let modifiers = x11::x11_modifier_mask(state);
                let px = x as f64;
                let py = y as f64;
                match button {
                    4 if pressed => {
                        self.engine.wheel(px, py, 0.0, 120.0, modifiers);
                    }
                    5 if pressed => {
                        self.engine.wheel(px, py, 0.0, -120.0, modifiers);
                    }
                    _ => {
                        let pointer = match button {
                            1 => Some(PointerButton::Left),
                            2 => Some(PointerButton::Middle),
                            3 => Some(PointerButton::Right),
                            8 => Some(PointerButton::Back),
                            9 => Some(PointerButton::Forward),
                            _ => None,
                        };
                        if let Some(pointer) = pointer {
                            if pressed {
                                self.engine.mouse_press(px, py, pointer, modifiers);
                            } else {
                                self.engine.mouse_release(px, py, pointer, modifiers);
                            }
                        }
                    }
                }
            }
            x11::X11LiveInput::RawButton {
                button,
                pressed,
                x,
                y,
                state,
                ..
            } => {
                let (px, py) = match (x, y) {
                    (Some(px), Some(py)) => {
                        let point = (
                            px.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16,
                            py.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16,
                        );
                        self.x11_pointer = point;
                        point
                    }
                    _ => self.x11_pointer,
                };
                self.dispatch_x11_input(x11::X11LiveInput::Button {
                    button,
                    time: 0,
                    x: px,
                    y: py,
                    state,
                    pressed,
                });
            }
            x11::X11LiveInput::Motion { x, y, state, .. } => {
                self.x11_pointer = (x, y);
                let modifiers = x11::x11_modifier_mask(state);
                self.engine.mouse_move(x as f64, y as f64, 0, modifiers);
            }
            x11::X11LiveInput::RawMotion { x, y, state, .. } => {
                if let (Some(px), Some(py)) = (x, y) {
                    let point = (
                        px.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16,
                        py.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16,
                    );
                    self.x11_pointer = point;
                    let modifiers = x11::x11_modifier_mask(state);
                    self.engine.mouse_move(point.0 as f64, point.1 as f64, 0, modifiers);
                }
            }
            x11::X11LiveInput::TouchBegin {
                slot, x, y, ..
            } => {
                let (px, py) = match (x, y) {
                    (Some(px), Some(py)) => (px, py),
                    _ => (self.x11_pointer.0 as f64, self.x11_pointer.1 as f64),
                };
                self.engine
                    .touch_begin(slot as u64, px, py, InputModifiers::NONE);
            }
            x11::X11LiveInput::TouchUpdate { slot, x, y, .. } => {
                let (px, py) = match (x, y) {
                    (Some(px), Some(py)) => (px, py),
                    _ => (self.x11_pointer.0 as f64, self.x11_pointer.1 as f64),
                };
                self.engine
                    .touch_update(slot as u64, px, py, InputModifiers::NONE);
            }
            x11::X11LiveInput::TouchEnd { slot, .. } => {
                self.engine.touch_end(slot as u64);
            }
            x11::X11LiveInput::Wheel {
                x, y, dx, dy, state, ..
            } => {
                let (px, py) = match (x, y) {
                    (Some(px), Some(py)) => (px, py),
                    _ => (self.x11_pointer.0 as f64, self.x11_pointer.1 as f64),
                };
                let modifiers = x11::x11_modifier_mask(state);
                // XI2 scroll valuators are in lines; Qt expects 120ths.
                self.engine
                    .wheel(px, py, dx * 120.0, dy * 120.0, modifiers);
            }
            x11::X11LiveInput::Focus { .. } => {}
        }
    }

    /// Live X11 connection diagnostics snapshot for `status_json`.
    pub fn x11_status_json(&self) -> serde_json::Value {
        let backend = self.x11.borrow();
        serde_json::json!({
            "connected": backend.connected,
            "display": backend.display,
            "name": backend.name,
            "reconnect_count": backend.reconnect_count,
            "windows": backend.windows.len(),
            "screens": backend.screens.iter().map(|screen| serde_json::json!({
                "name": screen.name,
                "x": screen.x,
                "y": screen.y,
                "width": screen.width,
                "height": screen.height,
                "refresh_mhz": screen.refresh_mhz,
                "primary": screen.primary,
            })).collect::<Vec<_>>(),
            "active_window": backend.active_window,
            "current_workspace": backend.current_workspace,
            "workspace_count": backend.workspace_count,
            "extension_status": backend.extension_status,
            "root_properties": backend.root_properties,
            "error": backend.error,
        })
    }

    /// Headless X11 backend state (inspect windows, panels, workspace, atoms).
    pub fn x11_backend(&self) -> std::cell::Ref<'_, x11::X11HeadlessBackend> {
        self.x11.borrow()
    }

    /// Mutable access to the headless X11 backend for deterministic tests and
    /// host integrations (inject windows/events, mark connected, etc.).
    pub fn x11_backend_mut(&self) -> std::cell::RefMut<'_, x11::X11HeadlessBackend> {
        self.x11.borrow_mut()
    }

    /// Snapshot of the headless X11 action log.
    pub fn x11_actions(&self) -> Vec<x11::X11HeadlessAction> {
        self.x11.borrow().actions.clone()
    }

    /// Drain the headless X11 action log.
    pub fn x11_take_actions(&self) -> Vec<x11::X11HeadlessAction> {
        self.x11.borrow_mut().take_actions()
    }

    /// Snapshot of protocol actions emitted by QML runtime hooks since the
    /// last drain.
    pub fn wayland_actions(&self) -> Vec<WaylandProtocolAction> {
        self.shared.borrow().wayland_protocol.actions.clone()
    }

    /// Drain protocol actions emitted by QML runtime hooks.
    pub fn wayland_take_actions(&mut self) -> Vec<WaylandProtocolAction> {
        self.shared.borrow_mut().wayland_protocol.take_actions()
    }

    /// Alias used by host integrations.
    pub fn protocol_actions(&self) -> Vec<WaylandProtocolAction> {
        self.wayland_actions()
    }

    /// Alias used by host integrations.
    pub fn take_protocol_actions(&mut self) -> Vec<WaylandProtocolAction> {
        self.wayland_take_actions()
    }

    /// Emit release actions for every active runtime Wayland protocol object
    /// (locks, inhibitors, monitors, captures, effects, corners, shortcuts).
    pub fn release_wayland_protocol_resources(&mut self) {
        let ids = self.engine.object_ids();
        let mut lock_active = false;
        let mut idle_objects = Vec::new();
        let mut shortcut_objects = Vec::new();
        let mut monitor_objects = Vec::new();
        let mut corner_objects = Vec::new();
        let mut effect_objects = Vec::new();
        let mut shortcut_widgets = Vec::new();
        for id in &ids {
            let id = *id;
            match self.engine.type_name(id) {
                Some("WlSessionLock") => {
                    if bool_prop(&self.engine, id, "locked") {
                        lock_active = true;
                    }
                }
                Some("IdleInhibitor") => {
                    if bool_prop(&self.engine, id, "inhibiting") {
                        idle_objects.push(id);
                    }
                }
                Some("ShortcutInhibitor") => {
                    if bool_prop(&self.engine, id, "active") {
                        shortcut_objects.push(id);
                    }
                }
                Some("IdleMonitor") => monitor_objects.push(id),
                Some("ScreenCorner") => corner_objects.push(id),
                Some("BackgroundEffect") => effect_objects.push(id),
                Some("GlobalShortcut") => {
                    if !text_prop(&self.engine, id, "name").is_empty() {
                        shortcut_widgets.push(id);
                    }
                }
                Some("ScreencopyView") => {
                    if bool_prop(&self.engine, id, "__kani_frame_valid") {
                        let object = id.0;
                        self.shared.borrow_mut().wayland_protocol.push(
                            WaylandProtocolAction::ScreencopyStop { object },
                        );
                    }
                }
                _ => {}
            }
        }
        let mut backend = self.shared.borrow_mut();
        let proto = &mut backend.wayland_protocol;
        let active_captures: Vec<u64> = proto
            .last_screencopy
            .iter()
            .filter_map(|(object, active)| active.then_some(*object))
            .collect();
        for object in active_captures {
            proto.last_screencopy.insert(object, false);
            proto.push(WaylandProtocolAction::ScreencopyStop { object });
        }
        if lock_active || proto.locked || proto.last_lock_action == Some(true) {
            proto.locked = false;
            proto.secure = false;
            proto.last_lock_action = Some(false);
            proto.push(WaylandProtocolAction::SessionUnlock);
        }
        for id in idle_objects {
            proto.push(WaylandProtocolAction::IdleInhibit {
                object: id.0,
                surface: None,
                active: false,
                reason: None,
            });
        }
        for id in shortcut_objects {
            proto.push(WaylandProtocolAction::ShortcutInhibit {
                object: id.0,
                surface: None,
                active: false,
            });
        }
        for id in monitor_objects {
            if proto.last_monitors.contains_key(&id.0) || self.engine.type_name(id) == Some("IdleMonitor") {
                proto.push(WaylandProtocolAction::IdleMonitorDestroy {
                    object: id.0,
                });
            }
        }
        for id in corner_objects {
            if let Some((corner, size, radius, _)) = proto.last_corner_actions.remove(&id.0) {
                proto.push(WaylandProtocolAction::ScreenCorner {
                    object: id.0,
                    corner,
                    size,
                    radius,
                    active: false,
                });
            }
        }
        for id in effect_objects {
            if proto.last_effects.remove(&id.0).is_some() {
                proto.push(WaylandProtocolAction::BackgroundEffectDestroyed {
                    object: id.0,
                });
            }
        }
        for id in shortcut_widgets {
            if let Some((name, _, _, _)) = proto.last_global_shortcuts.remove(&id.0) {
                proto.push(WaylandProtocolAction::GlobalShortcutUnbind {
                    object: id.0,
                    name,
                });
            }
        }
        drop(backend);
        self.engine.flush();
    }

    /// Snapshot of the runtime's protocol backend state.
    pub fn wayland_protocol_state(&self) -> crate::state::WaylandProtocolBackend {
        self.shared.borrow().wayland_protocol.clone()
    }

    /// Apply a protocol event to QML properties and signals.
    pub fn apply_wayland_protocol_event(&mut self, event: WaylandProtocolEvent) {
        match event {
            WaylandProtocolEvent::Clipboard {
                selection,
                text,
                mime_types,
                history,
            } => self.apply_clipboard_event(selection, text, mime_types, history),
            WaylandProtocolEvent::ClipboardCleared { selection } => {
                self.apply_clipboard_event(selection, String::new(), Vec::new(), Vec::new());
            }
            WaylandProtocolEvent::ClipboardHistory { entries } => {
                self.apply_clipboard_history_event(&entries);
            }
            WaylandProtocolEvent::TextInput {
                enabled,
                preedit,
                commit,
                delete,
                surrounding_text,
            } => {
                self.apply_text_input_event(enabled, preedit, commit, delete, surrounding_text);
            }
            WaylandProtocolEvent::InputMethod {
                active,
                unavailable,
                preedit,
            } => {
                {
                    let mut shared = self.shared.borrow_mut();
                    let proto = &mut shared.wayland_protocol;
                    proto.input_method_active = active;
                    proto.input_method_unavailable = unavailable;
                    if let Some(preedit) = preedit {
                        proto.text_input_preedit = Some(preedit);
                    } else if !active {
                        proto.text_input_preedit = None;
                    }
                }
                if let Some(QmlValue::Object(qs)) = self.engine.global_value("Quickshell") {
                    let _ = set_if_changed(&mut self.engine, qs, "__kaniInputMethodActive", QmlValue::Bool(active));
                    let _ = set_if_changed(&mut self.engine, qs, "__kaniInputMethodUnavailable", QmlValue::Bool(unavailable));
                }
            }
            WaylandProtocolEvent::SessionLock {
                locked,
                secure,
                phase,
                serial,
            } => {
                self.apply_session_lock_event(locked, secure, phase, serial);
            }
            WaylandProtocolEvent::SessionLockSurface {
                object,
                width,
                height,
                configured,
                visible,
            } => {
                self.apply_session_lock_surface_event(object, width, height, configured, visible);
            }
            WaylandProtocolEvent::ScreencopyFrame {
                object,
                width,
                height,
                has_content,
                stopped,
            } => self.apply_screencopy_frame_event(object, width, height, has_content, stopped),
            WaylandProtocolEvent::IdleMonitor { object, idle } => {
                self.apply_idle_monitor_event(object, idle);
            }
            WaylandProtocolEvent::IdleInhibitor { object, active } => {
                self.apply_bool_object_event(object, "IdleInhibitor", "inhibiting", active);
                if active {
                    if !self.shared.borrow().wayland_protocol.active_idle_inhibitors.contains(&object) {
                        self.shared.borrow_mut().wayland_protocol.active_idle_inhibitors.push(object);
                    }
                } else {
                    self.shared.borrow_mut().wayland_protocol.active_idle_inhibitors.retain(|id| *id != object);
                }
            }
            WaylandProtocolEvent::ShortcutInhibitor { object, active } => {
                self.apply_shortcut_inhibitor_event(object, active);
            }
            WaylandProtocolEvent::BackgroundEffect { object, active } => {
                self.apply_background_effect_event(object, active);
            }
            WaylandProtocolEvent::GlobalShortcut {
                object,
                name,
                pressed,
                phase,
            } => self.apply_global_shortcut_event(object, &name, pressed, &phase),
            WaylandProtocolEvent::Toplevel {
                object,
                title,
                app_id,
                activated,
                visible,
            } => self.apply_toplevel_event(object, &title, &app_id, activated, visible),
        }
    }

    fn apply_clipboard_event(
        &mut self,
        selection: ClipboardSelection,
        text: String,
        mime_types: Vec<String>,
        history: Vec<String>,
    ) {
        self.shared.borrow_mut().wayland_protocol.syncing = true;
        if let Some(QmlValue::Object(clipboard)) = self.engine.global_value("Clipboard") {
            match selection {
                ClipboardSelection::Clipboard => {
                    if text.is_empty() {
                        let _ = self.engine.invoke(clipboard, "clear", Vec::new());
                    } else {
                        let _ = self.engine.invoke(
                            clipboard,
                            "copy",
                            vec![QmlValue::String(text.clone())],
                        );
                    }
                }
                ClipboardSelection::Primary => {
                    if text.is_empty() {
                        let _ = self.engine.invoke(clipboard, "clearSelection", Vec::new());
                    } else {
                        let _ = self.engine.invoke(
                            clipboard,
                            "select",
                            vec![QmlValue::String(text.clone())],
                        );
                    }
                }
            }
            if !mime_types.is_empty() {
                let values = mime_types
                    .iter()
                    .map(|mime| QmlValue::String(mime.clone()))
                    .collect();
                let _ = set_if_changed(&mut self.engine, clipboard, "mimeTypes", QmlValue::Array(values));
            }
        } else {
            self.shared.borrow_mut().clipboard = text.clone();
            if let Some(QmlValue::Object(qs)) = self.engine.global_value("Quickshell") {
                let _ = set_if_changed(
                    &mut self.engine,
                    qs,
                    "clipboardText",
                    QmlValue::String(text.clone()),
                );
            }
        }
        if !history.is_empty() {
            self.apply_clipboard_history_event(&history);
        }
        self.shared.borrow_mut().wayland_protocol.syncing = false;
    }

    fn apply_clipboard_history_event(&mut self, entries: &[String]) {
        let Some(QmlValue::Object(history)) = self.engine.global_value("ClipboardHistory") else {
            return;
        };
        let was_syncing = self.shared.borrow().wayland_protocol.syncing;
        self.shared.borrow_mut().wayland_protocol.syncing = true;
        let _ = self.engine.invoke(history, "clear", Vec::new());
        for text in entries.iter().rev() {
            if !text.is_empty() {
                let _ = self.engine.invoke(
                    history,
                    "add",
                    vec![QmlValue::String(text.clone())],
                );
            }
        }
        if let Some(QmlValue::Object(clipboard)) = self.engine.global_value("Clipboard") {
            let _ = self.engine.get_property(clipboard, "text");
        }
        self.shared.borrow_mut().wayland_protocol.syncing = was_syncing;
    }

    fn apply_text_input_event(
        &mut self,
        enabled: bool,
        preedit: Option<String>,
        commit: Option<String>,
        delete: Option<(u32, u32)>,
        surrounding_text: Option<String>,
    ) {
        {
            let mut shared = self.shared.borrow_mut();
            let proto = &mut shared.wayland_protocol;
            proto.syncing = true;
            proto.text_input_enabled = enabled;
            if let Some(preedit) = preedit.clone() {
                if preedit.is_empty() {
                    proto.text_input_preedit = None;
                } else {
                    proto.text_input_preedit = Some(preedit.clone());
                }
            }
            if let Some(commit) = &commit {
                proto.text_input_committed.push(commit.clone());
            }
        }
        let focused = self.engine.object_ids().into_iter().find(|id| {
            self.engine.type_name(*id) == Some("TextInput")
                && (bool_prop(&self.engine, *id, "activeFocus")
                    || bool_prop(&self.engine, *id, "focus"))
        });
        if let Some(id) = focused {
            let mut text = text_prop(&self.engine, id, "text");
            if let Some((before, after)) = delete {
                let cursor = get_f64_prop(&self.engine, id, "cursorPosition")
                    .unwrap_or(text.len() as f64)
                    .max(0.0) as usize;
                let cursor = cursor.min(text.len());
                let start = cursor.saturating_sub(before as usize);
                let end = (cursor + after as usize).min(text.len());
                if text.is_char_boundary(start) && text.is_char_boundary(end) {
                    text.replace_range(start..end, "");
                }
            }
            if let Some(commit) = commit.as_deref() {
                text.push_str(commit);
            }
            if !text.is_empty() || commit.is_some() || delete.is_some() {
                let _ = set_if_changed(&mut self.engine, id, "text", QmlValue::String(text.clone()));
                let _ = set_if_changed(
                    &mut self.engine,
                    id,
                    "cursorPosition",
                    QmlValue::Number(text.len() as f64),
                );
                let _ = self.engine.emit_signal(id, "textChanged", Vec::new());
            }
            if let Some(preedit) = preedit {
                let _ = set_if_changed(
                    &mut self.engine,
                    id,
                    "preeditText",
                    QmlValue::String(preedit.clone()),
                );
                let _ = set_if_changed(
                    &mut self.engine,
                    id,
                    "displayText",
                    QmlValue::String(format!("{}{}", text, preedit)),
                );
            } else if enabled {
                let _ = set_if_changed(&mut self.engine, id, "preeditText", QmlValue::String(String::new()));
            }
            if let Some(surrounding) = surrounding_text {
                let _ = set_if_changed(
                    &mut self.engine,
                    id,
                    "surroundingText",
                    QmlValue::String(surrounding),
                );
            }
        }
        self.shared.borrow_mut().wayland_protocol.syncing = false;
    }

    fn apply_session_lock_event(
        &mut self,
        locked: bool,
        secure: bool,
        phase: String,
        serial: Option<u32>,
    ) {
        {
            let mut shared = self.shared.borrow_mut();
            let proto = &mut shared.wayland_protocol;
            proto.syncing = true;
            proto.locked = locked;
            proto.secure = secure;
            proto.lock_phase = phase;
            proto.lock_serial = serial;
            proto.last_lock_action = Some(locked);
        }
        let ids: Vec<ObjectId> = self
            .engine
            .object_ids()
            .into_iter()
            .filter(|id| self.engine.type_name(*id) == Some("WlSessionLock"))
            .collect();
        for id in ids {
            let _ = set_if_changed(&mut self.engine, id, "locked", QmlValue::Bool(locked));
            let _ = set_if_changed(&mut self.engine, id, "secure", QmlValue::Bool(secure));
            let _ = self.engine.emit_signal(id, "lockStateChanged", Vec::new());
            let _ = self.engine.emit_signal(id, "secureStateChanged", Vec::new());
        }
        self.shared.borrow_mut().wayland_protocol.syncing = false;
    }

    fn apply_session_lock_surface_event(
        &mut self,
        object: u64,
        width: u32,
        height: u32,
        configured: bool,
        visible: bool,
    ) {
        let ids: Vec<ObjectId> = self
            .engine
            .object_ids()
            .into_iter()
            .filter(|id| {
                self.engine.type_name(*id) == Some("WlSessionLockSurface")
                    && (object == 0 || id.0 == object)
            })
            .collect();
        let was_syncing = self.shared.borrow().wayland_protocol.syncing;
        self.shared.borrow_mut().wayland_protocol.syncing = true;
        for id in ids {
            if width > 0 {
                let _ = set_if_changed(&mut self.engine, id, "width", QmlValue::Number(width as f64));
            }
            if height > 0 {
                let _ = set_if_changed(&mut self.engine, id, "height", QmlValue::Number(height as f64));
            }
            let _ = set_if_changed(&mut self.engine, id, "visible", QmlValue::Bool(visible));
            let _ = set_if_changed(&mut self.engine, id, "__kani_configured", QmlValue::Bool(configured));
            let _ = self.engine.emit_signal(id, "widthChanged", Vec::new());
            let _ = self.engine.emit_signal(id, "heightChanged", Vec::new());
            let _ = self.engine.emit_signal(id, "visibleChanged", Vec::new());
        }
        self.shared.borrow_mut().wayland_protocol.syncing = was_syncing;
    }

    fn apply_screencopy_frame_event(
        &mut self,
        object: u64,
        width: u32,
        height: u32,
        has_content: bool,
        stopped: bool,
    ) {
        let ids: Vec<ObjectId> = self
            .engine
            .object_ids()
            .into_iter()
            .filter(|id| {
                self.engine.type_name(*id) == Some("ScreencopyView")
                    && (object == 0 || id.0 == object)
            })
            .collect();
        let was_syncing = self.shared.borrow().wayland_protocol.syncing;
        self.shared.borrow_mut().wayland_protocol.syncing = true;
        for id in ids {
            if stopped {
                let _ = set_if_changed(&mut self.engine, id, "__kani_frame_valid", QmlValue::Bool(false));
                let _ = set_if_changed(&mut self.engine, id, "hasContent", QmlValue::Bool(false));
                let _ = set_if_changed(
                    &mut self.engine,
                    id,
                    "sourceSize",
                    size_map_runtime(0.0, 0.0),
                );
                let _ = self.engine.emit_signal(id, "hasContentChanged", Vec::new());
                let _ = self.engine.emit_signal(id, "sourceSizeChanged", Vec::new());
                let _ = self.engine.emit_signal(id, "stopped", Vec::new());
                continue;
            }
            let _ = set_if_changed(&mut self.engine, id, "__kani_frame_valid", QmlValue::Bool(true));
            let _ = set_if_changed(
                &mut self.engine,
                id,
                "__kani_frame_width",
                QmlValue::Number(width as f64),
            );
            let _ = set_if_changed(
                &mut self.engine,
                id,
                "__kani_frame_height",
                QmlValue::Number(height as f64),
            );
            let _ = set_if_changed(
                &mut self.engine,
                id,
                "__kani_frame_has_content",
                QmlValue::Bool(has_content),
            );
            let (mut w, mut h) = (width as f64, height as f64);
            if let Some((cw, ch)) = read_size_runtime(&self.engine, id, "constraintSize") {
                if cw > 0.0 && ch > 0.0 && w > 0.0 && h > 0.0 {
                    let scale = (cw / w).min(ch / h).min(1.0);
                    w = (w * scale).round();
                    h = (h * scale).round();
                }
            }
            let _ = set_if_changed(&mut self.engine, id, "sourceSize", size_map_runtime(w, h));
            let changed = set_if_changed(
                &mut self.engine,
                id,
                "hasContent",
                QmlValue::Bool(has_content && w > 0.0 && h > 0.0),
            );
            if changed {
                let _ = self.engine.emit_signal(id, "hasContentChanged", Vec::new());
            }
            let _ = self.engine.emit_signal(id, "sourceSizeChanged", Vec::new());
            let _ = self.engine.emit_signal(id, "onFrameCaptured", Vec::new());
        }
        self.shared.borrow_mut().wayland_protocol.syncing = was_syncing;
    }

    fn apply_idle_monitor_event(&mut self, object: u64, idle: bool) {
        let ids: Vec<ObjectId> = self
            .engine
            .object_ids()
            .into_iter()
            .filter(|id| {
                self.engine.type_name(*id) == Some("IdleMonitor")
                    && (object == 0 || id.0 == object)
            })
            .collect();
        let was_syncing = self.shared.borrow().wayland_protocol.syncing;
        self.shared.borrow_mut().wayland_protocol.syncing = true;
        for id in ids {
            let _ = set_if_changed(
                &mut self.engine,
                id,
                "__kani_forced_idle",
                QmlValue::Bool(idle),
            );
            let changed = set_if_changed(&mut self.engine, id, "isIdle", QmlValue::Bool(idle));
            if changed {
                let _ = self.engine.emit_signal(id, "isIdleChanged", Vec::new());
            }
        }
        self.shared.borrow_mut().wayland_protocol.syncing = was_syncing;
    }

    fn apply_bool_object_event(&mut self, object: u64, type_name: &str, prop: &str, value: bool) {
        let ids: Vec<ObjectId> = self
            .engine
            .object_ids()
            .into_iter()
            .filter(|id| {
                self.engine.type_name(*id) == Some(type_name) && (object == 0 || id.0 == object)
            })
            .collect();
        let was_syncing = self.shared.borrow().wayland_protocol.syncing;
        self.shared.borrow_mut().wayland_protocol.syncing = true;
        for id in ids {
            let force_prop = if type_name == "IdleInhibitor" {
                Some("__kani_forced_inhibiting")
            } else {
                None
            };
            if let Some(force_prop) = force_prop {
                let _ = set_if_changed(&mut self.engine, id, force_prop, QmlValue::Bool(value));
            }
            let _ = set_if_changed(&mut self.engine, id, prop, QmlValue::Bool(value));
        }
        self.shared.borrow_mut().wayland_protocol.syncing = was_syncing;
    }

    fn apply_shortcut_inhibitor_event(&mut self, object: u64, active: bool) {
        let ids: Vec<ObjectId> = self
            .engine
            .object_ids()
            .into_iter()
            .filter(|id| {
                self.engine.type_name(*id) == Some("ShortcutInhibitor")
                    && (object == 0 || id.0 == object)
            })
            .collect();
        let was_syncing = self.shared.borrow().wayland_protocol.syncing;
        self.shared.borrow_mut().wayland_protocol.syncing = true;
        for id in ids {
            let _ = set_if_changed(
                &mut self.engine,
                id,
                "__kani_forced_active",
                QmlValue::Bool(active),
            );
            let previous = bool_prop(&self.engine, id, "active");
            let changed = set_if_changed(&mut self.engine, id, "active", QmlValue::Bool(active));
            if changed {
                let _ = self.engine.emit_signal(id, "activeChanged", Vec::new());
                if previous && !active {
                    let _ = self.engine.emit_signal(id, "cancelled", Vec::new());
                }
            }
        }
        self.shared.borrow_mut().wayland_protocol.syncing = was_syncing;
    }

    fn apply_background_effect_event(&mut self, object: u64, active: bool) {
        let ids: Vec<ObjectId> = self
            .engine
            .object_ids()
            .into_iter()
            .filter(|id| {
                self.engine.type_name(*id) == Some("BackgroundEffect")
                    && (object == 0 || id.0 == object)
            })
            .collect();
        let was_syncing = self.shared.borrow().wayland_protocol.syncing;
        self.shared.borrow_mut().wayland_protocol.syncing = true;
        for id in ids {
            let _ = set_if_changed(&mut self.engine, id, "active", QmlValue::Bool(active));
            let _ = set_if_changed(&mut self.engine, id, "enabled", QmlValue::Bool(active));
            let _ = self.engine.emit_signal(id, "activeChanged", Vec::new());
            let _ = self.engine.emit_signal(id, "enabledChanged", Vec::new());
            let _ = self.engine.emit_signal(id, "blurRegionChanged", Vec::new());
        }
        self.shared.borrow_mut().wayland_protocol.syncing = was_syncing;
    }

    fn apply_global_shortcut_event(&mut self, object: u64, name: &str, pressed: bool, phase: &str) {
        let ids: Vec<ObjectId> = self
            .engine
            .object_ids()
            .into_iter()
            .filter(|id| {
                if self.engine.type_name(*id) != Some("GlobalShortcut") {
                    return false;
                }
                if object != 0 && id.0 == object {
                    return true;
                }
                !name.is_empty()
                    && text_prop(&self.engine, *id, "name") == name
            })
            .collect();
        let was_syncing = self.shared.borrow().wayland_protocol.syncing;
        self.shared.borrow_mut().wayland_protocol.syncing = true;
        for id in ids {
            let previous = bool_prop(&self.engine, id, "pressed");
            let changed = set_if_changed(&mut self.engine, id, "pressed", QmlValue::Bool(pressed));
            if changed || previous != pressed {
                if pressed {
                    let _ = self.engine.emit_signal_now(id, "pressed", Vec::new());
                } else {
                    let _ = self.engine.emit_signal_now(id, "released", Vec::new());
                }
                let _ = self.engine.emit_signal(id, "pressedChanged", Vec::new());
            }
            let _ = phase;
            let name = text_prop(&self.engine, id, "name");
            let mut shared = self.shared.borrow_mut();
            if let Some(info) = shared.wayland_protocol.last_global_shortcuts.get_mut(&id.0) {
                info.3 = pressed;
                let _ = name;
            }
        }
        self.shared.borrow_mut().wayland_protocol.syncing = was_syncing;
    }

    fn apply_toplevel_event(
        &mut self,
        object: u64,
        title: &str,
        app_id: &str,
        activated: bool,
        visible: bool,
    ) {
        let ids: Vec<ObjectId> = self
            .engine
            .object_ids()
            .into_iter()
            .filter(|id| {
                if self.engine.type_name(*id) != Some("Toplevel") {
                    return false;
                }
                if object != 0 && id.0 == object {
                    return true;
                }
                (text_prop(&self.engine, *id, "title") == title) && !title.is_empty()
                    || (!app_id.is_empty() && text_prop(&self.engine, *id, "appId") == app_id)
            })
            .collect();
        let was_syncing = self.shared.borrow().wayland_protocol.syncing;
        self.shared.borrow_mut().wayland_protocol.syncing = true;
        for id in ids {
            let _ = set_if_changed(&mut self.engine, id, "title", QmlValue::String(title.to_string()));
            let _ = set_if_changed(&mut self.engine, id, "appId", QmlValue::String(app_id.to_string()));
            let _ = set_if_changed(&mut self.engine, id, "activated", QmlValue::Bool(activated));
            let was_visible = bool_prop(&self.engine, id, "visible");
            let _ = set_if_changed(&mut self.engine, id, "visible", QmlValue::Bool(visible));
            let _ = self.engine.emit_signal(id, "activatedChanged", Vec::new());
            if was_visible && !visible {
                let _ = self.engine.emit_signal(id, "closed", Vec::new());
            }
        }
        self.shared.borrow_mut().wayland_protocol.syncing = was_syncing;
    }

    /// Commands passed to `Quickshell.execDetached`, in call order.
    pub fn exec_log(&self) -> Vec<Vec<String>> {
        self.shared.borrow().exec_log.clone()
    }

    /// Commands requested by `Process` (both dry-run and allowed real).
    pub fn process_log(&self) -> Vec<Vec<String>> {
        self.shared.borrow().process_log.clone()
    }

    pub fn clipboard_text(&self) -> String {
        self.shared.borrow().clipboard.clone()
    }

    pub fn set_clipboard_text(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.shared.borrow_mut().clipboard = text.clone();
        let _ = self
            .engine
            .set_property(self.quickshell, "clipboardText", QmlValue::String(text));
    }

    /// Drain live service events from the background worker and apply them to
    /// the QML model objects immediately.
    pub fn poll_services(&mut self) {
        services::poll_service_events(&mut self.engine, &self.shared);
    }

    /// Inject a service event directly (testing/custom backends).
    pub fn inject_service_event(&mut self, event: kani_shell::services::ServiceEvent) {
        self.shared.borrow_mut().services.push_event(event);
        services::poll_service_events(&mut self.engine, &self.shared);
    }

    /// Errors observed by live service backends since the last call.
    pub fn take_service_errors(&self) -> Vec<String> {
        std::mem::take(&mut self.shared.borrow_mut().services.errors)
    }

    /// Snapshot the deterministic dialog backend queues.
    pub fn dialog_backend(&self) -> DialogBackend {
        let state = self.shared.borrow();
        DialogBackend {
            auto_accept: state.dialogs.auto_accept,
            files: state.dialogs.files.iter().cloned().collect(),
            folders: state.dialogs.folders.iter().cloned().collect(),
            colors: state.dialogs.colors.iter().cloned().collect(),
            fonts: state.dialogs.fonts.iter().cloned().collect(),
            message_buttons: state.dialogs.message_buttons.iter().copied().collect(),
        }
    }

    /// Replace the deterministic dialog backend for subsequent opens.
    pub fn set_dialog_backend(&mut self, backend: DialogBackend) {
        self.shared.borrow_mut().dialogs.set_backend(&backend);
    }

    pub fn queue_file_dialog_result(&mut self, files: Vec<String>) {
        self.shared.borrow_mut().dialogs.push_files(files);
    }

    pub fn queue_folder_dialog_result(&mut self, folder: impl Into<String>) {
        self.shared.borrow_mut().dialogs.push_folder(folder.into());
    }

    pub fn queue_color_dialog_result(&mut self, color: impl Into<String>) {
        self.shared.borrow_mut().dialogs.push_color(color.into());
    }

    pub fn queue_font_dialog_result(&mut self, font: DialogFontSelection) {
        self.shared.borrow_mut().dialogs.push_font(font);
    }

    pub fn queue_message_dialog_button(&mut self, button: i32) {
        self.shared.borrow_mut().dialogs.push_message_button(button);
    }

    pub fn manifest(&self) -> RuntimeManifest {
        quickshell::build_manifest(&self.engine)
    }

    pub fn kabuto_minimum(&self) -> Vec<ManifestWindow> {
        self.manifest().kabuto_minimum()
    }

    /// Bytes of a font loaded through a QML `FontLoader`, looked up by its
    /// resolved source path or family name. Returns `None` when no FontLoader
    /// loaded a matching local font.
    pub fn font_bytes(&self, name_or_path: &str) -> Option<Vec<u8>> {
        let state = self.shared.borrow();
        state
            .fonts
            .iter()
            .find(|(path, font)| {
                path.as_str() == name_or_path || font.name == name_or_path || font.source == name_or_path
            })
            .map(|(_, font)| font.bytes.clone())
    }

    /// Names of fonts loaded through QML `FontLoader` objects so far.
    pub fn loaded_font_names(&self) -> Vec<String> {
        let state = self.shared.borrow();
        let mut names: Vec<String> = state.fonts.values().map(|font| font.name.clone()).collect();
        names.sort();
        names.dedup();
        names
    }

    /// Raw font bytes loaded through QML `FontLoader` objects keyed by their
    /// resolved source path, for propagation into renderer `FontStore`s.
    pub fn loaded_fonts(&self) -> Vec<(String, Vec<u8>)> {
        let state = self.shared.borrow();
        state
            .fonts
            .iter()
            .map(|(key, font)| (key.clone(), font.bytes.clone()))
            .collect()
    }

    /// Set the shell root directory used for relative imports/assets.
    pub fn set_shell_root(&mut self, dir: impl AsRef<Path>) {
        self.engine.set_shell_root(dir);
    }

    // ------------------------------------------------------------------
    // Quickshell reload lifecycle
    // ------------------------------------------------------------------

    /// Whether reload completion is driven by an embedding host.
    pub fn managed_reload(&self) -> bool {
        self.shared.borrow().managed_reload
    }

    /// Toggle host-managed reload completion.
    pub fn set_managed_reload(&mut self, managed: bool) {
        self.shared.borrow_mut().managed_reload = managed;
        let _ = self
            .engine
            .set_property(self.quickshell, "__reloadManaged", QmlValue::Bool(managed));
    }

    /// Programmatic reload request (`Quickshell.reload()` or host API).
    /// In host-managed mode this only queues the request; standalone headless
    /// runtimes complete it immediately for backwards-compatible tests.
    pub fn request_reload(&mut self) {
        let managed = self.shared.borrow().managed_reload;
        {
            let mut state = self.shared.borrow_mut();
            state.reload_request_count += 1;
            state.reload_pending = true;
        }
        let count = self.shared.borrow().reload_request_count;
        let _ = self
            .engine
            .set_property(self.quickshell, "__reloadRequested", QmlValue::Bool(true));
        let _ = self
            .engine
            .set_property(self.quickshell, "__reloadCount", QmlValue::Number(count as f64));
        if !managed {
            self.notify_reload_completed();
        }
    }

    /// Whether a host-managed reload request is waiting to be consumed.
    pub fn reload_requested(&self) -> bool {
        self.shared.borrow().reload_pending
    }

    /// Consume a pending reload request.
    pub fn take_reload_request(&mut self) -> bool {
        let pending = {
            let mut state = self.shared.borrow_mut();
            let pending = state.reload_pending;
            state.reload_pending = false;
            pending
        };
        if pending {
            let _ = self
                .engine
                .set_property(self.quickshell, "__reloadRequested", QmlValue::Bool(false));
        }
        pending
    }

    /// Emit `Quickshell.reloadCompleted` after a successful host reload.
    pub fn notify_reload_completed(&mut self) {
        let completed = {
            let mut state = self.shared.borrow_mut();
            state.reload_pending = false;
            state.reload_completed_count += 1;
            state.last_reload_error.clear();
            state.reload_completed_count
        };
        let _ = self
            .engine
            .set_property(self.quickshell, "__reloadRequested", QmlValue::Bool(false));
        let _ = self.engine.set_property(
            self.quickshell,
            "__reloadCompletedCount",
            QmlValue::Number(completed as f64),
        );
        let _ = self
            .engine
            .set_property(self.quickshell, "__lastReloadError", QmlValue::String(String::new()));
        let _ = self.engine.emit_signal(self.quickshell, "reloadCompleted", Vec::new());
    }

    /// Emit `Quickshell.reloadFailed` while keeping the previous root.
    pub fn notify_reload_failed(&mut self, message: impl Into<String>) {
        let message = message.into();
        let failed = {
            let mut state = self.shared.borrow_mut();
            state.reload_pending = false;
            state.reload_failed_count += 1;
            state.last_reload_error = message.clone();
            state.reload_failed_count
        };
        let _ = self
            .engine
            .set_property(self.quickshell, "__reloadRequested", QmlValue::Bool(false));
        let _ = self.engine.set_property(
            self.quickshell,
            "__reloadFailedCount",
            QmlValue::Number(failed as f64),
        );
        let _ = self.engine.set_property(
            self.quickshell,
            "__lastReloadError",
            QmlValue::String(message.clone()),
        );
        let _ = self
            .engine
            .emit_signal(self.quickshell, "reloadFailed", vec![QmlValue::String(message)]);
    }

    /// Inhibit the reload popup for subsequent reloads.
    pub fn inhibit_reload_popup(&mut self) {
        self.shared.borrow_mut().inhibit_reload_popup = true;
        let _ = self.engine.set_property(
            self.quickshell,
            "__reloadPopupInhibited",
            QmlValue::Bool(true),
        );
    }

    /// Whether the reload popup has been inhibited.
    pub fn reload_popup_inhibited(&self) -> bool {
        self.shared.borrow().inhibit_reload_popup
    }

    /// Configured `watchFiles` value and whether the shell set it explicitly.
    pub fn watch_files_setting(&self) -> (bool, bool) {
        let value = self
            .engine
            .get_property(self.quickshell, "watchFiles")
            .ok()
            .map(|v| v.is_truthy())
            .unwrap_or_else(|| self.shared.borrow().watch_files);
        let explicit = self.shared.borrow().watch_files_explicit;
        (value, explicit)
    }

    /// Effective watcher enablement: explicit setting wins, otherwise the
    /// historical live-shell default (enabled) is preserved.
    pub fn watch_files_enabled(&self) -> bool {
        let (value, explicit) = self.watch_files_setting();
        !explicit || value
    }

    /// Inspect an injected FileView virtual file (after reload/writes).
    pub fn file_contents(&self, path: &str) -> Option<String> {
        self.shared
            .borrow()
            .files
            .get(path)
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // Engine drop detaches every handler/subscription even if an external
        // registry handle outlives this runtime. Detaching the server handle
        // leaves a shared listener alive across reloads; the server closes and
        // unlinks its socket when its last handle is dropped.
        self.ipc_server.take();
        let mut registry = ipc::lock_registry(&self.ipc);
        registry.clear();
    }
}

fn bool_prop(engine: &Engine, object: ObjectId, name: &str) -> bool {
    engine
        .get_property(object, name)
        .ok()
        .map(|value| value.is_truthy())
        .unwrap_or(false)
}

fn text_prop(engine: &Engine, object: ObjectId, name: &str) -> String {
    engine
        .get_property(object, name)
        .ok()
        .map(|value| value.to_js_string())
        .unwrap_or_default()
}

fn get_f64_prop(engine: &Engine, object: ObjectId, name: &str) -> Option<f64> {
    engine.get_property(object, name).ok().and_then(|v| v.as_f64())
}

fn size_map_runtime(width: f64, height: f64) -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert("width".into(), QmlValue::Number(width));
    map.insert("height".into(), QmlValue::Number(height));
    map.insert("w".into(), QmlValue::Number(width));
    map.insert("h".into(), QmlValue::Number(height));
    QmlValue::Map(map)
}

fn read_size_runtime(engine: &Engine, object: ObjectId, prop: &str) -> Option<(f64, f64)> {
    match engine.get_property(object, prop).ok()? {
        QmlValue::Map(map) => Some((
            map.get("width").and_then(QmlValue::as_f64).unwrap_or(0.0),
            map.get("height").and_then(QmlValue::as_f64).unwrap_or(0.0),
        )),
        QmlValue::Object(id) => Some((
            engine.get_property(id, "width").ok().and_then(|v| v.as_f64()).unwrap_or(0.0),
            engine.get_property(id, "height").ok().and_then(|v| v.as_f64()).unwrap_or(0.0),
        )),
        _ => None,
    }
}

fn set_if_changed(engine: &mut Engine, object: ObjectId, name: &str, value: QmlValue) -> bool {
    if engine.object(object).is_none() {
        return false;
    }
    if let Ok(existing) = engine.get_property(object, name) {
        if existing == value {
            return false;
        }
    }
    engine.set_property(object, name, value).map(|_| true).unwrap_or(false)
}

/// Resident set size of this process in KiB from `/proc/self/status`.
pub fn process_rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                let rest = line.strip_prefix("VmRSS:")?;
                rest.split_whitespace().next()?.parse::<u64>().ok()
            })
        })
        .unwrap_or(0)
}
