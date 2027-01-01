// SPDX-License-Identifier: AGPL-3.0-only
//! `KaniApp` and `ShellBuilder`: the library-mode shell host API.
//!
//! The app drives the complete lifecycle (Created → Loaded → Running →
//! Reloading → Stopped/Failed), compiles/loads the root QML document, ticks
//! the deterministic runtime, reconciles multi-window plans, renders optional
//! per-window frames and handles watcher-driven or manual reload generations.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use kani_engine::{serde_json, JsonlFrameLog, QmlDocument};
use kani_render::{ReclaimMode, RenderError, RenderStats, Renderer, Scene};
use kani_session::{ScreenInfo, Session, SessionError, SessionPlan, SessionStats};
use kani_shell::io::{IpcError, IpcHandler, IpcRegistry};
use kani_shell::register_engine_types;
use qml_runtime::{LoadError, TypeRegistry};

use crate::assets::{AssetProvider, AssetRegistry, FontProvider, ImageProvider};
use crate::diagnostics::{
    parse_engine_diagnostic, DiagnosticSource, LogLevel, LogRecord, SdkDiagnostic,
};
use crate::hooks::{
    AppDirs, DefaultPlanProvider, EventCallback, FrameCallback, IpcHook, KaniSdkAdapter,
    LogSink, NativeService, PlanContext, RunMode, SceneContext, SceneProvider, ServiceContext,
    TypeHook, WindowPlanProvider, DiagnosticHook,
};
use crate::host::{snapshot_from_record, FrameEvent, FrameInfo, FrameSummary, WaylandHost, WindowSnapshot};
use crate::reload::{
    collect_shell_files, is_shader_path, Clock, PollingFileWatcher, ReloadReason,
    ReloadStateHook, SystemClock, WatchSource,
};
use crate::shader::{ShaderHotReloadHook, ShaderRegistry};

const MAX_DIAGNOSTICS: usize = 1024;
const MAX_EVENTS: usize = 4096;

/// Explicit lifecycle state of a [`KaniApp`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LifecycleState {
    Created,
    Loaded,
    Running,
    Reloading,
    Stopped,
    Failed,
}

impl LifecycleState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Loaded => "loaded",
            Self::Running => "running",
            Self::Reloading => "reloading",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
        }
    }
}

/// Events emitted by the app in order of occurrence.
#[derive(Debug, Clone, PartialEq)]
pub enum KaniEvent {
    Lifecycle {
        from: LifecycleState,
        to: LifecycleState,
    },
    Loaded {
        generation: u64,
        diagnostics: Vec<SdkDiagnostic>,
    },
    Started {
        generation: u64,
        mode: RunMode,
    },
    ReloadStarted {
        generation: u64,
        reason: ReloadReason,
        paths: Vec<PathBuf>,
    },
    Reloaded {
        generation: u64,
        diagnostics: Vec<SdkDiagnostic>,
    },
    ReloadFailed {
        generation: u64,
        diagnostics: Vec<SdkDiagnostic>,
    },
    ShaderReloaded {
        name: String,
    },
    ShaderFailed {
        path: Option<PathBuf>,
        message: String,
    },
    Diagnostic(SdkDiagnostic),
    WindowPlanApplied {
        generation: u64,
        windows: Vec<WindowSnapshot>,
    },
    Stopped {
        ticks: u64,
    },
    Failed {
        error: String,
        diagnostics: Vec<SdkDiagnostic>,
    },
}

/// Policy deciding when `run()` / `step()` stop automatically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShutdownPolicy {
    #[default]
    Manual,
    AfterTicks(u64),
    AfterSimTimeMs(u64),
}

/// Report returned by `step()` and `pump()`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StepReport {
    pub tick: u64,
    pub sim_time_ms: f64,
    pub generation: u64,
    pub frames: Vec<FrameSummary>,
    pub reloaded: bool,
    pub gpu_stats: Option<RenderStats>,
}

/// Errors produced by the SDK.
#[derive(Debug, Clone)]
pub enum SdkError {
    Load(LoadError),
    Session(SessionError),
    Render(RenderError),
    Ipc(IpcError),
    Shader(String),
    Service(String),
    Host(String),
    Asset(String),
    NoWaylandDisplay,
    Reload(String),
    State(String),
}

impl std::fmt::Display for SdkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load(err) => write!(f, "QML load error: {err}"),
            Self::Session(err) => write!(f, "session error: {err}"),
            Self::Render(err) => write!(f, "render error: {err}"),
            Self::Ipc(err) => write!(f, "IPC error: {err}"),
            Self::Shader(msg) => write!(f, "shader error: {msg}"),
            Self::Service(msg) => write!(f, "service error: {msg}"),
            Self::Host(msg) => write!(f, "host error: {msg}"),
            Self::Asset(msg) => write!(f, "asset error: {msg}"),
            Self::NoWaylandDisplay => {
                f.write_str("Wayland mode requested without a configured display")
            }
            Self::Reload(msg) => write!(f, "reload failed: {msg}"),
            Self::State(msg) => write!(f, "invalid lifecycle state: {msg}"),
        }
    }
}

impl std::error::Error for SdkError {}

impl From<LoadError> for SdkError {
    fn from(value: LoadError) -> Self {
        Self::Load(value)
    }
}

impl From<SessionError> for SdkError {
    fn from(value: SessionError) -> Self {
        Self::Session(value)
    }
}

impl From<RenderError> for SdkError {
    fn from(value: RenderError) -> Self {
        Self::Render(value)
    }
}

impl From<IpcError> for SdkError {
    fn from(value: IpcError) -> Self {
        Self::Ipc(value)
    }
}

enum ShaderInit {
    Source(String, String),
    File(String, PathBuf),
}

/// Builder for [`KaniApp`].
pub struct ShellBuilder {
    shell_root: PathBuf,
    config_name: String,
    app_id: String,
    shell_id: String,
    data_dir: Option<PathBuf>,
    state_dir: Option<PathBuf>,
    cache_dir: Option<PathBuf>,
    mode: RunMode,
    headless_size: (u32, u32),
    screens: Vec<ScreenInfo>,
    env: BTreeMap<String, String>,
    pragmas: BTreeMap<String, String>,
    type_hooks: Vec<TypeHook>,
    services: Vec<Box<dyn NativeService>>,
    ipc_handlers: Vec<IpcHandler>,
    ipc_hooks: Vec<IpcHook>,
    scene_provider: Option<Box<dyn SceneProvider>>,
    plan_provider: Option<Box<dyn WindowPlanProvider>>,
    watcher: Option<Box<dyn WatchSource>>,
    watch_interval_ms: u64,
    watch_paths: Vec<PathBuf>,
    watch_tree: bool,
    clock: Option<Arc<dyn Clock>>,
    state_hook: Option<Box<dyn ReloadStateHook>>,
    event_callback: Option<EventCallback>,
    log_sink: Option<LogSink>,
    diagnostic_hook: Option<DiagnosticHook>,
    frame_callback: Option<FrameCallback>,
    frame_log_path: Option<PathBuf>,
    shutdown_policy: ShutdownPolicy,
    frame_interval: Duration,
    gpu_preview_size: Option<(u32, u32)>,
    image_providers: Vec<Box<dyn ImageProvider>>,
    font_providers: Vec<Box<dyn FontProvider>>,
    asset_providers: Vec<Box<dyn AssetProvider>>,
    shader_entries: Vec<ShaderInit>,
    shader_hook: Option<Box<dyn ShaderHotReloadHook>>,
    adapter: Option<Box<dyn KaniSdkAdapter>>,
    wayland_display: Option<String>,
}

impl Default for ShellBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl ShellBuilder {
    pub fn new() -> Self {
        Self {
            shell_root: PathBuf::from("."),
            config_name: String::from("shell.qml"),
            app_id: String::from("kani.sdk"),
            shell_id: String::from("kani-sdk"),
            data_dir: None,
            state_dir: None,
            cache_dir: None,
            mode: RunMode::Headless,
            headless_size: (320, 180),
            screens: Vec::new(),
            env: BTreeMap::new(),
            pragmas: BTreeMap::new(),
            type_hooks: Vec::new(),
            services: Vec::new(),
            ipc_handlers: Vec::new(),
            ipc_hooks: Vec::new(),
            scene_provider: None,
            plan_provider: None,
            watcher: None,
            watch_interval_ms: 100,
            watch_paths: Vec::new(),
            watch_tree: true,
            clock: None,
            state_hook: None,
            event_callback: None,
            log_sink: None,
            diagnostic_hook: None,
            frame_callback: None,
            frame_log_path: None,
            shutdown_policy: ShutdownPolicy::Manual,
            frame_interval: Duration::from_millis(16),
            gpu_preview_size: None,
            image_providers: Vec::new(),
            font_providers: Vec::new(),
            asset_providers: Vec::new(),
            shader_entries: Vec::new(),
            shader_hook: None,
            adapter: None,
            wayland_display: None,
        }
    }

