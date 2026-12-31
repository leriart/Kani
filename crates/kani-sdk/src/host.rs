// SPDX-License-Identifier: AGPL-3.0-only
//! Window/session bookkeeping and the compile-checked Wayland host wrapper.
//!
//! The SDK only constructs a live `ShellHost` when the builder selects
//! [`crate::RunMode::Wayland`] and a Wayland display is configured. Headless
//! runs use `kani-session` over the pure `kani-wayland::EventLoop`.

use kani_engine::QmlDocument;
use kani_host::ShellHost;
use kani_render::{RenderStats, Scene};
use kani_session::{ScreenInfo, SessionPlan, WindowId, WindowKey, WindowRecord};
use kani_wayland::SurfaceId;

/// Snapshot of one logical window and its mapped surface (when any).
#[derive(Debug, Clone, PartialEq)]
pub struct WindowSnapshot {
    pub window_id: Option<WindowId>,
    pub surface_id: Option<SurfaceId>,
    pub key: Option<WindowKey>,
    pub namespace: String,
    pub visible: bool,
    pub paused: bool,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

/// Per-window frame metadata passed to frame callbacks and scene providers.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameInfo {
    pub window_id: Option<WindowId>,
    pub surface_id: Option<SurfaceId>,
    pub key: Option<WindowKey>,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub tick: u64,
    pub frame_index: u64,
    pub generation: u64,
}

/// Borrowed frame data passed to the frame callback.
pub struct FrameEvent<'a> {
    pub info: &'a FrameInfo,
    pub scene: &'a Scene,
    pub document: &'a QmlDocument,
    pub stats: Option<&'a RenderStats>,
}

/// Summary of one rendered frame recorded in [`crate::StepReport`].
#[derive(Debug, Clone, PartialEq)]
pub struct FrameSummary {
    pub window_id: Option<WindowId>,
    pub surface_id: Option<SurfaceId>,
    pub key: Option<WindowKey>,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub scene_nodes: usize,
    pub visible_nodes: usize,
    pub rendered: bool,
    pub stats: Option<RenderStats>,
}

/// Live Wayland multi-window host wrapper.
///
/// Construction is explicit and only called by the SDK in Wayland mode with
/// a display configured. Keeping the type in this crate makes the Wayland
/// integration compile-checked in every headless test build.
pub struct WaylandHost {
    host: ShellHost,
    screens: Vec<ScreenInfo>,
    plan: SessionPlan,
}

impl WaylandHost {
    /// Connect to the live compositor and apply `plan`.
    pub fn connect(screens: &[ScreenInfo], plan: &SessionPlan) -> Result<Self, String> {
        let host = ShellHost::connect(screens.iter().cloned(), plan)
            .map_err(|err| format!("failed to connect Wayland host: {err}"))?;
        Ok(Self {
            host,
            screens: screens.to_vec(),
            plan: plan.clone(),
        })
    }

    pub fn plan(&self) -> &SessionPlan {
        &self.plan
    }

    pub fn apply_plan(&mut self, plan: &SessionPlan) -> Result<Vec<WindowId>, String> {
        let ids = self
            .host
            .apply_plan(plan)
            .map_err(|err| format!("failed to apply Wayland window plan: {err}"))?;
        self.plan = plan.clone();
        Ok(ids)
    }

    pub fn poll(&mut self) -> Result<Vec<kani_wayland::FrameInfo>, String> {
        self.host
            .poll()
            .map_err(|err| format!("Wayland poll failed: {err}"))
    }

    pub fn render_window(&mut self, window: WindowId, scene: &Scene) -> Result<RenderStats, String> {
        self.host
            .render_window(window, scene)
            .map_err(|err| format!("Wayland render failed: {err}"))
    }

    pub fn shutdown(&mut self) -> Result<(), String> {
        self.host
            .shutdown()
            .map_err(|err| format!("Wayland shutdown failed: {err}"))
    }

    pub fn renderer_count(&self) -> usize {
        self.host.renderers().len()
    }

    /// Snapshot every visible mapped window known to the live session.
    pub fn snapshots(&self) -> Vec<WindowSnapshot> {
        let mut out = Vec::new();
        for record in self.host.adapter().windows() {
            if !record.visible {
                continue;
            }
            let Some(surface) = record.surface else {
                continue;
            };
            let (width, height, scale) = match self.host.renderers().get(&record.id) {
                Some(surface) => (surface.width, surface.height, surface.scale),
                None => kani_host::window_render_size(record, &self.screens),
            };
            out.push(WindowSnapshot {
                window_id: Some(record.id),
                surface_id: Some(surface),
                key: Some(record.key.clone()),
                namespace: record.config.namespace.clone(),
                visible: record.visible,
                paused: record.paused,
                width: width.max(1),
                height: height.max(1),
                scale,
            });
        }
        out.sort_by_key(|snapshot| snapshot.window_id);
        out
    }
}

/// Build a snapshot from a headless session window record.
pub fn snapshot_from_record(
    record: &WindowRecord,
    screens: &[ScreenInfo],
) -> WindowSnapshot {
    let (width, height, scale) = kani_host::window_render_size(record, screens);
    WindowSnapshot {
        window_id: Some(record.id),
        surface_id: record.surface,
        key: Some(record.key.clone()),
        namespace: record.config.namespace.clone(),
        visible: record.visible,
        paused: record.paused,
        width: width.max(1),
        height: height.max(1),
        scale,
    }
}
