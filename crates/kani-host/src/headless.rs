// SPDX-License-Identifier: AGPL-3.0-only
//! Headless multi-window shell host: real `kani_session::Session<EventLoop>`
//! driven by a QML shell manifest plan, with deterministic ticks and optional
//! offscreen `kani-render` scene rendering.

use std::collections::BTreeMap;

use kani_engine::{ManifestSessionPlan, ObjectId, ShellRuntime};
use kani_render::{GpuShared, RenderStats, Renderer, Scene};
use kani_runtime::RuntimeConfig;
use kani_session::{
    PopupRequest, ScreenInfo, Session, SessionPlan, SessionProtocolContract, WindowId, WindowRole,
};
use kani_wayland::{CompositorEvent, EventLoop};

use crate::{resolve_physical_size, window_render_size, HostError};

/// Summary of an offscreen multi-window render pass.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OffscreenSummary {
    pub rendered: usize,
    pub skipped: usize,
    pub windows: Vec<OffscreenWindow>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OffscreenWindow {
    pub window: WindowId,
    pub object: ObjectId,
    /// Rendered physical buffer dimensions.
    pub width: u32,
    pub height: u32,
    /// Logical QML/window dimensions before DPR scaling.
    pub logical_width: u32,
    pub logical_height: u32,
    /// Effective DPR/fractional scale applied to the scene.
    pub scale: f32,
    pub stats: RenderStats,
}

/// Deterministic counters reported by the headless shell host.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HeadlessReport {
    pub root_type: String,
    pub objects: usize,
    pub diagnostics: usize,
    pub manifest_windows: usize,
    pub session_windows: usize,
    pub session_popups: usize,
    pub plan_popups: usize,
    pub screens: usize,
    pub ticks: u32,
    pub frames_presented: u64,
}

/// A headless multi-window shell: QML runtime + manifest plan + real
/// `Session<EventLoop>` (layer surfaces, roles, masks and popups) + isolated
/// per-window scenes.
pub struct HeadlessShell {
    runtime: ShellRuntime,
    session: Session<EventLoop>,
    screens: Vec<ScreenInfo>,
    plan: ManifestSessionPlan,
    window_objects: BTreeMap<WindowId, ObjectId>,
    popup_ids: Vec<kani_wayland::PopupId>,
    protocol_contract: SessionProtocolContract,
    manifest_windows: usize,
    ticks: u32,
    root_type: String,
    objects: usize,
    diagnostics: usize,
    gpu: Option<GpuShared>,
    renderers: BTreeMap<WindowId, Renderer>,
    frame_dirty: bool,
}

impl HeadlessShell {
    /// Create an empty headless shell for `screens` (the QML runtime exposes
    /// them through `Quickshell.screens`).
    pub fn new(config: RuntimeConfig, screens: Vec<ScreenInfo>) -> Self {
        let runtime = ShellRuntime::with_screens(config, &screens);
        let mut session = Session::headless();
        session.set_screens(screens.clone());
        Self {
            runtime,
            session,
            screens,
            plan: ManifestSessionPlan::default(),
            window_objects: BTreeMap::new(),
            popup_ids: Vec::new(),
            protocol_contract: SessionProtocolContract::default(),
            manifest_windows: 0,
            ticks: 0,
            root_type: "?".into(),
            objects: 0,
            diagnostics: 0,
            gpu: None,
            renderers: BTreeMap::new(),
            frame_dirty: true,
        }
    }

    /// Build a headless shell from an already-configured `ShellRuntime`.
    pub fn from_runtime(runtime: ShellRuntime, screens: Vec<ScreenInfo>) -> Self {
        let mut session = Session::headless();
        session.set_screens(screens.clone());
        Self {
            runtime,
            session,
            screens,
            plan: ManifestSessionPlan::default(),
            window_objects: BTreeMap::new(),
            popup_ids: Vec::new(),
            protocol_contract: SessionProtocolContract::default(),
            manifest_windows: 0,
            ticks: 0,
            root_type: "?".into(),
            objects: 0,
            diagnostics: 0,
            gpu: None,
            renderers: BTreeMap::new(),
            frame_dirty: true,
        }
    }

    /// Load a QML shell file and reconcile the session against its manifest.
    pub fn load_file(&mut self, path: impl AsRef<std::path::Path>) -> Result<(), HostError> {
        self.runtime
            .load_file(path)
            .map_err(|err| HostError::Load(err.to_string()))?;
        self.refresh_metadata();
        self.apply_manifest()?;
        self.frame_dirty = true;
        Ok(())
    }