    pub fn with_shell_root(mut self, path: impl Into<PathBuf>) -> Self {
        self.shell_root = path.into();
        self
    }

    /// Convenience for embedding a shell rooted at a specific QML file;
    /// `config_name` is updated to the file name.
    pub fn with_root_file(mut self, path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
            self.config_name = name.to_string();
        }
        self.shell_root = path;
        self
    }

    pub fn with_config_name(mut self, name: impl Into<String>) -> Self {
        self.config_name = name.into();
        self
    }

    pub fn with_app_id(mut self, id: impl Into<String>) -> Self {
        self.app_id = id.into();
        self
    }

    pub fn with_shell_id(mut self, id: impl Into<String>) -> Self {
        self.shell_id = id.into();
        self
    }

    pub fn with_data_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.data_dir = Some(path.into());
        self
    }

    pub fn with_state_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.state_dir = Some(path.into());
        self
    }

    pub fn with_cache_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.cache_dir = Some(path.into());
        self
    }

    pub fn with_mode(mut self, mode: RunMode) -> Self {
        self.mode = mode;
        self
    }

    pub fn with_headless_size(mut self, width: u32, height: u32) -> Self {
        self.headless_size = (width.max(1), height.max(1));
        self
    }

    pub fn with_screen(mut self, screen: ScreenInfo) -> Self {
        self.screens.push(screen);
        self
    }

    pub fn with_screens(mut self, screens: impl IntoIterator<Item = ScreenInfo>) -> Self {
        self.screens.extend(screens);
        self
    }

    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }

    pub fn with_envs(mut self, env: BTreeMap<String, String>) -> Self {
        self.env.extend(env);
        self
    }

    pub fn with_pragma(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.pragmas.insert(key.into(), value.into());
        self
    }

    pub fn with_pragmas(mut self, pragmas: BTreeMap<String, String>) -> Self {
        self.pragmas.extend(pragmas);
        self
    }

    pub fn with_type_hook<F>(mut self, hook: F) -> Self
    where
        F: Fn(&mut TypeRegistry) + Send + Sync + 'static,
    {
        self.type_hooks.push(Box::new(hook));
        self
    }

    pub fn with_service<S>(mut self, service: S) -> Self
    where
        S: NativeService + 'static,
    {
        self.services.push(Box::new(service));
        self
    }

    pub fn with_ipc_handler(mut self, handler: IpcHandler) -> Self {
        self.ipc_handlers.push(handler);
        self
    }

    pub fn with_ipc_hook<F>(mut self, hook: F) -> Self
    where
        F: Fn(&mut IpcRegistry) + Send + 'static,
    {
        self.ipc_hooks.push(Box::new(hook));
        self
    }

    pub fn with_scene_provider(mut self, provider: Box<dyn SceneProvider>) -> Self {
        self.scene_provider = Some(provider);
        self
    }

    pub fn with_scene_hook<F>(mut self, hook: F) -> Self
    where
        F: FnMut(&mut SceneContext<'_>) -> Option<Scene> + Send + 'static,
    {
        self.scene_provider = Some(Box::new(hook));
        self
    }

    pub fn with_plan_provider(mut self, provider: Box<dyn WindowPlanProvider>) -> Self {
        self.plan_provider = Some(provider);
        self
    }

    pub fn with_plan_hook<F>(mut self, hook: F) -> Self
    where
        F: FnMut(&PlanContext<'_>) -> SessionPlan + Send + 'static,
    {
        self.plan_provider = Some(Box::new(hook));
        self
    }

    pub fn with_watcher<W>(mut self, watcher: W) -> Self
    where
        W: WatchSource + 'static,
    {
        self.watcher = Some(Box::new(watcher));
        self
    }

    pub fn with_watch_interval_ms(mut self, interval_ms: u64) -> Self {
        self.watch_interval_ms = interval_ms;
        self
    }

    pub fn with_watch_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.watch_paths.push(path.into());
        self
    }

    pub fn with_watch_paths(mut self, paths: impl IntoIterator<Item = PathBuf>) -> Self {
        self.watch_paths.extend(paths);
        self
    }

    pub fn with_watch_tree(mut self, enabled: bool) -> Self {
        self.watch_tree = enabled;
        self
    }

    pub fn with_clock<C>(mut self, clock: C) -> Self
    where
        C: Clock + 'static,
    {
        self.clock = Some(Arc::new(clock));
        self
    }

    pub fn with_shared_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = Some(clock);
        self
    }

    pub fn with_state_hook(mut self, hook: Box<dyn ReloadStateHook>) -> Self {
        self.state_hook = Some(hook);
        self
    }

    pub fn with_event_callback<F>(mut self, callback: F) -> Self
    where
        F: Fn(&KaniEvent) + Send + Sync + 'static,
    {
        self.event_callback = Some(Arc::new(callback));
        self
    }

    pub fn with_log_sink<F>(mut self, sink: F) -> Self
    where
        F: Fn(&LogRecord) + Send + Sync + 'static,
    {
        self.log_sink = Some(Arc::new(sink));
        self
    }

    pub fn with_diagnostic_hook<F>(mut self, hook: F) -> Self
    where
        F: Fn(&SdkDiagnostic) + Send + Sync + 'static,
    {
        self.diagnostic_hook = Some(Arc::new(hook));
        self
    }

    pub fn with_frame_callback<F>(mut self, callback: F) -> Self
    where
        F: for<'a> Fn(&FrameEvent<'a>) + Send + Sync + 'static,
    {
        self.frame_callback = Some(Arc::new(callback));
        self
    }

    /// Enable per-frame JSONL logging to `path` (truncated when the app starts;
    /// the file stays open and accumulates across reload generations).
    pub fn with_frame_log(mut self, path: impl Into<PathBuf>) -> Self {
        self.frame_log_path = Some(path.into());
        self
    }

    pub fn with_shutdown_policy(mut self, policy: ShutdownPolicy) -> Self {
        self.shutdown_policy = policy;
        self
    }

    pub fn with_frame_interval(mut self, interval: Duration) -> Self {
        self.frame_interval = interval;
        self
    }

    /// Enable offscreen GPU rendering of every frame. When no wgpu adapter is
    /// available the SDK emits a warning diagnostic and continues headless.
    pub fn with_gpu_preview(mut self, width: u32, height: u32) -> Self {
        self.gpu_preview_size = Some((width.max(1), height.max(1)));
        self
    }

    pub fn with_image_provider<P>(mut self, provider: P) -> Self
    where
        P: ImageProvider + 'static,
    {
        self.image_providers.push(Box::new(provider));
        self
    }

    pub fn with_font_provider<P>(mut self, provider: P) -> Self
    where
        P: FontProvider + 'static,
    {
        self.font_providers.push(Box::new(provider));
        self
    }

    pub fn with_asset_provider<P>(mut self, provider: P) -> Self
    where
        P: AssetProvider + 'static,
    {
        self.asset_providers.push(Box::new(provider));
        self
    }

    pub fn with_shader_source(
        mut self,
        name: impl Into<String>,
        source: impl Into<String>,
    ) -> Self {
        self.shader_entries
            .push(ShaderInit::Source(name.into(), source.into()));
        self
    }

    pub fn with_shader_file(mut self, name: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        self.shader_entries
            .push(ShaderInit::File(name.into(), path.into()));
        self
    }

    pub fn with_shader_hook<F>(mut self, hook: F) -> Self
    where
        F: FnMut(&mut ShaderRegistry, &[PathBuf]) -> Result<(), String> + Send + 'static,
    {
        self.shader_hook = Some(Box::new(hook));
        self
    }

    pub fn with_adapter<A>(mut self, adapter: A) -> Self
    where
        A: KaniSdkAdapter + 'static,
    {
        self.adapter = Some(Box::new(adapter));
        self
    }

    /// Override the Wayland display name check used in Wayland mode. An empty
    /// string forces the "no display" failure path (useful for tests).
    pub fn with_wayland_display(mut self, display: impl Into<String>) -> Self {
        self.wayland_display = Some(display.into());
        self
    }

    /// Build the application; all resources are opened lazily by `load` and
    /// `start`.
    pub fn build(self) -> KaniApp {
        let ShellBuilder {
            shell_root,
            config_name,
            app_id,
            shell_id,
            data_dir,
            state_dir,
            cache_dir,
            mode,
            headless_size,
            screens,
            env,
            pragmas: builder_pragmas,
            type_hooks,
            services,
            ipc_handlers,
            ipc_hooks,
            scene_provider,
            plan_provider,
            watcher,
            watch_interval_ms,
            watch_paths,
            watch_tree,
            clock,
            state_hook,
            event_callback,
            log_sink,
            diagnostic_hook,
            frame_callback,
            frame_log_path,
            shutdown_policy,
            frame_interval,
            gpu_preview_size,
            image_providers,
            font_providers,
            asset_providers,
            shader_entries,
            shader_hook,
            adapter,
            wayland_display,
        } = self;

        let dir_base = if shell_root_is_file(&shell_root) {
            shell_root
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."))
        } else {
            shell_root.clone()
        };
        let dirs = AppDirs {
            shell_root: dir_base.clone(),
            data_dir: data_dir.unwrap_or_else(|| dir_base.join(".kani/data")),
            state_dir: state_dir.unwrap_or_else(|| dir_base.join(".kani/state")),
            cache_dir: cache_dir.unwrap_or_else(|| dir_base.join(".kani/cache")),
        };

        let mut initial_diagnostics = Vec::new();
        let mut ipc = IpcRegistry::new();
        for handler in ipc_handlers {
            if let Err(err) = ipc.register(handler) {
                initial_diagnostics.push(SdkDiagnostic::error(
                    DiagnosticSource::Ipc,
                    err.to_string(),
                ));
            }
        }
        for hook in &ipc_hooks {
            hook(&mut ipc);
        }

        let mut assets = AssetRegistry::new();
        for provider in image_providers {
            assets.register_image_provider(provider);
        }
        for provider in font_providers {
            assets.register_font_provider(provider);
        }
        for provider in asset_providers {
            assets.register_asset_provider(provider);
        }

        let mut shaders = ShaderRegistry::new();
        for init in shader_entries {
            let result = match init {
                ShaderInit::Source(name, source) => shaders.register_source(name, source),
                ShaderInit::File(name, path) => shaders.register_file(name, path),
            };
            if let Err(message) = result {
                initial_diagnostics.push(SdkDiagnostic::error(
                    DiagnosticSource::Shader,
                    message,
                ));
            }
        }

        let watcher: Box<dyn WatchSource> =
            watcher.unwrap_or_else(|| Box::new(PollingFileWatcher::new(watch_interval_ms)));
        let clock: Arc<dyn Clock> = clock.unwrap_or_else(|| Arc::new(SystemClock));
        let plan_provider: Box<dyn WindowPlanProvider> =
            plan_provider.unwrap_or_else(|| Box::new(DefaultPlanProvider));

        KaniApp {
            shell_root,
            config_name,
            app_id,
            shell_id,
            dirs,
            mode,
            headless_size,
            screens,
            env,
            builder_pragmas,
            pragmas: BTreeMap::new(),
            type_hooks,
            services,
            ipc,
            scene_provider,
            plan_provider,
            watcher,
            watch_paths,
            watch_tree,
            clock,
            state_hook,
            event_callback,
            log_sink,
            diagnostic_hook,
            frame_callback,
            frame_log_path,
            frame_log: None,
            frame_log_frames: 0,
            frame_log_total_ms: 0.0,
            shutdown_policy,
            frame_interval,
            gpu_preview_size,
            shader_hook,
            adapter,
            wayland_display,
            assets,
            shaders,
            initial_diagnostics,
            document: None,
            generation: 0,
            state: LifecycleState::Created,
            tick: 0,
            sim_time_ms: 0.0,
            frame_counter: 0,
            shutdown_requested: false,
            shutdown_done: false,
            last_error: None,
            last_reload_error: None,
            persistent_state: BTreeMap::new(),
            events: VecDeque::new(),
            diagnostics: Vec::new(),
            seen_doc_diags: BTreeSet::new(),
            session: None,
            wayland: None,
            gpu_renderer: None,
            gpu_stats: None,
            last_report_frames: 0,
        }
    }
}

