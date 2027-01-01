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
    Diagnostic, Engine, EngineConfig, InputModifiers, KeyEvent as InputKeyEvent, LoadError, ObjectId,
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
    parse_screens, ClipboardSelection, RuntimeConfig, Screen, WaylandProtocolAction,
    WaylandProtocolBackend, WaylandProtocolEvent,
};
pub use x11::{
    X11HeadlessAction, X11HeadlessBackend, X11HeadlessPanel, X11HeadlessScreen, X11HeadlessWindow,
};
pub use qt_dialogs::{DialogBackend, DialogFontSelection};

use state::{RuntimeState, SharedState};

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
    x11: Rc<RefCell<x11::X11HeadlessBackend>>,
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
            x11: installed.x11,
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
        let root = self.engine.load_str(source)?;
        self.root = Some(root);
        Ok(root)
    }

    pub fn load_file(&mut self, path: impl AsRef<Path>) -> Result<ObjectId, LoadError> {
        let root = self.engine.load_file(path)?;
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

    fn finish_reload(&mut self, root: ObjectId) {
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
                    result
                        .map(|subscription| {
                            serde_json::json!({
                                "subscription": subscription,
                                "target": target,
                                "signal": signal,
                                "oneshot": oneshot,
                            })
                        })
                        .map_err(|error| error.to_string())
                }
                ipc::IpcSocketOp::Status => Ok(self.status_json()),
                ipc::IpcSocketOp::Frames { action, arg } => {
                    Ok(self.frames_action_json(&action, &arg))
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
        })
    }

    fn frames_json(&self) -> serde_json::Value {
        serde_json::json!({
            "enabled": self.frame_meter_enabled,
            "count": self.frame_meter_count,
            "ticks": self.ticks,
            "last_ms": self.frame_meter_last_ms,
            "total_ms": self.frame_meter_total_ms,
            "average_ms": if self.frame_meter_count > 0 {
                self.frame_meter_total_ms / self.frame_meter_count as f64
            } else { 0.0 },
        })
    }

    fn frames_action_json(&mut self, action: &str, arg: &str) -> serde_json::Value {
        match action {
            "start" | "start-presentation" => {
                self.frame_meter_enabled = true;
                self.frame_meter_started_ms = self.ticks.saturating_mul(16);
                self.frame_meter_count = 0;
                self.frame_meter_last_ms = 0.0;
                self.frame_meter_total_ms = 0.0;
            }
            "reset" => {
                self.frame_meter_count = 0;
                self.frame_meter_last_ms = 0.0;
                self.frame_meter_total_ms = 0.0;
            }
            "stop" => {
                self.frame_meter_enabled = false;
            }
            "stats" | "" => {}
            _ => {}
        }
        serde_json::json!({
            "action": if action.is_empty() { "stats" } else { action },
            "arg": arg,
            "frames": self.frames_json(),
            "status": self.status_json(),
        })
    }

    /// Flush pending bindings and sync newly created/updated `IpcHandler`s
    /// into the registry.
    pub fn ipc_sync(&mut self) {
        self.engine.flush();
    }

    pub(crate) fn note_frame_tick(&mut self, dt_ms: f64) {
        self.ticks = self.ticks.saturating_add(1);
        if self.frame_meter_enabled {
            self.frame_meter_count = self.frame_meter_count.saturating_add(1);
            self.frame_meter_last_ms = dt_ms.max(0.0);
            self.frame_meter_total_ms += dt_ms.max(0.0);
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
