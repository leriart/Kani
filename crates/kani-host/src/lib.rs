// SPDX-License-Identifier: AGPL-3.0-only
//! Multi-window shell host: connects `kani-session` plans to real Wayland
//! surfaces and one `kani-render::Renderer` per window.
//!
//! The crate contains no Qt/cxx-qt/QRhi and does not open a Wayland connection
//! unless [`ShellHost::connect`] is called explicitly. Tests exercise the pure
//! sizing/plan helpers and headless multi-window rendering without a display.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kani_render::{GpuShared, RenderError, RenderStats, Renderer, Scene};
use kani_session::{
    ScreenInfo, SessionError, SessionPlan, WaylandAdapter, WindowId, WindowRecord,
};

pub mod headless;

pub use headless::{
    HeadlessReport, HeadlessShell, OffscreenSummary, OffscreenWindow,
};

/// One-window fallback used when a QML root does not declare shell windows
/// (`PanelWindow`/`FloatingWindow`/`PopupWindow`): a 1280x720 top-left
/// layer-shell utility surface named `kani-shell`.
pub fn fallback_window_config(screen: Option<&str>) -> kani_session::WindowConfig {
    let mut config = kani_session::WindowConfig::for_role(kani_session::WindowRole::Utility)
        .with_instance("root")
        .with_namespace("kani-shell")
        .with_layer(Layer::Top)
        .with_anchors(Anchors::TOP | Anchors::LEFT)
        .with_size(1280, 720)
        .with_exclusive_zone(None)
        .with_keyboard_interactivity(KeyboardInteractivity::OnDemand)
        .with_focusable(true)
        .with_visible(true);
    config.xdg = false;
    if let Some(name) = screen {
        config = config.with_screen(name);
    }
    config
}
use kani_wayland::{
    Anchors, FrameInfo, KeyboardInteractivity, Layer, OutputInfo, StateConfig, SurfaceId,
    SurfacePhase, WaylandClient,
};
use kani_wayland::physical_size as scale_physical_size;

/// Errors produced by the live shell host.
#[derive(Debug)]
pub enum HostError {
    Connection(String),
    Session(SessionError),
    Render(RenderError),
    UnknownWindow(WindowId),
    MissingSurface(WindowId),
    SurfaceNotMapped(WindowId),
    Load(String),
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HostError::Connection(err) => write!(f, "Wayland connection error: {err}"),
            HostError::Session(err) => write!(f, "session error: {err}"),
            HostError::Render(err) => write!(f, "render error: {err}"),
            HostError::UnknownWindow(id) => write!(f, "unknown window {}", id.0),
            HostError::MissingSurface(id) => write!(f, "window {} has no surface", id.0),
            HostError::SurfaceNotMapped(id) => write!(f, "window {} surface is not mapped", id.0),
            HostError::Load(message) => write!(f, "shell load error: {message}"),
        }
    }
}

impl std::error::Error for HostError {}

impl From<SessionError> for HostError {
    fn from(value: SessionError) -> Self {
        HostError::Session(value)
    }
}

impl From<RenderError> for HostError {
    fn from(value: RenderError) -> Self {
        HostError::Render(value)
    }
}

/// A rendered window: wgpu surface renderer plus its logical size and the
/// physical (device pixel) swapchain size derived from the DPR/fractional
/// scale.
pub struct WindowSurface {
    pub window: WindowId,
    pub surface: SurfaceId,
    pub renderer: Renderer,
    /// Logical (surface-local) width in QML units.
    pub width: u32,
    pub height: u32,
    /// Physical swapchain width in device pixels (`width * scale`, rounded).
    pub physical_width: u32,
    pub physical_height: u32,
    /// Effective DPR/fractional scale used for the buffer.
    pub scale: f32,
    /// Integer `wl_surface.set_buffer_scale` value.
    pub buffer_scale: i32,
    /// `wp_viewport.set_destination(logical)` when fractional/non-integer.
    pub viewport_destination: Option<(i32, i32)>,
}

/// Live multi-window host driven by a [`SessionPlan`].
pub struct ShellHost {
    adapter: WaylandAdapter,
    renderers: HashMap<WindowId, WindowSurface>,
    frames: Vec<FrameInfo>,
    gpu: Option<GpuShared>,
}

