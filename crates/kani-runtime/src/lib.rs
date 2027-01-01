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
pub use qml_runtime::{Diagnostic, Engine, EngineConfig, LoadError, ObjectId, QmlCacheConfig, QmlValue};
pub use serde_json;
pub use quickshell::{
    ManifestWindow, RuntimeManifest, WindowKind, build_manifest,
};
pub use ipc::{
    IpcError, IpcFunctionSpec, IpcHandlerInfo, IpcParam, IpcPropertySpec, IpcRegistry,
    IpcServer, IpcSignalEvent, IpcSignalSpec, IpcSocketOp, IpcSocketRequest, IpcStats, IpcType,
    IPC_CAPABILITIES, IPC_PROTOCOL, IPC_PROTOCOL_VERSION,
};
pub use state::{parse_screens, RuntimeConfig, Screen};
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
        kani_shell::register_engine_types(&mut engine);
        types::register_qtquick_types(&mut engine);
        types::register_qtquick_native_hooks(&mut engine);
        types::register_qtquick_metric_hooks(&mut engine, shared.clone());
        quickshell::install_quickshell_types(&mut engine);
        io::install_io_types(&mut engine);
        services::install_service_types(&mut engine);
        qt::install_qt_singleton(&mut engine);
        qt_controls::install_controls(&mut engine);
        qt_dialogs::install_dialogs(&mut engine, shared.clone());
        qt_effects::install_effect_types(&mut engine);
        qt_multimedia::install_multimedia(&mut engine);
        qt_kirigami::install_kirigami(&mut engine);
        advanced::install_advanced_types(&mut engine);
        x11::install_x11_types(&mut engine);
        parity::install_parity_types(&mut engine);
        quickshell_advanced::install_quickshell_advanced_types(&mut engine);
        qsmenu::install_qsmenu_types(&mut engine);
        widgets::install_widget_types(&mut engine);
        greetd::install_greetd_types(&mut engine);
        platform::install_platform_types(&mut engine);

        quickshell::register_variants_hooks(&mut engine, shared.clone());
        io::register_io_hooks(&mut engine, shared.clone());
        services::register_service_factories(&mut engine);
        x11::register_x11_hooks(&mut engine, x11_backend.clone());

        let (quickshell, hyprland) =
            quickshell::install_quickshell_singleton(&mut engine, shared.clone());
        let service_singletons =
            services::install_service_singletons(&mut engine, shared.clone());
        services::register_service_runtime_hooks(&mut engine, shared.clone());

        let ipc = Arc::new(Mutex::new(IpcRegistry::new()));
        let ipc_pending = Rc::new(RefCell::new(HashSet::new()));
        ipc::install_ipc_hooks(&mut engine, ipc.clone(), ipc_pending.clone());
        advanced::register_advanced_hooks(&mut engine, shared.clone());
        parity::register_parity_hooks(&mut engine, shared.clone());
        qsmenu::install_desktop_bridge(&mut engine, &shared);
        qsmenu::register_qsmenu_hooks(&mut engine, shared.clone());
        quickshell_advanced::register_quickshell_advanced_hooks(&mut engine, shared.clone());
        platform::register_platform_hooks(&mut engine, shared.clone());
        widgets::register_widget_hooks(&mut engine, shared.clone());
        greetd::register_greetd_hooks(&mut engine, shared.clone());

        // Object destruction must clean every engine-keyed map so repeated
        // create/destroy/reload cycles return to their baseline size.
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

        Self {
            engine,
            shared,
            quickshell,
            hyprland,
            service_singletons,
            ipc,
            ipc_server: None,
            root: None,
            ticks: 0,
            frame_meter_enabled: false,
            frame_meter_started_ms: 0,
            frame_meter_count: 0,
            frame_meter_last_ms: 0.0,
            frame_meter_total_ms: 0.0,
            x11: x11_backend,
        }
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn engine_mut(&mut self) -> &mut Engine {
        &mut self.engine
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
