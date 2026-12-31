// SPDX-License-Identifier: AGPL-3.0-only
//! `kani-sdk` — library-mode API to embed and control the Kani shell runtime.
//!
//! This crate is the "LibQuickshell" equivalent for Kani: shell authors and
//! frontends (including the `Kani` CLI) can embed the pure-Rust engine without
//! going through the CLI, control its lifecycle, compile/load QML, expose
//! scenes and frames per window, register native services/types/IPC handlers
//! and drive reload generations with an injectable watcher and clock.
//!
//! ```no_run
//! use kani_sdk::{KaniApp, ShutdownPolicy, StepReport};
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let mut app = KaniApp::builder()
//!         .with_app_id("org.example.shell")
//!         .with_shell_root("/path/to/shell")
//!         .with_config_name("shell.qml")
//!         .with_shutdown_policy(ShutdownPolicy::Manual)
//!         .build();
//!     app.load()?;
//!     app.start()?;
//!     let report: StepReport = app.step(16.0)?;
//!     println!("tick {} frames {}", report.tick, report.frames.len());
//!     app.stop()?;
//!     Ok(())
//! }
//! ```
//!
//! Tests are headless: no display, compositor, audio server or session bus is
//! touched. Wayland mode is compile-checked and only connects when selected
//! explicitly with a display configured.

pub mod app;
pub mod assets;
pub mod diagnostics;
pub mod hooks;
pub mod host;
pub mod reload;
pub mod shader;

pub use app::{
    KaniApp, KaniEvent, LifecycleState, SdkError, ShellBuilder, ShutdownPolicy, StepReport,
};
pub use assets::{
    AssetProvider, AssetRegistry, FontProvider, ImageProvider,
};
pub use diagnostics::{
    DiagnosticSource, LogLevel, LogRecord, SdkDiagnostic, SdkSeverity,
};
pub use hooks::{
    AppDirs, DefaultPlanProvider, DiagnosticHook, EventCallback, FrameCallback, IpcHook,
    KaniSdkAdapter, LogSink, NativeService, PlanContext, RunMode, SceneContext, SceneProvider,
    ServiceContext, TypeHook, WindowPlanProvider,
};
pub use host::{
    FrameEvent, FrameInfo, FrameSummary, WaylandHost, WindowSnapshot,
};
pub use reload::{
    collect_shell_files, hash_file, is_shader_path, Clock, FakeClock, FakeWatcher,
    PollingFileWatcher, ReloadReason, ReloadStateHook, SystemClock, WatchSource,
};
pub use shader::{ShaderEntry, ShaderHotReloadHook, ShaderRegistry};

// Re-export the core engine/runtime/session/renderer types shell authors need
// when implementing hooks, so the SDK is a single dependency.
pub use kani_engine::QmlDocument;
pub use kani_render::shader::USER_SHADER_TEMPLATE;
pub use kani_render::{
    validate_user_shader, Color, ImageData, NodeKind, RenderError, RenderStats, Renderer, Scene,
    ShaderError, ValidatedShader,
};
pub use kani_session::{
    ScreenInfo, Session, SessionError, SessionPlan, SessionStats, WindowConfig, WindowId,
    WindowKey, WindowRole,
};
pub use kani_shell::io::{IpcError, IpcHandler, IpcRegistry, IpcRequest};
pub use kani_wayland::{FrameInfo as WaylandFrameInfo, SurfaceId};
pub use qml_runtime::{
    Diagnostic as QmlDiagnostic, Engine, LoadError, QmlValue, Severity, TypeMetadata, TypeRegistry,
};
pub use qml_syntax::PropertyKind;