impl Drop for ShellHost {
    fn drop(&mut self) {
        // GPU surfaces reference raw wl_surface/wl_display pointers owned by
        // the Wayland client. Drop them before the connection/proxies drop;
        // reverse field order otherwise destroys the display first and
        // crashes NVIDIA/EGL teardown on error paths.
        self.renderers.clear();
        self.gpu = None;
    }
}

/// Configuration for [`ShellHost::run_frames`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameLoopConfig {
    pub frame_interval: Duration,
    pub max_frames: Option<u64>,
}

impl Default for FrameLoopConfig {
    fn default() -> Self {
        Self {
            frame_interval: Duration::from_millis(16),
            max_frames: None,
        }
    }
}

impl ShellHost {
    /// Connect to the live Wayland compositor without applying a plan yet.
    ///
    /// The frontend can discover outputs (`screens_from_outputs`), build the
    /// QML manifest plan for those screens and call [`ShellHost::apply_plan`].
    pub fn connect_bare() -> Result<Self, HostError> {
        let client = WaylandClient::connect_with_config(StateConfig {
            shm_fallback: false,
            ..StateConfig::default()
        })
        .map_err(|err| HostError::Connection(err.to_string()))?;
        let adapter = WaylandAdapter::from_client(client);
        Ok(Self {
            adapter,
            renderers: HashMap::new(),
            frames: Vec::new(),
            gpu: None,
        })
    }

    /// Register one logical screen with the underlying session.
    pub fn add_screen(&mut self, screen: ScreenInfo) {
        self.adapter.add_screen(screen);
    }

    /// Connect to the live Wayland compositor, apply `plan`, wait for initial
    /// configure and create one wgpu surface renderer per mapped window.
    pub fn connect(
        screens: impl IntoIterator<Item = ScreenInfo>,
        plan: &SessionPlan,
    ) -> Result<Self, HostError> {
        let adapter = WaylandAdapter::connect().map_err(|err| HostError::Connection(err.to_string()))?;
        let mut host = Self {
            adapter,
            renderers: HashMap::new(),
            frames: Vec::new(),
            gpu: None,
        };
        for screen in screens {
            host.adapter.add_screen(screen);
        }
        host.adapter.apply_plan(plan)?;
        host.adapter.flush()?;
        host.pump_initial_configure(16)?;
        host.sync_renderers()?;
        Ok(host)
    }

    /// Build a host from an already-connected adapter (useful for embedding and
    /// tests that never connect to a real compositor).
    pub fn from_adapter(
        adapter: WaylandAdapter,
        screens: impl IntoIterator<Item = ScreenInfo>,
        plan: &SessionPlan,
    ) -> Result<Self, HostError> {
        let mut host = Self {
            adapter,
            renderers: HashMap::new(),
            frames: Vec::new(),
            gpu: None,
        };
        for screen in screens {
            host.adapter.add_screen(screen);
        }
        host.adapter.apply_plan(plan)?;
        host.adapter.flush()?;
        host.pump_initial_configure(16)?;
        host.sync_renderers()?;
        Ok(host)
    }

    pub fn adapter(&self) -> &WaylandAdapter {
        &self.adapter
    }

    pub fn adapter_mut(&mut self) -> &mut WaylandAdapter {
        &mut self.adapter
    }

    pub fn renderers(&self) -> &HashMap<WindowId, WindowSurface> {
        &self.renderers
    }

    /// Replace the active session plan: reconcile windows and create/destroy
    /// renderers as surfaces are mapped/unmapped.
    pub fn apply_plan(&mut self, plan: &SessionPlan) -> Result<Vec<WindowId>, HostError> {
        let ids = self.adapter.apply_plan(plan)?;
        self.adapter.flush()?;
        self.pump_initial_configure(8)?;
        self.sync_renderers()?;
        Ok(ids)
    }

    /// Pump pending compositor events and frame callbacks.
    pub fn poll(&mut self) -> Result<Vec<FrameInfo>, HostError> {
        self.adapter
            .session_mut()
            .backend_mut()
            .dispatch_pending()
            .map_err(|err| HostError::Connection(err.to_string()))?;
        self.frames.extend(self.adapter.take_frame_ready());
        Ok(std::mem::take(&mut self.frames))
    }

