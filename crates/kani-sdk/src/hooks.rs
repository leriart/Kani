// SPDX-License-Identifier: AGPL-3.0-only
//! Native integration hooks and shared SDK configuration types.
//!
//! Shell authors use these traits to inject services, custom QML type
//! metadata, scene providers, window plans, persistent reload state and a
//! reusable adapter for the `Kani` CLI binary.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use kani_engine::QmlDocument;
use kani_render::Scene;
use kani_session::{ScreenInfo, SessionPlan, WindowConfig, WindowRole};
use kani_shell::io::IpcRegistry;
use qml_runtime::{TypeMetadata, TypeRegistry};

use crate::app::{KaniApp, StepReport};
use crate::assets::AssetRegistry;
use crate::diagnostics::{DiagnosticSource, LogRecord, SdkDiagnostic, SdkSeverity};
use crate::host::{FrameEvent, FrameInfo};

/// Runtime mode selected in the builder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunMode {
    /// Pure in-process headless session over `kani-wayland::EventLoop`.
    Headless,
    /// Live Wayland multi-window host (`kani-host::ShellHost`); only connects
    /// when a Wayland display is configured.
    Wayland,
}

/// Application directories exposed to services (never created implicitly).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppDirs {
    pub shell_root: PathBuf,
    pub data_dir: PathBuf,
    pub state_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl AppDirs {
    pub fn new(
        shell_root: impl Into<PathBuf>,
        data_dir: impl Into<PathBuf>,
        state_dir: impl Into<PathBuf>,
        cache_dir: impl Into<PathBuf>,
    ) -> Self {
        Self {
            shell_root: shell_root.into(),
            data_dir: data_dir.into(),
            state_dir: state_dir.into(),
            cache_dir: cache_dir.into(),
        }
    }
}

/// Shared context passed to service lifecycle callbacks.
pub struct ServiceContext<'a> {
    pub ipc: &'a mut IpcRegistry,
    pub env: &'a BTreeMap<String, String>,
    pub pragmas: &'a BTreeMap<String, String>,
    pub dirs: &'a AppDirs,
    pub screens: &'a [ScreenInfo],
    pub generation: u64,
    pub clock_ms: u64,
    pub diagnostics: &'a mut Vec<SdkDiagnostic>,
}

impl ServiceContext<'_> {
    pub fn diagnostic(
        &mut self,
        severity: SdkSeverity,
        source: DiagnosticSource,
        message: impl Into<String>,
    ) {
        self.diagnostics.push(
            SdkDiagnostic::new(severity, source, message).with_generation(self.generation),
        );
    }

    pub fn error(&mut self, source: DiagnosticSource, message: impl Into<String>) {
        self.diagnostic(SdkSeverity::Error, source, message);
    }

    pub fn warning(&mut self, source: DiagnosticSource, message: impl Into<String>) {
        self.diagnostic(SdkSeverity::Warning, source, message);
    }
}

/// Custom native service embedded in the SDK lifecycle.
pub trait NativeService: Send {
    fn name(&self) -> &str;

    /// Extra QML type metadata registered before the root document loads.
    fn types(&self) -> Vec<TypeMetadata> {
        Vec::new()
    }

    /// Called once when the app starts; may register IPC handlers.
    fn attach(&mut self, ctx: &mut ServiceContext<'_>) -> Result<(), String> {
        let _ = ctx;
        Ok(())
    }

    /// Called after every simulation tick.
    fn on_tick(&mut self, ctx: &mut ServiceContext<'_>, dt_ms: f64) {
        let _ = (ctx, dt_ms);
    }

    /// Called after a successful reload generation.
    fn on_reload(&mut self, ctx: &mut ServiceContext<'_>, generation: u64) {
        let _ = (ctx, generation);
    }

    /// Called once on stop or drop.
    fn on_shutdown(&mut self, ctx: &mut ServiceContext<'_>) {
        let _ = ctx;
    }
}