    /// Load QML source and reconcile the session against its manifest.
    pub fn load_str(&mut self, source: &str) -> Result<(), HostError> {
        self.runtime
            .load_str(source)
            .map_err(|err| HostError::Load(err.to_string()))?;
        self.refresh_metadata();
        self.apply_manifest()?;
        self.frame_dirty = true;
        Ok(())
    }

    fn refresh_metadata(&mut self) {
        self.objects = self.runtime.engine().object_ids().len();
        self.diagnostics = self.runtime.diagnostics().len();
        self.root_type = self
            .runtime
            .engine()
            .root()
            .and_then(|root| self.runtime.engine().type_name(root))
            .unwrap_or("?")
            .to_string();
        self.manifest_windows = self.runtime.manifest().windows.len();
    }

    /// Convert the current runtime manifest into a session plan, reconcile
    /// all non-popup windows and open visible popup windows attached to
    /// their parent (or a fallback window when the anchor parent is absent).
    pub fn apply_manifest(&mut self) -> Result<(), HostError> {
        // Close previous popups before reconciling so reloads do not leak.
        let popup_ids: Vec<_> = self.session.popups().map(|popup| popup.id).collect();
        for popup in popup_ids {
            let _ = self.session.close_popup(popup);
        }
        self.popup_ids.clear();

        let plan = self.runtime.session_plan(&self.screens);
        self.manifest_windows = plan.entries.len();
        self.session.set_screens(self.screens.clone());
        self.window_objects.clear();

        // A plain QML root without shell windows keeps a one-window fallback
        // backed by the root object's own scene.
        let fallback_root = if plan.plan.is_empty() && plan.popups.is_empty() {
            self.runtime.engine().root()
        } else {
            None
        };
        if let Some(root) = fallback_root {
            let screen = self.screens.first().map(|screen| screen.name.clone());
            let fallback = crate::fallback_window_config(screen.as_deref());
            let fallback_plan = kani_session::SessionPlan::from_windows(vec![fallback.clone()]);
            self.session.apply_plan(&fallback_plan)?;
            if let Some(record) = self.session.window_by_key(&fallback.key()) {
                self.window_objects.insert(record.id, root);
            }
        } else {
            self.session.apply_plan(&plan.plan)?;
            for entry in &plan.entries {
                if entry.role == WindowRole::Popup {
                    continue;
                }
                if let Some(record) = self.session.window_by_key(&entry.config.key()) {
                    self.window_objects.insert(record.id, entry.object);
                }
            }
        }

        let mut object_to_window: BTreeMap<ObjectId, WindowId> = BTreeMap::new();
        for (window, object) in &self.window_objects {
            object_to_window.insert(*object, *window);
        }
        let fallback_parent = self
            .window_objects
            .iter()
            .find(|(window, _)| {
                self.session
                    .window(**window)
                    .is_some_and(|record| record.config.role == WindowRole::Bar)
            })
            .map(|(window, _)| *window)
            .or_else(|| self.window_objects.keys().next().copied());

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
            match self.session.open_popup(request) {
                Ok(id) => self.popup_ids.push(id),
                Err(_) => {
                    // A popup whose parent surface is not mapped cannot be
                    // opened; keep the plan metadata and continue.
                }
            }
        }
        self.plan = plan;
        let live_ids: std::collections::HashSet<WindowId> =
            self.session.windows().map(|record| record.id).collect();
        self.renderers.retain(|id, _| live_ids.contains(id));
        self.frame_dirty = true;
        Ok(())
    }

    pub fn runtime(&self) -> &ShellRuntime {
        &self.runtime
    }

    /// Headless X11 backend exposed by the QML `Quickshell.X11` types.
    pub fn x11_backend(&self) -> std::cell::Ref<'_, kani_runtime::X11HeadlessBackend> {
        self.runtime.runtime().x11_backend()
    }

    /// Inspect the headless X11 action log (no sockets are opened).
    pub fn x11_actions(&self) -> Vec<kani_runtime::X11HeadlessAction> {
        self.runtime.runtime().x11_actions()
    }

    /// Drain the headless X11 action log.
    pub fn x11_take_actions(&self) -> Vec<kani_runtime::X11HeadlessAction> {
        self.runtime.runtime().x11_take_actions()
    }

    pub fn runtime_mut(&mut self) -> &mut ShellRuntime {
        &mut self.runtime
    }

    pub fn session(&self) -> &Session<EventLoop> {
        &self.session
    }

    pub fn session_mut(&mut self) -> &mut Session<EventLoop> {
        &mut self.session
    }

    pub fn screens(&self) -> &[ScreenInfo] {
        &self.screens
    }

    pub fn plan(&self) -> &ManifestSessionPlan {
        &self.plan
    }

    pub fn window_objects(&self) -> &BTreeMap<WindowId, ObjectId> {
        &self.window_objects
    }

    pub fn popup_ids(&self) -> &[kani_wayland::PopupId] {
        &self.popup_ids
    }

    pub fn protocol_contract(&self) -> &SessionProtocolContract {
        &self.protocol_contract
    }

    pub fn protocol_contract_mut(&mut self) -> &mut SessionProtocolContract {
        &mut self.protocol_contract
    }

    /// Apply the session/security protocol contract (lock surfaces, screen
    /// corners, ...) through the existing session plan model and reconcile.
    pub fn apply_protocol_contract(
        &mut self,
        contract: SessionProtocolContract,
    ) -> Result<Vec<WindowId>, HostError> {
        self.protocol_contract = contract;
        let plan: SessionPlan = self.protocol_contract.to_host_plan();
        self.session.set_screens(self.screens.clone());
        let ids = self.session.apply_plan(&plan)?;
        self.window_objects.clear();
        Ok(ids)
    }

    /// Mark one window dirty so the next present schedules a frame callback.
    pub fn invalidate_window(&mut self, window: WindowId) -> Result<(), HostError> {
        self.session.mark_dirty(window)?;
        Ok(())
    }

    /// Advance the QML runtime by `dt_ms`, flush bindings and drive one
    /// deterministic frame callback across every visible mapped window.
    pub fn tick(&mut self, dt_ms: f64) {
        self.runtime.tick(dt_ms);
        self.runtime.flush();
        self.ticks += 1;
        if self.runtime.take_frame_dirty() {
            self.frame_dirty = true;
        }
        self.present_frame();
    }

    /// Tick using dirty/present scheduling: only dirty visible windows get a
    /// frame callback request in this pass. Clean idle ticks do no present work.
    pub fn tick_dirty(&mut self, dt_ms: f64) {
        self.runtime.tick(dt_ms);
        self.runtime.flush();
        self.ticks += 1;
        if self.runtime.take_frame_dirty() {
            self.frame_dirty = true;
            let visible: Vec<WindowId> = self
                .session
                .windows()
                .filter(|record| record.visible && record.surface.is_some())
                .map(|record| record.id)
                .collect();
            for window in visible {
                let _ = self.session.mark_dirty(window);
            }
        }
        let targets = self.session.dirty_windows();
        for window in targets {
            let _ = self.session.present_window(window);
            if let Some(surface) = self.session.window(window).and_then(|r| r.surface) {
                let _ = self
                    .session
                    .inject_event(CompositorEvent::FrameDone { surface });
            }
        }
    }

    /// Whether any window visual/media state changed since the last offscreen
    /// render pass.
    pub fn frame_dirty(&self) -> bool {
        self.frame_dirty
    }

    /// Forces the next offscreen render pass to upload/present every window.
    pub fn mark_frame_dirty(&mut self) {
        self.frame_dirty = true;
        self.runtime.mark_frame_dirty();
    }

    /// Run `ticks` deterministic steps of 16 ms each.
    pub fn run_ticks(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.tick(16.0);
        }
    }

    /// Request and acknowledge one frame callback per visible window.
    pub fn present_frame(&mut self) {
        let targets: Vec<(WindowId, kani_wayland::SurfaceId)> = self
            .session
            .windows()
            .filter(|record| record.visible)
            .filter_map(|record| record.surface.map(|surface| (record.id, surface)))
            .collect();
        for (window, surface) in targets {
            let _ = self.session.request_frame(window);
            let _ = self.session.inject_event(CompositorEvent::FrameDone { surface });
        }
    }

    /// Snapshot the scene of one session window.
    pub fn window_scene(&self, window: WindowId) -> Option<(Scene, Vec<String>)> {
        let object = *self.window_objects.get(&window)?;
        let record = self.session.window(window)?;
        let (width, height, _) = window_render_size(record, &self.screens);
        Some(self.runtime.window_scene(object, Some(width as f32), Some(height as f32)))
    }

    /// Render up to `max_windows` visible window scenes offscreen with
    /// `kani-render`. Dimensions larger than `max_dimension` are scaled down
    /// proportionally so tests and smoke runs stay fast.
    pub fn render_offscreen(
        &mut self,
        max_windows: usize,
        max_dimension: u32,
    ) -> Result<OffscreenSummary, HostError> {
        if max_windows == 0 {
            return Ok(OffscreenSummary::default());
        }
        let collect_candidates = |visible_only: bool| -> Vec<(WindowId, ObjectId, u32, u32, f32)> {
            self.session
                .windows()
                .filter(|record| !visible_only || record.visible)
                .filter_map(|record| {
                    let object = *self.window_objects.get(&record.id)?;
                    let (width, height, scale) = window_render_size(record, &self.screens);
                    Some((
                        record.id,
                        object,
                        width.max(1),
                        height.max(1),
                        scale.max(0.01),
                    ))
                })
                .collect()
        };
        let mut candidates = collect_candidates(true);
        if candidates.is_empty() {
            // Nothing is mapped/visible yet (for example a shell whose
            // settings are still loading); still exercise one planned scene
            // when the manifest declared windows.
            candidates = collect_candidates(false);
        }
        let candidate_count = candidates.len();
        let mut summary = OffscreenSummary::default();
        if !self.frame_dirty {
            summary.skipped = candidate_count;
            return Ok(summary);
        }
        // Drop renderers for windows that no longer exist (reloads) so GPU
        // resources and shared layer pool references stay bounded.
        let live_ids: std::collections::HashSet<WindowId> =
            self.session.windows().map(|record| record.id).collect();
        self.renderers.retain(|id, _| live_ids.contains(id));

        let gpu = match &self.gpu {
            Some(gpu) => gpu.clone(),
            None => {
                let created = GpuShared::new()?;
                self.gpu = Some(created.clone());
                created
            }
        };
        for (window, object, logical_width, logical_height, scale) in
            candidates.into_iter().take(max_windows)
        {
            let (physical_width, physical_height) =
                resolve_physical_size(logical_width, logical_height, scale);
            let (render_width, render_height) =
                scale_to_box(physical_width, physical_height, max_dimension.max(1));
            let (scene, _diagnostics) = self.runtime.window_scene(
                object,
                Some(logical_width as f32),
                Some(logical_height as f32),
            );
            // The scene bridge does not add a background for transparent
            // windows; use a tiny transparent fallback group so empty scenes
            // still exercise the renderer.
            let scene = if scene.is_empty() {
                let mut fallback = Scene::new();
                fallback.push_group(None);
                fallback
            } else {
                scene
            };
            let sx = render_width as f32 / logical_width as f32;
            let sy = render_height as f32 / logical_height as f32;
            let scene = if (sx - 1.0).abs() > 1e-4 || (sy - 1.0).abs() > 1e-4 {
                scene.scaled_xy(sx, sy)
            } else {
                scene
            };
            if !self.renderers.contains_key(&window) {
                let created =
                    Renderer::new_headless_with_shared(&gpu, render_width, render_height)?;
                self.renderers.insert(window, created);
            }
            let target = self.renderers.get_mut(&window).expect("renderer inserted");
            if target.size() != Some((render_width, render_height)) {
                target.resize(render_width, render_height)?;
            }
            target.mark_frame_dirty();
            let stats = target.render(&scene)?;
            summary.rendered += 1;
            summary.windows.push(OffscreenWindow {
                window,
                object,
                width: render_width,
                height: render_height,
                logical_width,
                logical_height,
                scale,
                stats,
            });
        }
        summary.skipped = candidate_count.saturating_sub(summary.rendered);
        self.frame_dirty = false;
        Ok(summary)
    }

    /// Deterministic counters for CLI/status output and tests.
    pub fn report(&self) -> HeadlessReport {
        HeadlessReport {
            root_type: self.root_type.clone(),
            objects: self.objects,
            diagnostics: self.diagnostics,
            manifest_windows: self.manifest_windows,
            session_windows: self.session.windows().count(),
            session_popups: self.session.popup_count(),
            plan_popups: self.plan.popups.len(),
            screens: self.screens.len(),
            ticks: self.ticks,
            frames_presented: self.session.stats().frames_presented,
        }
    }

    /// Shared GPU context used by the per-window offscreen renderers.
    pub fn gpu_shared(&self) -> Option<&GpuShared> {
        self.gpu.as_ref()
    }

    /// Offscreen renderer for one window, if it has been rendered.
    pub fn renderer(&self, window: WindowId) -> Option<&Renderer> {
        self.renderers.get(&window)
    }

    /// Shut down every surface and popup cleanly.
    pub fn shutdown(&mut self) -> Result<(), HostError> {
        self.session.shutdown()?;
        self.renderers.clear();
        if let Some(gpu) = &self.gpu {
            gpu.set_layer_pool_limits(0, 0);
        }
        Ok(())
    }
}

fn scale_to_box(width: u32, height: u32, max_dimension: u32) -> (u32, u32) {
    let longest = width.max(height).max(1);
    if longest <= max_dimension || max_dimension == 0 {
        return (width.max(1), height.max(1));
    }
    let scale = max_dimension as f32 / longest as f32;
    (
        (width as f32 * scale).round().max(1.0) as u32,
        (height as f32 * scale).round().max(1.0) as u32,
    )
}