    /// Render one scene to the window's wgpu surface and queue a frame
    /// callback request.
    pub fn render_window(&mut self, window: WindowId, scene: &Scene) -> Result<RenderStats, HostError> {
        let entry = self
            .renderers
            .get_mut(&window)
            .ok_or(HostError::MissingSurface(window))?;
        let physical_scene;
        let scene = if (entry.scale - 1.0).abs() > 1e-4 {
            physical_scene = scene.scaled(entry.scale);
            &physical_scene
        } else {
            scene
        };
        let stats = entry.renderer.render_surface(scene)?;
        let _ = self.adapter.request_frame(window);
        Ok(stats)
    }

    /// Render every mapped window using a caller-provided scene provider.
    pub fn render_all<F>(&mut self, mut scene_for: F) -> Result<Vec<(WindowId, RenderStats)>, HostError>
    where
        F: FnMut(&WindowRecord, u32, u32) -> Scene,
    {
        let mut out = Vec::new();
        let records: Vec<WindowRecord> = self
            .adapter
            .windows()
            .filter(|record| record.visible && record.surface.is_some())
            .cloned()
            .collect();
        for record in records {
            let id = record.id;
            let Some(surface) = self.renderers.get_mut(&id) else {
                continue;
            };
            let scene = scene_for(&record, surface.width, surface.height);
            let physical_scene;
            let scene = if (surface.scale - 1.0).abs() > 1e-4 {
                physical_scene = scene.scaled(surface.scale);
                &physical_scene
            } else {
                &scene
            };
            let stats = surface.renderer.render_surface(scene)?;
            let _ = self.adapter.request_frame(id);
            out.push((id, stats));
        }
        self.adapter.flush()?;
        Ok(out)
    }

    /// Deterministic frame loop for a demo host. `scene_for` builds the scene
    /// for each visible window on every tick.
    pub fn run_frames<F>(
        &mut self,
        config: FrameLoopConfig,
        mut scene_for: F,
    ) -> Result<u64, HostError>
    where
        F: FnMut(&WindowRecord, u32, u32, f32) -> Scene,
    {
        let mut frames = 0u64;
        let mut last = Instant::now();
        loop {
            if let Some(max) = config.max_frames {
                if frames >= max {
                    break;
                }
            }
            let _ = self.poll()?;
            let now = Instant::now();
            let dt_ms = now.duration_since(last).as_secs_f64() * 1000.0;
            last = now;
            let frame_start = Instant::now();
            let records: Vec<WindowRecord> = self
                .adapter
                .windows()
                .filter(|record| record.visible && record.surface.is_some())
                .cloned()
                .collect();
            if records.is_empty() {
                break;
            }
            for record in records {
                let id = record.id;
                let Some(surface) = self.renderers.get_mut(&id) else {
                    continue;
                };
                let scene = scene_for(&record, surface.width, surface.height, dt_ms as f32);
                let physical_scene;
                let scene = if (surface.scale - 1.0).abs() > 1e-4 {
                    physical_scene = scene.scaled(surface.scale);
                    &physical_scene
                } else {
                    &scene
                };
                surface.renderer.render_surface(scene)?;
                let _ = self.adapter.request_frame(id);
            }
            self.adapter.flush()?;
            frames += 1;
            let spent = frame_start.elapsed();
            if spent < config.frame_interval {
                std::thread::sleep(config.frame_interval - spent);
            }
        }
        Ok(frames)
    }

    /// Close every window/popup and flush the compositor connection.
    pub fn shutdown(&mut self) -> Result<(), HostError> {
        self.renderers.clear();
        self.adapter.shutdown()?;
        Ok(())
    }

    fn pump_initial_configure(&mut self, rounds: usize) -> Result<(), HostError> {
        for _ in 0..rounds {
            let all_ready = self.adapter.windows().all(|record| {
                match record.surface {
                    Some(surface) => matches!(
                        self.adapter
                            .session()
                            .backend()
                            .state()
                            .surface(surface)
                            .map(|state| state.phase),
                        Some(SurfacePhase::Mapped) | Some(SurfacePhase::Reloading)
                    ),
                    None => true,
                }
            });
            if all_ready {
                break;
            }
            self.adapter
                .session_mut()
                .backend_mut()
                .roundtrip()
                .map_err(|err| HostError::Connection(err.to_string()))?;
        }
        Ok(())
    }

