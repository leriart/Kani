// SPDX-License-Identifier: AGPL-3.0-only
//! Integration crate for the pure-Rust engine.
//!
//! It wires the runtime, renderer and platform crates together:
//!
//! * `qml-runtime` evaluates QML (bindings, timers, animations, imports).
//! * [`bridge::QmlDocument`] snapshots the visual QML tree into a
//!   `kani-render::Scene` (`Item`, `Rectangle`, `Text`, `Image`,
//!   `AnimatedImage`, `ShaderEffect`, `Gradient`, `Shape`/`ShapePath`,
//!   `MultiEffect`, `Video`, grouped `border`/`font`/`layer`, transforms,
//!   clips and z). [`preprocess`] rewrites known namespace enum constants to
//!   numeric values before loading.
//! * `kani-render` renders that scene with wgpu, either offscreen for tests
//!   and screenshots ([`HeadlessShell`]) or onto a Wayland layer-shell
//!   `SurfaceHandle` (the `kani-engine-window` binary).
//!
//! The crate has no Qt, cxx-qt, QRhi or DBus dependency. Nothing here connects
//! to a live display unless the `kani-engine-window` binary is run explicitly.

pub mod bridge;
pub mod preprocess;
pub mod shell;
pub mod visual;

pub use bridge::{
    build_object_scene, build_window_scene, is_window_type, video_frame_revision, QmlDocument,
};
pub use shell::{
    default_screens, install_runtime_hooks, manifest_session_plan, manifest_session_plan_pure,
    read_popup_anchor, read_region_from_value, read_region_value, role_from_manifest,
    runtime_inhibit_reload_popup, runtime_notify_reload_completed, runtime_notify_reload_failed,
    runtime_reload_popup_inhibited, runtime_request_reload, runtime_screen_from_info,
    runtime_take_reload_request, runtime_watch_files, screen_info_from_runtime, screens_from_env, install_sdk_runtime_hooks,
    window_config_from_manifest, ManifestSessionPlan, PlannedWindow, PopupAnchorData,
    ShellRuntime,
};
pub use kani_render::{
    Border, Color, Effect, Gradient, GradientStop, HorizontalAlignment, ImageData, ImageFit,
    ImageSource, LineCap, LineJoin, NodeId as SceneNodeId, NodeKind, PathCommand, RenderError,
    RenderStats, Renderer, Scene, ShapePath, Stroke, TextElideMode, TextStyle, TextWrapMode,
    VerticalAlignment,
};
pub use qml_runtime::trace;
pub use qml_runtime::{Engine, InputModifiers, KeyEvent as InputKeyEvent, LoadError, ObjectId, PointerButton, QmlValue};
pub use visual::{new_visual_engine, register_visual_types};

/// Offscreen shell harness: QML document + wgpu renderer + scene snapshot.
pub struct HeadlessShell {
    document: QmlDocument,
    renderer: Renderer,
    width: u32,
    height: u32,
}

impl HeadlessShell {
    /// Create a headless renderer of `width x height` and an empty document.
    ///
    /// Returns `Err(RenderError)` if no wgpu adapter is available; callers
    /// without a GPU can still use [`QmlDocument`] for scene-level tests.
    pub fn new(width: u32, height: u32) -> Result<Self, RenderError> {
        let renderer = Renderer::new_headless(width, height)?;
        Ok(Self {
            document: QmlDocument::new(),
            renderer,
            width,
            height,
        })
    }

    pub fn load_str(&mut self, source: &str) -> Result<ObjectId, LoadError> {
        self.document.load_str(source)
    }

    pub fn load_file(&mut self, path: impl AsRef<std::path::Path>) -> Result<ObjectId, LoadError> {
        self.document.load_file(path)
    }

    pub fn document(&self) -> &QmlDocument {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut QmlDocument {
        &mut self.document
    }

    pub fn renderer(&self) -> &Renderer {
        &self.renderer
    }

    pub fn renderer_mut(&mut self) -> &mut Renderer {
        &mut self.renderer
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        self.renderer.resize(width, height)?;
        self.width = width;
        self.height = height;
        Ok(())
    }

    /// Advance the document clock and re-sync the scene.
    pub fn tick(&mut self, dt_ms: f64) {
        self.document.tick(dt_ms);
    }

    /// Render the current document snapshot to RGBA8 pixels.
    pub fn render_rgba(&mut self) -> Result<Vec<u8>, RenderError> {
        self.document.sync();
        self.renderer.render_to_rgba(self.document.scene())
    }

    pub fn stats(&self) -> &RenderStats {
        self.renderer.stats()
    }

    pub fn diagnostics(&self) -> Vec<String> {
        self.document.diagnostics()
    }
}

/// Re-exports used by the SDK frame logging/reclaim paths.
pub use kani_runtime::{serde_json, FrameMeterState, JsonlFrameLog};