/// Context passed to a [`SceneProvider`] for each window frame.
pub struct SceneContext<'a> {
    pub window: &'a FrameInfo,
    pub document: &'a QmlDocument,
    pub generation: u64,
    pub assets: &'a mut AssetRegistry,
    pub env: &'a BTreeMap<String, String>,
    pub screens: &'a [ScreenInfo],
}

/// Custom scene hook. Returning `None` uses the QML document snapshot.
pub trait SceneProvider: Send {
    fn scene_for(&mut self, ctx: &mut SceneContext<'_>) -> Option<Scene>;
}

impl<F> SceneProvider for F
where
    F: FnMut(&mut SceneContext<'_>) -> Option<Scene> + Send,
{
    fn scene_for(&mut self, ctx: &mut SceneContext<'_>) -> Option<Scene> {
        self(ctx)
    }
}

/// Context passed to a [`WindowPlanProvider`].
pub struct PlanContext<'a> {
    pub generation: u64,
    pub screens: &'a [ScreenInfo],
    pub document: &'a QmlDocument,
    pub env: &'a BTreeMap<String, String>,
}

/// Builds the desired session window plan after load and every reload.
pub trait WindowPlanProvider: Send {
    fn plan(&mut self, ctx: &PlanContext<'_>) -> SessionPlan;
}

impl<F> WindowPlanProvider for F
where
    F: FnMut(&PlanContext<'_>) -> SessionPlan + Send,
{
    fn plan(&mut self, ctx: &PlanContext<'_>) -> SessionPlan {
        self(ctx)
    }
}

/// Default plan: one full-screen utility surface per injected screen.
///
/// With no screens the headless app still exposes one virtual frame sized to
/// the configured headless size.
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultPlanProvider;

impl WindowPlanProvider for DefaultPlanProvider {
    fn plan(&mut self, ctx: &PlanContext<'_>) -> SessionPlan {
        let mut plan = SessionPlan::new();
        for screen in ctx.screens {
            plan.push(
                WindowConfig::for_role(WindowRole::Utility)
                    .with_screen(&screen.name)
                    .with_instance("main")
                    .with_namespace("sdk")
                    .with_size(screen.width.max(1), screen.height.max(1))
                    .with_visible(true),
            );
        }
        plan
    }
}

/// Adapter trait allowing the `Kani` CLI binary (or another frontend) to wrap
/// the SDK and reuse it for configuration, lifecycle and stepping.
pub trait KaniSdkAdapter: Send {
    fn configure(&mut self, builder: crate::app::ShellBuilder) -> crate::app::ShellBuilder {
        builder
    }

    fn attach(&mut self, app: &mut KaniApp) -> Result<(), String> {
        let _ = app;
        Ok(())
    }

    fn before_step(&mut self, app: &mut KaniApp, dt_ms: f64) {
        let _ = (app, dt_ms);
    }

    fn after_step(&mut self, app: &mut KaniApp, report: &StepReport) {
        let _ = (app, report);
    }

    fn before_shutdown(&mut self, app: &mut KaniApp) {
        let _ = app;
    }
}

/// Builder hook mutating the QML type registry before the document loads.
pub type TypeHook = Box<dyn Fn(&mut TypeRegistry) + Send + Sync>;
/// Builder hook mutating the IPC registry.
pub type IpcHook = Box<dyn Fn(&mut IpcRegistry) + Send>;
/// Event callback.
pub type EventCallback = Arc<dyn Fn(&crate::app::KaniEvent) + Send + Sync>;
/// Log sink callback.
pub type LogSink = Arc<dyn Fn(&LogRecord) + Send + Sync>;
/// Diagnostic callback.
pub type DiagnosticHook = Arc<dyn Fn(&SdkDiagnostic) + Send + Sync>;
/// Per-window frame callback.
pub type FrameCallback = Arc<dyn for<'a> Fn(&FrameEvent<'a>) + Send + Sync>;