    fn sync_renderers(&mut self) -> Result<(), HostError> {
        let screens = self.screens_snapshot();
        let active: Vec<(WindowId, Option<SurfaceId>, u32, u32, f32, i32, Option<(i32, i32)>)> = self
            .adapter
            .windows()
            .map(|record| {
                let state = record
                    .surface
                    .and_then(|surface| self.adapter.session().backend().state().surface(surface));
                let surface_size = state
                    .map(|state| state.logical_size)
                    .filter(|(w, h)| *w > 0 && *h > 0);
                let (width, height, mut scale) =
                    resolve_render_size(record, &screens, surface_size);
                let (buffer_scale, viewport_destination) = match state {
                    Some(state) => {
                        let effective = state.scale.effective_scale();
                        if state.scale.logical_size.0 > 0 && state.scale.logical_size.1 > 0 {
                            scale = effective;
                        }
                        (
                            state.scale.buffer_scale(),
                            state.scale.viewport_destination(),
                        )
                    }
                    None => {
                        let buffer_scale = fractional_buffer_scale(scale);
                        let viewport = needs_viewport(scale, buffer_scale)
                            .then_some((width as i32, height as i32));
                        (buffer_scale, viewport)
                    }
                };
                (
                    record.id,
                    record.surface,
                    width,
                    height,
                    scale,
                    buffer_scale,
                    viewport_destination,
                )
            })
            .collect();
        let active_ids: std::collections::HashSet<WindowId> =
            active.iter().map(|(id, _, _, _, _, _, _)| *id).collect();
        self.renderers.retain(|id, _| active_ids.contains(id));

        for (id, surface, width, height, scale, buffer_scale, viewport_destination) in active {
            let Some(surface) = surface else {
                self.renderers.remove(&id);
                continue;
            };
            let (physical_width, physical_height) = resolve_physical_size(width, height, scale);
            if let Some(existing) = self.renderers.get_mut(&id) {
                if existing.surface == surface
                    && existing.width == width
                    && existing.height == height
                    && existing.physical_width == physical_width
                    && existing.physical_height == physical_height
                    && (existing.scale - scale).abs() < 1e-4
                {
                    existing.buffer_scale = buffer_scale;
                    existing.viewport_destination = viewport_destination;
                    continue;
                }
                if existing.surface == surface {
                    if existing.physical_width != physical_width
                        || existing.physical_height != physical_height
                    {
                        existing.renderer.resize(physical_width, physical_height)?;
                    }
                    existing.width = width;
                    existing.height = height;
                    existing.physical_width = physical_width;
                    existing.physical_height = physical_height;
                    existing.scale = scale;
                    existing.buffer_scale = buffer_scale;
                    existing.viewport_destination = viewport_destination;
                    continue;
                }
            }
            let handle = self
                .adapter
                .session()
                .backend()
                .surface_handle(surface)
                .ok_or(HostError::MissingSurface(id))?;
            let gpu = if let Some(gpu) = self.gpu.clone() {
                gpu
            } else {
                let gpu = GpuShared::new_for_surface(Arc::new(handle.clone()))?;
                self.gpu = Some(gpu.clone());
                gpu
            };
            let renderer = Renderer::new_surface_with_shared(
                &gpu,
                Arc::new(handle),
                physical_width,
                physical_height,
            )?;
            self.renderers.insert(
                id,
                WindowSurface {
                    window: id,
                    surface,
                    renderer,
                    width,
                    height,
                    physical_width,
                    physical_height,
                    scale,
                    buffer_scale,
                    viewport_destination,
                },
            );
        }
        Ok(())
    }

    fn screens_snapshot(&self) -> Vec<ScreenInfo> {
        self.adapter.screens().cloned().collect()
    }
}