fn shell_root_is_file(path: &Path) -> bool {
    path.is_file()
        || path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("qml"))
}

struct DocumentBuild {
    result: Result<QmlDocument, SdkError>,
    diagnostics: Vec<SdkDiagnostic>,
    pragmas: BTreeMap<String, String>,
}

/// Library-mode Kani shell runtime host.
pub struct KaniApp {
    shell_root: PathBuf,
    config_name: String,
    app_id: String,
    shell_id: String,
    dirs: AppDirs,
    mode: RunMode,
    headless_size: (u32, u32),
    screens: Vec<ScreenInfo>,
    env: BTreeMap<String, String>,
    builder_pragmas: BTreeMap<String, String>,
    pragmas: BTreeMap<String, String>,
    type_hooks: Vec<TypeHook>,
    services: Vec<Box<dyn NativeService>>,
    ipc: IpcRegistry,
    scene_provider: Option<Box<dyn SceneProvider>>,
    plan_provider: Box<dyn WindowPlanProvider>,
    watcher: Box<dyn WatchSource>,
    watch_paths: Vec<PathBuf>,
    watch_tree: bool,
    clock: Arc<dyn Clock>,
    state_hook: Option<Box<dyn ReloadStateHook>>,
    event_callback: Option<EventCallback>,
    log_sink: Option<LogSink>,
    diagnostic_hook: Option<DiagnosticHook>,
    frame_callback: Option<FrameCallback>,
    frame_log_path: Option<PathBuf>,
    frame_log: Option<JsonlFrameLog>,
    frame_log_frames: u64,
    frame_log_total_ms: f64,
    shutdown_policy: ShutdownPolicy,
    frame_interval: Duration,
    gpu_preview_size: Option<(u32, u32)>,
    shader_hook: Option<Box<dyn ShaderHotReloadHook>>,
    adapter: Option<Box<dyn KaniSdkAdapter>>,
    wayland_display: Option<String>,
    assets: AssetRegistry,
    shaders: ShaderRegistry,
    initial_diagnostics: Vec<SdkDiagnostic>,
    document: Option<QmlDocument>,
    generation: u64,
    state: LifecycleState,
    tick: u64,
    sim_time_ms: f64,
    frame_counter: u64,
    shutdown_requested: bool,
    shutdown_done: bool,
    last_error: Option<String>,
    last_reload_error: Option<String>,
    persistent_state: BTreeMap<String, String>,
    events: VecDeque<KaniEvent>,
    diagnostics: Vec<SdkDiagnostic>,
    seen_doc_diags: BTreeSet<String>,
    session: Option<Session>,
    wayland: Option<WaylandHost>,
    gpu_renderer: Option<Renderer>,
    gpu_stats: Option<RenderStats>,
    last_report_frames: usize,
}

impl KaniApp {
    pub fn builder() -> ShellBuilder {
        ShellBuilder::new()
    }

    pub fn from_builder(builder: ShellBuilder) -> Self {
        builder.build()
    }

    /// Build an app around a reusable CLI/frontend adapter.
    pub fn from_adapter(mut adapter: impl KaniSdkAdapter + 'static) -> Self {
        let builder = adapter.configure(ShellBuilder::new());
        builder.with_adapter(adapter).build()
    }

    // ------------------------------------------------------------------
    // Accessors
    // ------------------------------------------------------------------

