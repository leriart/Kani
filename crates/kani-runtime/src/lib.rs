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
pub mod io;
pub mod ipc;
pub mod qt;
pub mod quickshell;
mod services;
pub mod state;
pub mod types;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

pub use kani_shell::window::{
    Anchors, KeyboardInteractivity, Layer, Margins, WindowSpec,
};
pub use qml_runtime::{Diagnostic, Engine, EngineConfig, LoadError, ObjectId, QmlCacheConfig, QmlValue};
pub use quickshell::{
    ManifestWindow, RuntimeManifest, WindowKind, build_manifest,
};
pub use ipc::{
    IpcError, IpcFunctionSpec, IpcHandlerInfo, IpcParam, IpcPropertySpec, IpcRegistry,
    IpcSignalEvent, IpcSignalSpec, IpcStats, IpcType,
};
pub use state::{parse_screens, RuntimeConfig, Screen};

use state::{RuntimeState, SharedState};

/// A configured headless QML/Quickshell runtime.
pub struct Runtime {
    engine: Engine,
    shared: SharedState,
    quickshell: ObjectId,
    hyprland: ObjectId,
    service_singletons: BTreeMap<&'static str, ObjectId>,
    ipc: Arc<Mutex<IpcRegistry>>,
    root: Option<ObjectId>,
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
        advanced::install_advanced_types(&mut engine);

        quickshell::register_variants_hooks(&mut engine, shared.clone());
        io::register_io_hooks(&mut engine, shared.clone());
        services::register_service_factories(&mut engine);

        let (quickshell, hyprland) =
            quickshell::install_quickshell_singleton(&mut engine, shared.clone());
        let service_singletons =
            services::install_service_singletons(&mut engine, shared.clone());

        let ipc = Arc::new(Mutex::new(IpcRegistry::new()));
        let ipc_pending = Rc::new(RefCell::new(HashSet::new()));
        ipc::install_ipc_hooks(&mut engine, ipc.clone(), ipc_pending.clone());
        advanced::register_advanced_hooks(&mut engine, shared.clone());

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
            root: None,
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
    pub fn reload_str(&mut self, source: &str) -> Result<ObjectId, LoadError> {
        self.begin_reload();
        let root = self.engine.load_str(source)?;
        self.root = Some(root);
        Ok(root)
    }

    /// File counterpart of [`Runtime::reload_str`].
    pub fn reload_file(&mut self, path: impl AsRef<Path>) -> Result<ObjectId, LoadError> {
        self.begin_reload();
        let root = self.engine.load_file(path)?;
        self.root = Some(root);
        Ok(root)
    }

    fn begin_reload(&mut self) {
        {
            let mut registry = ipc::lock_registry(&self.ipc);
            registry.next_generation();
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

    /// Shared handle to the thread-safe IPC registry (for a future socket
    /// transport / CLI server thread).
    pub fn ipc_handle(&self) -> Arc<Mutex<IpcRegistry>> {
        self.ipc.clone()
    }

    /// Flush pending bindings and sync newly created/updated `IpcHandler`s
    /// into the registry.
    pub fn ipc_sync(&mut self) {
        self.engine.flush();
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
        self.shared.borrow_mut().screens = screens;
        let value = self.shared.borrow().screens_qml();
        let _ = self.engine.set_property(self.quickshell, "screens", value);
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
        // registry handle outlives this runtime.
        let mut registry = ipc::lock_registry(&self.ipc);
        registry.clear();
    }
}