/// Resolve the logical render size of a session window.
///
/// Priority: live surface logical size from `kani-wayland` → explicit spec
/// size, expanding zero/anchor-constrained axes to the output logical size →
/// output logical size → screen fallback.
pub fn resolve_render_size(
    record: &WindowRecord,
    screens: &[ScreenInfo],
    surface_logical: Option<(u32, u32)>,
) -> (u32, u32, f32) {
    let screen = record
        .config
        .screen
        .as_deref()
        .and_then(|name| screens.iter().find(|screen| screen.name == name))
        .or_else(|| screens.first());
    let scale = record
        .config
        .scale
        .or_else(|| screen.map(|screen| screen.scale))
        .unwrap_or(1.0);
    let (screen_w, screen_h) = screen
        .map(|screen| (screen.width.max(1), screen.height.max(1)))
        .unwrap_or((1280, 720));

    if let Some((w, h)) = surface_logical {
        if w > 0 && h > 0 {
            return (w, h, scale);
        }
    }
    let (spec_w, spec_h) = record.spec.size.unwrap_or((0, 0));
    let horizontal = record.spec.anchors.bits_u32() & (1 | 4) == (1 | 4);
    let vertical = record.spec.anchors.bits_u32() & (2 | 8) == (2 | 8);
    let width = if spec_w > 0 {
        spec_w
    } else if horizontal || (spec_w == 0 && spec_h == 0) {
        screen_w
    } else {
        screen_w
    };
    let height = if spec_h > 0 {
        spec_h
    } else if vertical || (spec_w == 0 && spec_h == 0) {
        screen_h
    } else {
        screen_h
    };
    (width.max(1), height.max(1), scale)
}

/// Rounds a logical window size to physical device pixels for a fractional
/// or integer scale.
pub fn resolve_physical_size(logical_width: u32, logical_height: u32, scale: f32) -> (u32, u32) {
    scale_physical_size((logical_width, logical_height), scale)
}

fn fractional_buffer_scale(scale: f32) -> i32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let rounded = if (scale.fract()).abs() > 1e-4 {
        scale.ceil()
    } else {
        scale.round()
    };
    rounded.max(1.0) as i32
}

fn needs_viewport(scale: f32, buffer_scale: i32) -> bool {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    (scale - buffer_scale as f32).abs() > 1e-4
}

/// Complete render geometry for one window: logical, physical and Wayland
/// buffer-scale/viewport values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderGeometry {
    pub logical_width: u32,
    pub logical_height: u32,
    pub physical_width: u32,
    pub physical_height: u32,
    pub scale: f32,
    pub buffer_scale: i32,
    pub viewport_destination: Option<(i32, i32)>,
}

/// Resolves logical + physical geometry and Wayland buffer scale/viewport for
/// a session window at the supplied scale.
pub fn resolve_render_geometry(
    record: &WindowRecord,
    screens: &[ScreenInfo],
    surface_logical: Option<(u32, u32)>,
) -> RenderGeometry {
    let (logical_width, logical_height, scale) =
        resolve_render_size(record, screens, surface_logical);
    let (physical_width, physical_height) = resolve_physical_size(logical_width, logical_height, scale);
    let buffer_scale = fractional_buffer_scale(scale);
    let viewport_destination =
        needs_viewport(scale, buffer_scale).then_some((logical_width as i32, logical_height as i32));
    RenderGeometry {
        logical_width,
        logical_height,
        physical_width,
        physical_height,
        scale,
        buffer_scale,
        viewport_destination,
    }
}

/// Convenience wrapper using no live surface size (screen/spec fallback).
pub fn window_render_size(record: &WindowRecord, screens: &[ScreenInfo]) -> (u32, u32, f32) {
    resolve_render_size(record, screens, None)
}

/// Build `ScreenInfo` list from the outputs told by a connected Wayland client.
pub fn screens_from_outputs(client: &WaylandClient) -> Vec<ScreenInfo> {
    let outputs: Vec<&OutputInfo> = client.state().outputs().collect();
    if outputs.is_empty() {
        return Vec::new();
    }
    let any_primary = outputs.iter().any(|output| output.name.is_some());
    let mut screens: Vec<ScreenInfo> = Vec::new();
    for (index, output) in outputs.into_iter().enumerate() {
        let name = output
            .name
            .clone()
            .unwrap_or_else(|| format!("output-{}", index + 1));
        // Logical screen size derives from the physical mode, transform and
        // integer/fractional scale; fall back to the raw mode if unknown.
        let (width, height) = output
            .logical_size()
            .or_else(|| {
                output
                    .mode
                    .map(|(w, h)| (w.max(1) as u32, h.max(1) as u32))
            })
            .unwrap_or((1920, 1080));
        let scale = output.effective_scale().max(1.0);
        let mut screen = ScreenInfo::new(name, width, height, scale);
        if index == 0 || !any_primary {
            screen = screen.primary();
        }
        screens.push(screen);
    }
    screens
}