    pub fn state(&self) -> LifecycleState {
        self.state
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn sim_time_ms(&self) -> f64 {
        self.sim_time_ms
    }

    pub fn shell_root(&self) -> &Path {
        &self.shell_root
    }

    pub fn config_name(&self) -> &str {
        &self.config_name
    }

    pub fn app_id(&self) -> &str {
        &self.app_id
    }

    pub fn shell_id(&self) -> &str {
        &self.shell_id
    }

    pub fn dirs(&self) -> &AppDirs {
        &self.dirs
    }

    pub fn mode(&self) -> RunMode {
        self.mode
    }

    pub fn screens(&self) -> &[ScreenInfo] {
        &self.screens
    }

    pub fn env(&self) -> &BTreeMap<String, String> {
        &self.env
    }

    pub fn pragmas(&self) -> &BTreeMap<String, String> {
        &self.pragmas
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn last_reload_error(&self) -> Option<&str> {
        self.last_reload_error.as_deref()
    }

    pub fn root_qml_path(&self) -> PathBuf {
        if shell_root_is_file(&self.shell_root) {
            self.shell_root.clone()
        } else {
            self.shell_root.join(&self.config_name)
        }
    }

    pub fn document(&self) -> Option<&QmlDocument> {
        self.document.as_ref()
    }

    pub fn scene(&self) -> Option<&Scene> {
        self.document.as_ref().map(|document| document.scene())
    }

    pub fn ipc(&self) -> &IpcRegistry {
        &self.ipc
    }

    pub fn ipc_mut(&mut self) -> &mut IpcRegistry {
        &mut self.ipc
    }

    pub fn call_ipc(
        &self,
        target: &str,
        function: &str,
        args: &[String],
    ) -> Result<String, IpcError> {
        self.ipc.call(target, function, args)
    }

    pub fn read_ipc_property(&self, target: &str, property: &str) -> Result<String, IpcError> {
        self.ipc.read_property(target, property)
    }

    pub fn assets(&self) -> &AssetRegistry {
        &self.assets
    }

    pub fn assets_mut(&mut self) -> &mut AssetRegistry {
        &mut self.assets
    }

    pub fn resolve_image(&mut self, uri: &str) -> Option<kani_render::ImageData> {
        self.assets.resolve_image(uri)
    }

    pub fn resolve_font(&mut self, uri: &str) -> Option<Vec<u8>> {
        self.assets.resolve_font(uri)
    }

    pub fn resolve_asset(&mut self, uri: &str) -> Option<Vec<u8>> {
        self.assets.resolve_asset(uri)
    }

    pub fn shaders(&self) -> &ShaderRegistry {
        &self.shaders
    }

    pub fn shaders_mut(&mut self) -> &mut ShaderRegistry {
        &mut self.shaders
    }

    pub fn persistent_state(&self) -> &BTreeMap<String, String> {
        &self.persistent_state
    }

    pub fn persistent_state_mut(&mut self) -> &mut BTreeMap<String, String> {
        &mut self.persistent_state
    }

    pub fn events(&self) -> Vec<KaniEvent> {
        self.events.iter().cloned().collect()
    }

    pub fn take_events(&mut self) -> Vec<KaniEvent> {
        self.events.drain(..).collect()
    }

    pub fn diagnostics(&self) -> &[SdkDiagnostic] {
        &self.diagnostics
    }

    pub fn clear_diagnostics(&mut self) {
        self.diagnostics.clear();
    }

    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    pub fn session_stats(&self) -> Option<SessionStats> {
        self.session.as_ref().map(|session| session.stats().clone())
    }

    pub fn shutdown_policy(&self) -> ShutdownPolicy {
        self.shutdown_policy
    }

    pub fn gpu_stats(&self) -> Option<&RenderStats> {
        self.gpu_stats.as_ref()
    }

    pub fn wayland_connected(&self) -> bool {
        self.wayland.is_some()
    }

    pub fn window_snapshots(&self) -> Vec<WindowSnapshot> {
        if self.session.is_none() && self.wayland.is_none() {
            return Vec::new();
        }
        self.window_snapshots_internal()
    }

    // ------------------------------------------------------------------
    // Lifecycle
    // ------------------------------------------------------------------

    fn set_state(&mut self, next: LifecycleState) {
        if self.state != next {
            let from = self.state;
            self.state = next;
            self.emit(KaniEvent::Lifecycle { from, to: next });
        }
    }

    fn emit(&mut self, event: KaniEvent) {
        if let Some(callback) = self.event_callback.clone() {
            callback(&event);
        }
        if self.events.len() >= MAX_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    fn push_diagnostic(&mut self, mut diag: SdkDiagnostic) {
        if diag.generation == 0 {
            diag.generation = self.generation;
        }
        self.diagnostics.push(diag.clone());
        if self.diagnostics.len() > MAX_DIAGNOSTICS {
            let drop_count = self.diagnostics.len() - MAX_DIAGNOSTICS;
            self.diagnostics.drain(..drop_count);
        }
        if let Some(hook) = self.diagnostic_hook.clone() {
            hook(&diag);
        }
        if let Some(sink) = self.log_sink.clone() {
            let record = LogRecord::new(
                LogLevel::from_severity(diag.severity),
                format!("kani-sdk.{}", diag.source.as_str()),
                diag.message.clone(),
                diag.generation,
            );
            sink(&record);
        }
        self.emit(KaniEvent::Diagnostic(diag));
    }

    fn record_document_diagnostics(&mut self, diagnostics: Vec<SdkDiagnostic>) {
        self.seen_doc_diags.clear();
        for diag in diagnostics {
            self.seen_doc_diags.insert(diag.dedupe_key());
            self.push_diagnostic(diag);
        }
    }

    fn sync_document_diagnostics(&mut self) {
        let generation = self.generation;
        let raw: Vec<String> = match self.document.as_ref() {
            Some(document) => document.diagnostics(),
            None => Vec::new(),
        };
        let mut new_diags = Vec::new();
        for line in raw {
            let diag = parse_engine_diagnostic(&line, generation);
            if self.seen_doc_diags.insert(diag.dedupe_key()) {
                new_diags.push(diag);
            }
        }
        for diag in new_diags {
            self.push_diagnostic(diag);
        }
    }

    fn build_document(&self, generation: u64) -> DocumentBuild {
        let path = self.root_qml_path();
        let mut diagnostics = Vec::new();
        let mut document = QmlDocument::new();
        register_engine_types(document.engine_mut());
        kani_engine::install_sdk_runtime_hooks(
            document.engine_mut(),
            &self.screens,
            &self.env,
        );

        for hook in &self.type_hooks {
            let mut registry = document.engine().types().clone();
            hook(&mut registry);
            let names: Vec<String> = registry.names().map(str::to_string).collect();
            for name in names {
                if let Some(metadata) = registry.get(&name).cloned() {
                    document.engine_mut().register_type(metadata);
                }
            }
        }
        for service in &self.services {
            for metadata in service.types() {
                document.engine_mut().register_type(metadata);
            }
        }

        // File pragmas first, builder pragmas override them.
        let mut pragmas = BTreeMap::new();
        if let Ok(parsed) = qml_syntax::parse_file(&path) {
            for pragma in parsed.pragmas {
                pragmas.insert(
                    pragma.name,
                    pragma.value.unwrap_or_else(|| String::from("true")),
                );
            }
        }
        for (key, value) in &self.builder_pragmas {
            pragmas.insert(key.clone(), value.clone());
        }

        let result = match document.load_file(&path) {
            Ok(_) => {
                for raw in document.diagnostics() {
                    diagnostics.push(parse_engine_diagnostic(&raw, generation));
                }
                Ok(document)
            }
            Err(err) => {
                let mut diag = SdkDiagnostic::error(DiagnosticSource::Qml, err.message())
                    .with_generation(generation)
                    .with_path(path.clone());
                if let Some(line) = err.line() {
                    diag = diag.with_line(line);
                }
                diagnostics.push(diag);
                Err(SdkError::Load(err))
            }
        };
        DocumentBuild {
            result,
            diagnostics,
            pragmas,
        }
    }

    /// Compile and load the root QML document, transitioning to `Loaded`.
    pub fn load(&mut self) -> Result<(), SdkError> {
        match self.state {
            LifecycleState::Loaded | LifecycleState::Running => return Ok(()),
            LifecycleState::Stopped => {
                return Err(SdkError::State(String::from(
                    "cannot load QML after the app stopped",
                )))
            }
            LifecycleState::Created | LifecycleState::Failed | LifecycleState::Reloading => {}
        }

        let initial = std::mem::take(&mut self.initial_diagnostics);
        for diag in initial {
            self.push_diagnostic(diag);
        }

        let generation = 1;
        let build = self.build_document(generation);
        match build.result {
            Ok(document) => {
                self.document = Some(document);
                self.generation = generation;
                self.pragmas = build.pragmas;
                self.last_error = None;
                self.record_document_diagnostics(build.diagnostics.clone());
                self.set_state(LifecycleState::Loaded);
                self.emit(KaniEvent::Loaded {
                    generation,
                    diagnostics: build.diagnostics,
                });
                Ok(())
            }
            Err(err) => {
                self.record_document_diagnostics(build.diagnostics.clone());
                self.last_error = Some(err.to_string());
                self.set_state(LifecycleState::Failed);
                self.emit(KaniEvent::Failed {
                    error: err.to_string(),
                    diagnostics: build.diagnostics,
                });
                Err(err)
            }
        }
    }

    fn compute_plan(&mut self) -> Result<SessionPlan, SdkError> {
        let Some(document) = self.document.as_ref() else {
            return Err(SdkError::State(String::from(
                "no QML document loaded when computing window plan",
            )));
        };
        let context = PlanContext {
            generation: self.generation,
            screens: &self.screens,
            document,
            env: &self.env,
        };
        Ok(self.plan_provider.plan(&context))
    }

    fn resolved_wayland_display(&self) -> Option<String> {
        match &self.wayland_display {
            Some(value) => Some(value.clone()),
            None => std::env::var("WAYLAND_DISPLAY").ok(),
        }
    }

    fn ensure_started(&mut self) -> Result<(), SdkError> {
        match self.state {
            LifecycleState::Created | LifecycleState::Failed => {
                self.load()?;
                self.start()
            }
            LifecycleState::Loaded => self.start(),
            LifecycleState::Running => Ok(()),
            LifecycleState::Reloading => Ok(()),
            LifecycleState::Stopped => Err(SdkError::State(String::from(
                "app has been stopped",
            ))),
        }
    }

    fn fail_start(&mut self, err: SdkError, diagnostics: Vec<SdkDiagnostic>) -> SdkError {
        // Roll back any host/session resources created before start failed so
        // a failed start never leaves mapped surfaces, a Wayland connection or
        // a renderer behind (and can be retried or dropped cleanly).
        if let Some(mut host) = self.wayland.take() {
            let _ = host.shutdown();
        }
        if let Some(mut session) = self.session.take() {
            let _ = session.shutdown();
        }
        self.gpu_renderer = None;
        self.gpu_stats = None;
        for diag in &diagnostics {
            self.push_diagnostic(diag.clone());
        }
        self.last_error = Some(err.to_string());
        self.set_state(LifecycleState::Failed);
        self.emit(KaniEvent::Failed {
            error: err.to_string(),
            diagnostics,
        });
        err
    }

    /// Start the app: reconcile the window plan, attach services, optionally
    /// connect Wayland and transition to `Running`.
    pub fn start(&mut self) -> Result<(), SdkError> {
        match self.state {
            LifecycleState::Running => return Ok(()),
            LifecycleState::Created | LifecycleState::Failed => self.load()?,
            LifecycleState::Loaded => {}
            LifecycleState::Reloading => {
                return Err(SdkError::State(String::from(
                    "cannot start while reloading",
                )))
            }
            LifecycleState::Stopped => {
                return Err(SdkError::State(String::from(
                    "cannot start a stopped app",
                )))
            }
        }
        if self.state != LifecycleState::Loaded {
            return Err(SdkError::State(String::from(
                "load the QML document before starting",
            )));
        }

        let plan = match self.compute_plan() {
            Ok(plan) => plan,
            Err(err) => return Err(self.fail_start(err, Vec::new())),
        };

        let mut session = Session::headless();
        session.set_screens(self.screens.iter().cloned());
        if let Err(err) = session.apply_plan(&plan) {
            let sdk_err = SdkError::Session(err);
            let diag = SdkDiagnostic::error(DiagnosticSource::Session, sdk_err.to_string())
                .with_generation(self.generation);
            return Err(self.fail_start(sdk_err, vec![diag]));
        }
        self.session = Some(session);
        self.register_watches();

        if self.mode == RunMode::Wayland {
            let display = self.resolved_wayland_display();
            let has_display = display
                .as_deref()
                .map(|value| !value.is_empty())
                .unwrap_or(false);
            if !has_display {
                let diag = SdkDiagnostic::error(
                    DiagnosticSource::Host,
                    "Wayland mode requested without a display (WAYLAND_DISPLAY is not set)",
                )
                .with_generation(self.generation);
                return Err(self.fail_start(SdkError::NoWaylandDisplay, vec![diag]));
            }
            match WaylandHost::connect(&self.screens, &plan) {
                Ok(host) => self.wayland = Some(host),
                Err(message) => {
                    let sdk_err = SdkError::Host(message.clone());
                    let diag = SdkDiagnostic::error(DiagnosticSource::Host, message)
                        .with_generation(self.generation);
                    return Err(self.fail_start(sdk_err, vec![diag]));
                }
            }
        }

        if let Err(err) = self.attach_services() {
            let diag = SdkDiagnostic::error(DiagnosticSource::Service, err.to_string())
                .with_generation(self.generation);
            return Err(self.fail_start(err, vec![diag]));
        }

        if let Some(mut adapter) = self.adapter.take() {
            let result = adapter.attach(self);
            self.adapter = Some(adapter);
            if let Err(message) = result {
                let err = SdkError::Service(format!("adapter attach: {message}"));
                let diag = SdkDiagnostic::error(DiagnosticSource::Service, message)
                    .with_generation(self.generation);
                return Err(self.fail_start(err, vec![diag]));
            }
        }

        self.init_gpu_preview();
        if let Some(path) = self.frame_log_path.clone() {
            let path_text = path.to_string_lossy().into_owned();
            match JsonlFrameLog::create(path_text) {
                Ok(log) => {
                    self.frame_log = Some(log);
                    self.frame_log_frames = 0;
                    self.frame_log_total_ms = 0.0;
                }
                Err(error) => {
                    let diag = SdkDiagnostic::warning(DiagnosticSource::Host, error)
                        .with_generation(self.generation);
                    self.push_diagnostic(diag);
                }
            }
        }
        self.last_error = None;
        self.set_state(LifecycleState::Running);
        self.emit(KaniEvent::Started {
            generation: self.generation,
            mode: self.mode,
        });
        let snapshots = self.window_snapshots_internal();
        self.emit(KaniEvent::WindowPlanApplied {
            generation: self.generation,
            windows: snapshots,
        });
        Ok(())
    }

    fn attach_services(&mut self) -> Result<(), SdkError> {
        let mut collected = Vec::new();
        let mut errors = Vec::new();
        for service in &mut self.services {
            let mut local = Vec::new();
            let result = {
                let mut context = ServiceContext {
                    ipc: &mut self.ipc,
                    env: &self.env,
                    pragmas: &self.pragmas,
                    dirs: &self.dirs,
                    screens: &self.screens,
                    generation: self.generation,
                    clock_ms: self.clock.now_ms(),
                    diagnostics: &mut local,
                };
                service.attach(&mut context)
            };
            collected.extend(local);
            if let Err(message) = result {
                errors.push(format!("{}: {message}", service.name()));
            }
        }
        for diag in collected {
            self.push_diagnostic(diag);
        }
        if let Some(first) = errors.first() {
            return Err(SdkError::Service(first.clone()));
        }
        Ok(())
    }

    fn tick_services(&mut self, dt_ms: f64) {
        let mut collected = Vec::new();
        let generation = self.generation;
        let clock_ms = self.clock.now_ms();
        for service in &mut self.services {
            let mut local = Vec::new();
            {
                let mut context = ServiceContext {
                    ipc: &mut self.ipc,
                    env: &self.env,
                    pragmas: &self.pragmas,
                    dirs: &self.dirs,
                    screens: &self.screens,
                    generation,
                    clock_ms,
                    diagnostics: &mut local,
                };
                service.on_tick(&mut context, dt_ms);
            }
            collected.extend(local);
        }
        for diag in collected {
            self.push_diagnostic(diag);
        }
    }

    fn reload_services(&mut self, generation: u64) {
        let mut collected = Vec::new();
        let clock_ms = self.clock.now_ms();
        for service in &mut self.services {
            let mut local = Vec::new();
            {
                let mut context = ServiceContext {
                    ipc: &mut self.ipc,
                    env: &self.env,
                    pragmas: &self.pragmas,
                    dirs: &self.dirs,
                    screens: &self.screens,
                    generation,
                    clock_ms,
                    diagnostics: &mut local,
                };
                service.on_reload(&mut context, generation);
            }
            collected.extend(local);
        }
        for diag in collected {
            self.push_diagnostic(diag);
        }
    }

    fn shutdown_services(&mut self) {
        let mut collected = Vec::new();
        let generation = self.generation;
        let clock_ms = self.clock.now_ms();
        for service in &mut self.services {
            let mut local = Vec::new();
            {
                let mut context = ServiceContext {
                    ipc: &mut self.ipc,
                    env: &self.env,
                    pragmas: &self.pragmas,
                    dirs: &self.dirs,
                    screens: &self.screens,
                    generation,
                    clock_ms,
                    diagnostics: &mut local,
                };
                service.on_shutdown(&mut context);
            }
            collected.extend(local);
        }
        for diag in collected {
            self.push_diagnostic(diag);
        }
    }

    fn init_gpu_preview(&mut self) {
        let Some((width, height)) = self.gpu_preview_size else {
            return;
        };
        match Renderer::new_headless(width, height) {
            Ok(renderer) => self.gpu_renderer = Some(renderer),
            Err(err) => {
                self.gpu_preview_size = None;
                self.gpu_renderer = None;
                let diag = SdkDiagnostic::warning(
                    DiagnosticSource::Render,
                    format!("offscreen GPU preview disabled: {err}"),
                )
                .with_generation(self.generation);
                self.push_diagnostic(diag);
            }
        }
    }

    fn register_watches(&mut self) {
        let root = self.root_qml_path();
        self.watcher.watch(root);
        for path in &self.watch_paths {
            self.watcher.watch(path.clone());
        }
        if self.watch_tree {
            let tree_root = if shell_root_is_file(&self.shell_root) {
                self.shell_root
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."))
            } else {
                self.shell_root.clone()
            };
            for path in collect_shell_files(&tree_root) {
                self.watcher.watch(path);
            }
        }
        for path in self.shaders.paths() {
            self.watcher.watch(path);
        }
    }

    fn window_snapshots_internal(&self) -> Vec<WindowSnapshot> {
        if let Some(wayland) = &self.wayland {
            return wayland.snapshots();
        }
        if let Some(session) = &self.session {
            let has_any = session.windows().next().is_some();
            if has_any {
                return session
                    .windows()
                    .filter(|record| record.visible && record.surface.is_some())
                    .map(|record| snapshot_from_record(record, &self.screens))
                    .collect();
            }
        }
        vec![WindowSnapshot {
            window_id: None,
            surface_id: None,
            key: None,
            namespace: String::from("sdk"),
            visible: true,
            paused: false,
            width: self.headless_size.0.max(1),
            height: self.headless_size.1.max(1),
            scale: 1.0,
        }]
    }

    fn render_frames(&mut self) -> Result<Vec<FrameSummary>, SdkError> {
        let Some(document) = self.document.as_ref() else {
            return Ok(Vec::new());
        };
        let snapshots = self.window_snapshots_internal();
        if snapshots.is_empty() {
            return Ok(Vec::new());
        }
        let generation = self.generation;
        let tick = self.tick;
        let mode = self.mode;
        let mut summaries = Vec::with_capacity(snapshots.len());
        let mut frame_diags = Vec::new();
        let mut gpu_stats: Option<RenderStats> = None;
        let mut frame_records: Vec<serde_json::Value> = Vec::new();

        for snapshot in snapshots {
            let frame_started = std::time::Instant::now();
            let frame_index = self.frame_counter;
            self.frame_counter = self.frame_counter.wrapping_add(1);
            let info = FrameInfo {
                window_id: snapshot.window_id,
                surface_id: snapshot.surface_id,
                key: snapshot.key.clone(),
                width: snapshot.width,
                height: snapshot.height,
                scale: snapshot.scale,
                tick,
                frame_index,
                generation,
            };
            let mut custom_scene: Option<Scene> = None;
            if let Some(provider) = self.scene_provider.as_mut() {
                let mut context = SceneContext {
                    window: &info,
                    document,
                    generation,
                    assets: &mut self.assets,
                    env: &self.env,
                    screens: &self.screens,
                };
                custom_scene = provider.scene_for(&mut context);
            }
            let scene: &Scene = custom_scene
                .as_ref()
                .unwrap_or_else(|| document.scene());
            let mut stats: Option<RenderStats> = None;
            let mut rendered = false;

            if mode == RunMode::Wayland {
                if let (Some(host), Some(window_id)) = (self.wayland.as_mut(), info.window_id) {
                    match host.render_window(window_id, scene) {
                        Ok(result) => {
                            stats = Some(result.clone());
                            gpu_stats = Some(result);
                            rendered = true;
                        }
                        Err(message) => frame_diags.push(
                            SdkDiagnostic::error(DiagnosticSource::Host, message)
                                .with_generation(generation),
                        ),
                    }
                }
            } else if let Some(renderer) = self.gpu_renderer.as_mut() {
                if renderer.size() != Some((info.width, info.height)) {
                    if let Err(err) = renderer.resize(info.width, info.height) {
                        frame_diags.push(
                            SdkDiagnostic::error(
                                DiagnosticSource::Render,
                                format!("failed to resize preview: {err}"),
                            )
                            .with_generation(generation),
                        );
                    }
                }
                if renderer.size() == Some((info.width, info.height)) {
                    match renderer.render(scene) {
                        Ok(result) => {
                            stats = Some(result.clone());
                            gpu_stats = Some(result);
                            rendered = true;
                        }
                        Err(err) => frame_diags.push(
                            SdkDiagnostic::error(
                                DiagnosticSource::Render,
                                format!("frame render failed: {err}"),
                            )
                            .with_generation(generation),
                        ),
                    }
                }
            }

            let scene_nodes = scene.len();
            let visible_nodes = scene.visible_count();
            if let Some(callback) = self.frame_callback.as_ref() {
                let event = FrameEvent {
                    info: &info,
                    scene,
                    document,
                    stats: stats.as_ref(),
                };
                callback(&event);
            }
            if self.frame_log.is_some() {
                let frame_ms = frame_started.elapsed().as_secs_f64() * 1000.0;
                self.frame_log_frames = self.frame_log_frames.saturating_add(1);
                self.frame_log_total_ms += frame_ms;
                let avg_ms = if self.frame_log_frames > 0 {
                    self.frame_log_total_ms / self.frame_log_frames as f64
                } else {
                    0.0
                };
                let timestamp_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                frame_records.push(serde_json::json!({
                    "timestamp_ms": timestamp_ms,
                    "frame": frame_index.wrapping_add(1),
                    "frame_ms": frame_ms,
                    "avg_ms": avg_ms,
                    "window": {
                        "window_id": info.window_id.map(|id| id.0),
                        "surface_id": info.surface_id.map(|id| id.raw()),
                        "namespace": snapshot.namespace,
                        "width": info.width,
                        "height": info.height,
                        "scale": info.scale,
                        "generation": info.generation,
                        "tick": info.tick,
                        "frame_index": info.frame_index,
                    },
                    "scene_nodes": scene_nodes,
                    "visible_nodes": visible_nodes,
                    "rendered": rendered,
                }));
            }
            summaries.push(FrameSummary {
                window_id: snapshot.window_id,
                surface_id: snapshot.surface_id,
                key: snapshot.key,
                width: snapshot.width,
                height: snapshot.height,
                scale: snapshot.scale,
                scene_nodes,
                visible_nodes,
                rendered,
                stats,
            });
        }
        if let Some(log) = self.frame_log.as_mut() {
            for record in &frame_records {
                log.write_value(record);
            }
        }
        if let Some(stats) = gpu_stats {
            self.gpu_stats = Some(stats);
        }
        for diag in frame_diags {
            self.push_diagnostic(diag);
        }
        Ok(summaries)
    }

    fn handle_shader_changes(&mut self, changed: &[PathBuf]) -> Vec<PathBuf> {
        let mut shader_paths = Vec::new();
        let mut other_paths = Vec::new();
        for path in changed {
            if self.shaders.knows_path(path) || is_shader_path(path) {
                shader_paths.push(path.clone());
            } else {
                other_paths.push(path.clone());
            }
        }
        if shader_paths.is_empty() {
            return other_paths;
        }
        let generation = self.generation;
        let mut diags = Vec::new();
        let mut events = Vec::new();
        let mut any_reloaded = false;

        for path in &shader_paths {
            if self.shaders.knows_path(path) {
                match self.shaders.reload_path(path) {
                    Ok(names) => {
                        any_reloaded = true;
                        for name in names {
                            events.push(KaniEvent::ShaderReloaded { name });
                        }
                    }
                    Err(message) => {
                        diags.push(
                            SdkDiagnostic::error(DiagnosticSource::Shader, message.clone())
                                .with_path(path.clone())
                                .with_generation(generation),
                        );
                        events.push(KaniEvent::ShaderFailed {
                            path: Some(path.clone()),
                            message,
                        });
                    }
                }
            }
        }

        if let Some(mut hook) = self.shader_hook.take() {
            let result = hook.on_shader_change(&mut self.shaders, &shader_paths);
            self.shader_hook = Some(hook);
            match result {
                Ok(()) => {
                    if !any_reloaded {
                        events.push(KaniEvent::ShaderReloaded {
                            name: String::from("<hook>"),
                        });
                    }
                }
                Err(message) => {
                    diags.push(
                        SdkDiagnostic::error(DiagnosticSource::Shader, message.clone())
                            .with_generation(generation),
                    );
                    events.push(KaniEvent::ShaderFailed {
                        path: None,
                        message,
                    });
                }
            }
        }

        for diag in diags {
            self.push_diagnostic(diag);
        }
        for event in events {
            self.emit(event);
        }
        other_paths
    }

    fn reload_with_reason(&mut self, reason: ReloadReason) -> Result<bool, SdkError> {
        if self.state != LifecycleState::Running {
            return Ok(false);
        }
        let previous_state = self.state;
        self.set_state(LifecycleState::Reloading);
        let attempted = self.generation + 1;
        let paths = match &reason {
            ReloadReason::Manual => Vec::new(),
            ReloadReason::Watcher(paths) => paths.clone(),
        };
        self.emit(KaniEvent::ReloadStarted {
            generation: attempted,
            reason: reason.clone(),
            paths,
        });

        let mut snapshot = String::new();
        if let Some(mut hook) = self.state_hook.take() {
            snapshot = hook.capture(&self.persistent_state);
            self.state_hook = Some(hook);
        }

        let build = self.build_document(attempted);
        match build.result {
            Err(err) => {
                for diag in &build.diagnostics {
                    self.push_diagnostic(diag.clone());
                }
                if let Some(mut hook) = self.state_hook.take() {
                    hook.restore(&mut self.persistent_state, &snapshot);
                    self.state_hook = Some(hook);
                }
                self.set_state(previous_state);
                self.last_reload_error = Some(err.to_string());
                if let Some(document) = self.document.as_mut() {
                    kani_engine::runtime_notify_reload_failed(
                        document.engine_mut(),
                        &err.to_string(),
                    );
                }
                self.emit(KaniEvent::ReloadFailed {
                    generation: attempted,
                    diagnostics: build.diagnostics,
                });
                Err(SdkError::Reload(err.to_string()))
            }
            Ok(new_document) => {
                self.record_document_diagnostics(build.diagnostics.clone());
                self.document = Some(new_document);
                self.generation = attempted;
                self.pragmas = build.pragmas;
                if let Some(mut hook) = self.state_hook.take() {
                    hook.restore(&mut self.persistent_state, &snapshot);
                    self.state_hook = Some(hook);
                }
                self.reload_services(attempted);

                let mut extra_diags = Vec::new();
                match self.compute_plan() {
                    Ok(plan) => {
                        if self.mode == RunMode::Headless {
                            if let Some(session) = self.session.as_mut() {
                                if let Err(err) = session.apply_plan(&plan) {
                                    extra_diags.push(
                                        SdkDiagnostic::error(
                                            DiagnosticSource::Session,
                                            err.to_string(),
                                        )
                                        .with_generation(attempted),
                                    );
                                }
                            }
                        } else if let Some(host) = self.wayland.as_mut() {
                            if let Err(message) = host.apply_plan(&plan) {
                                extra_diags.push(
                                    SdkDiagnostic::error(DiagnosticSource::Host, message)
                                        .with_generation(attempted),
                                );
                            }
                        }
                    }
                    Err(err) => extra_diags.push(
                        SdkDiagnostic::error(DiagnosticSource::Reload, err.to_string())
                            .with_generation(attempted),
                    ),
                }
                for diag in extra_diags {
                    self.push_diagnostic(diag);
                }
                self.register_watches();
                self.set_state(LifecycleState::Running);
                self.last_reload_error = None;
                let snapshots = self.window_snapshots_internal();
                self.emit(KaniEvent::WindowPlanApplied {
                    generation: attempted,
                    windows: snapshots,
                });
                if let Some(document) = self.document.as_mut() {
                    kani_engine::runtime_notify_reload_completed(document.engine_mut());
                }
                self.emit(KaniEvent::Reloaded {
                    generation: attempted,
                    diagnostics: build.diagnostics,
                });
                Ok(true)
            }
        }
    }

    /// Request a manual reload generation. Reloads only while `Running`;
    /// failures keep the previous generation alive.
    pub fn reload(&mut self) -> Result<bool, SdkError> {
        match self.state {
            LifecycleState::Created | LifecycleState::Failed => {
                self.load()?;
                Ok(true)
            }
            LifecycleState::Loaded => Ok(false),
            LifecycleState::Running => self.reload_with_reason(ReloadReason::Manual),
            LifecycleState::Reloading => Ok(false),
            LifecycleState::Stopped => Err(SdkError::State(String::from(
                "cannot reload a stopped app",
            ))),
        }
    }

    // ------------------------------------------------------------------
    // Stepping, pump and blocking run
    // ------------------------------------------------------------------

    fn advance(&mut self, dt_ms: f64, count_tick: bool) -> Result<StepReport, SdkError> {
        self.ensure_started()?;
        if self.state != LifecycleState::Running {
            return Ok(StepReport {
                tick: self.tick,
                sim_time_ms: self.sim_time_ms,
                generation: self.generation,
                ..StepReport::default()
            });
        }
        let dt = if dt_ms.is_finite() && dt_ms > 0.0 {
            dt_ms
        } else {
            0.0
        };

        if let Some(mut adapter) = self.adapter.take() {
            adapter.before_step(self, dt);
            self.adapter = Some(adapter);
        }

        if let Some(document) = self.document.as_mut() {
            document.tick(dt);
        }
        if count_tick {
            self.tick = self.tick.wrapping_add(1);
        }
        self.sim_time_ms += dt;
        self.sync_document_diagnostics();
        self.tick_services(dt);

        let mut reloaded = false;
        let requested = self
            .document
            .as_mut()
            .is_some_and(|document| kani_engine::runtime_take_reload_request(document.engine_mut()));
        if requested && self.state == LifecycleState::Running {
            if let Ok(did_reload) = self.reload_with_reason(ReloadReason::Manual) {
                reloaded = did_reload;
            }
        }
        let (watch_value, watch_explicit) = self
            .document
            .as_ref()
            .map(|document| kani_engine::runtime_watch_files(document.engine()))
            .unwrap_or((false, false));
        let watcher_enabled = !watch_explicit || watch_value;
        let now_ms = self.clock.now_ms();
        let changed = self.watcher.poll(now_ms);
        if !changed.is_empty() {
            let qml_changes = self.handle_shader_changes(&changed);
            if !qml_changes.is_empty() && watcher_enabled && self.state == LifecycleState::Running {
                if let Ok(did_reload) =
                    self.reload_with_reason(ReloadReason::Watcher(qml_changes))
                {
                    reloaded = reloaded || did_reload;
                }
            }
        }

        let frames = if self.state == LifecycleState::Running {
            self.render_frames()?
        } else {
            Vec::new()
        };
        self.last_report_frames = frames.len();
        let report = StepReport {
            tick: self.tick,
            sim_time_ms: self.sim_time_ms,
            generation: self.generation,
            frames,
            reloaded,
            gpu_stats: self.gpu_stats.clone(),
        };

        if let Some(mut adapter) = self.adapter.take() {
            adapter.after_step(self, &report);
            self.adapter = Some(adapter);
        }

        if self.should_stop() {
            self.stop()?;
        }
        Ok(report)
    }

    fn should_stop(&self) -> bool {
        if self.shutdown_requested {
            return true;
        }
        match self.shutdown_policy {
            ShutdownPolicy::Manual => false,
            ShutdownPolicy::AfterTicks(limit) => self.tick >= limit,
            ShutdownPolicy::AfterSimTimeMs(limit) => self.sim_time_ms >= limit as f64,
        }
    }

    /// Advance one deterministic tick (`dt_ms`) and render the frame.
    pub fn step(&mut self, dt_ms: f64) -> Result<StepReport, SdkError> {
        self.advance(dt_ms, true)
    }

    /// Non-blocking pump: process watcher/shader changes, services and frames
    /// without advancing simulation time.
    pub fn pump(&mut self) -> Result<StepReport, SdkError> {
        self.advance(0.0, false)
    }

    /// Blocking run loop until shutdown is requested or the shutdown policy
    /// stops the app. Uses `frame_interval` as the step delta and sleep.
    pub fn run(&mut self) -> Result<(), SdkError> {
        self.ensure_started()?;
        let dt_ms = self.frame_interval.as_secs_f64() * 1000.0;
        loop {
            if self.shutdown_requested || self.state == LifecycleState::Stopped {
                break;
            }
            if self.state == LifecycleState::Failed {
                return Err(SdkError::State(
                    self.last_error
                        .clone()
                        .unwrap_or_else(|| String::from("app failed")),
                ));
            }
            self.step(dt_ms)?;
            if self.state == LifecycleState::Stopped || self.shutdown_requested {
                break;
            }
            if !self.frame_interval.is_zero() {
                std::thread::sleep(self.frame_interval);
            }
        }
        Ok(())
    }

    pub fn request_shutdown(&mut self) {
        self.shutdown_requested = true;
    }

    fn shutdown_resources(&mut self) {
        if self.shutdown_done {
            return;
        }
        self.shutdown_done = true;
        if let Some(mut adapter) = self.adapter.take() {
            adapter.before_shutdown(self);
            self.adapter = Some(adapter);
        }
        self.shutdown_services();
        if let Some(mut host) = self.wayland.take() {
            if let Err(message) = host.shutdown() {
                let diag = SdkDiagnostic::error(DiagnosticSource::Host, message)
                    .with_generation(self.generation);
                self.push_diagnostic(diag);
            }
        }
        if let Some(mut session) = self.session.take() {
            if let Err(err) = session.shutdown() {
                let diag = SdkDiagnostic::error(DiagnosticSource::Session, err.to_string())
                    .with_generation(self.generation);
                self.push_diagnostic(diag);
            }
        }
        self.gpu_renderer = None;
        self.gpu_stats = None;
        if let Some(log) = self.frame_log.as_mut() {
            log.close();
        }
        self.document = None;
    }

    /// Stop the app, shutting down services, session/window surfaces and GPU
    /// resources. Idempotent.
    pub fn stop(&mut self) -> Result<(), SdkError> {
        if self.state == LifecycleState::Stopped {
            self.shutdown_requested = true;
            return Ok(());
        }
        self.shutdown_resources();
        self.set_state(LifecycleState::Stopped);
        self.shutdown_requested = true;
        self.emit(KaniEvent::Stopped { ticks: self.tick });
        Ok(())
    }

    /// Render the current scene offscreen to RGBA8 pixels. Returns
    /// `SdkError::Render(RenderError::NoAdapter(..))` cleanly when no wgpu
    /// adapter is available.
    pub fn render_offscreen_rgba(&mut self, width: u32, height: u32) -> Result<Vec<u8>, SdkError> {
        let Some(document) = self.document.as_ref() else {
            return Err(SdkError::State(String::from(
                "no QML document loaded for offscreen render",
            )));
        };
        let info = FrameInfo {
            window_id: None,
            surface_id: None,
            key: None,
            width: width.max(1),
            height: height.max(1),
            scale: 1.0,
            tick: self.tick,
            frame_index: self.frame_counter,
            generation: self.generation,
        };
        let mut custom_scene: Option<Scene> = None;
        if let Some(provider) = self.scene_provider.as_mut() {
            let mut context = SceneContext {
                window: &info,
                document,
                generation: self.generation,
                assets: &mut self.assets,
                env: &self.env,
                screens: &self.screens,
            };
            custom_scene = provider.scene_for(&mut context);
        }
        let scene: &Scene = custom_scene
            .as_ref()
            .unwrap_or_else(|| document.scene());
        let mut renderer = Renderer::new_headless(width.max(1), height.max(1))?;
        let pixels = renderer.render_to_rgba(scene)?;
        Ok(pixels)
    }

    /// Start (or replace) per-frame JSONL logging at runtime.
    pub fn start_frame_log(&mut self, path: impl Into<PathBuf>) -> Result<(), String> {
        let path = path.into();
        self.frame_log_path = Some(path.clone());
        let log = JsonlFrameLog::create(path.to_string_lossy().into_owned())?;
        self.frame_log = Some(log);
        self.frame_log_frames = 0;
        self.frame_log_total_ms = 0.0;
        Ok(())
    }

    /// Flush and close the SDK frame log.
    pub fn stop_frame_log(&mut self) {
        if let Some(log) = self.frame_log.as_mut() {
            log.close();
        }
    }

    /// `(path, lines, error, open)` frame log status.
    pub fn frame_log_status(&self) -> Option<(String, u64, String, bool)> {
        self.frame_log.as_ref().map(|log| {
            (
                log.path().to_string(),
                log.lines(),
                log.error().to_string(),
                log.is_open(),
            )
        })
    }

    fn sdk_reclaim_stats(&self) -> serde_json::Value {
        let (objects, scopes, bindings, async_jobs, diagnostics, qml_cache_files) =
            match self.document.as_ref() {
                Some(document) => {
                    let engine = document.engine();
                    let cache_files = engine
                        .qml_cache_dir()
                        .and_then(|dir| std::fs::read_dir(dir).ok())
                        .map(|entries| entries.flatten().count())
                        .unwrap_or(0);
                    (
                        engine.object_ids().len(),
                        engine.scope_count(),
                        engine.bindings().len(),
                        engine.pending_async_jobs(),
                        engine.diagnostics().len(),
                        cache_files,
                    )
                }
                None => (0, 0, 0, 0, 0, 0),
            };
        let renderer_cache_bytes = self
            .gpu_renderer
            .as_ref()
            .map(|renderer| {
                let stats = renderer.stats();
                stats.glyph_cache_bytes
                    + stats.glyph_atlas_bytes
                    + stats.image_cache_bytes
                    + stats.texture_cache_bytes
                    + stats.layer_pool_bytes
            })
            .unwrap_or(0);
        let renderer_textures = self
            .gpu_renderer
            .as_ref()
            .map(|renderer| renderer.stats().textures)
            .unwrap_or(0);
        serde_json::json!({
            "objects": objects,
            "scopes": scopes,
            "bindings": bindings,
            "async_jobs": async_jobs,
            "diagnostics": diagnostics,
            "caches": {
                "qml_cache_files": qml_cache_files,
                "renderer_cache_bytes": renderer_cache_bytes,
                "renderer_textures": renderer_textures,
                "event_queue": self.events.len(),
            },
        })
    }

    /// Deterministic memory reclaim pass for the SDK host: flush pending
    /// object destruction, clean the persistent QML cache, reclaim GPU
    /// renderer caches and trim the bounded event queue while preserving the
    /// live document, services and IPC registry.
    pub fn reclaim_memory(&mut self) -> serde_json::Value {
        let before = self.sdk_reclaim_stats();
        let mut qml_cache_removed = 0u64;
        if let Some(document) = self.document.as_mut() {
            document.engine_mut().flush();
            qml_cache_removed = document.engine_mut().cleanup_qml_cache();
        }
        let renderer_freed = if let Some(renderer) = self.gpu_renderer.as_mut() {
            renderer.reclaim(ReclaimMode::Hidden)
        } else {
            0
        };
        if let Some(stats) = self.gpu_stats.as_mut() {
            let _ = stats;
        }
        if self.events.len() > 64 {
            let keep = self.events.len().saturating_sub(64);
            for _ in 0..keep {
                self.events.pop_front();
            }
        }
        let after = self.sdk_reclaim_stats();
        let before_cache = before["caches"]["renderer_cache_bytes"].as_u64().unwrap_or(0)
            + before["caches"]["qml_cache_files"].as_u64().unwrap_or(0);
        let after_cache = after["caches"]["renderer_cache_bytes"].as_u64().unwrap_or(0)
            + after["caches"]["qml_cache_files"].as_u64().unwrap_or(0);
        serde_json::json!({
            "ok": true,
            "action": "reclaim",
            "before": before,
            "after": after,
            "reclaimed_cache_entries": 0,
            "qml_cache_removed": qml_cache_removed,
            "renderer_freed_bytes": renderer_freed,
            "cache_bytes_before": before_cache,
            "cache_bytes_after": after_cache,
            "js_gc": "flush",
        })
    }

    /// Programmatically queue a host reload request (handled by the next
    /// `step()`/`pump()`), mirroring `Quickshell.reload()`.
    pub fn request_reload(&mut self) -> bool {
        self.document
            .as_mut()
            .is_some_and(|document| kani_engine::runtime_request_reload(document.engine_mut()))
    }

    /// Inhibit the reload popup for this shell.
    pub fn inhibit_reload_popup(&mut self) -> bool {
        self.document.as_mut().is_some_and(|document| {
            kani_engine::runtime_inhibit_reload_popup(document.engine_mut())
        })
    }

    /// Whether the reload popup has been inhibited.
    pub fn reload_popup_inhibited(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| kani_engine::runtime_reload_popup_inhibited(document.engine()))
    }

    /// `(watchFiles, explicitly-set)` for the loaded QML root.
    pub fn watch_files(&self) -> (bool, bool) {
        self.document
            .as_ref()
            .map(|document| kani_engine::runtime_watch_files(document.engine()))
            .unwrap_or((false, false))
    }

    /// Convenience access to `qml_runtime::Engine` of the loaded document.
    pub fn engine(&self) -> Option<&qml_runtime::Engine> {
        self.document.as_ref().map(|document| document.engine())
    }

    /// Mutable access to the loaded document's engine (for host-injected
    /// signals/functions). The scene is re-synced on the next tick/step.
    pub fn engine_mut(&mut self) -> Option<&mut qml_runtime::Engine> {
        self.document.as_mut().map(|document| document.engine_mut())
    }

    /// Compile-only check that the SDK's Wayland host path resolves.
    pub fn wayland_support_compiled() -> bool {
        let _connect: fn(&[ScreenInfo], &SessionPlan) -> Result<WaylandHost, String> =
            WaylandHost::connect;
        true
    }
}

impl Drop for KaniApp {
    fn drop(&mut self) {
        if !self.shutdown_done {
            self.shutdown_resources();
            if self.state != LifecycleState::Stopped {
                let from = self.state;
                self.state = LifecycleState::Stopped;
                self.emit(KaniEvent::Lifecycle {
                    from,
                    to: LifecycleState::Stopped,
                });
                self.emit(KaniEvent::Stopped { ticks: self.tick });
            }
        }
    }
}
