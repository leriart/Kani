// SPDX-License-Identifier: AGPL-3.0-only
//! Multi-window shell host: connects `kani-session` plans to real Wayland
//! surfaces and one `kani-render::Renderer` per window.
//!
//! The crate contains no Qt/cxx-qt/QRhi and does not open a Wayland connection
//! unless [`ShellHost::connect`] is called explicitly. Tests exercise the pure
//! sizing/plan helpers and headless multi-window rendering without a display.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kani_render::{GpuShared, RenderError, RenderStats, Renderer, Scene};
use kani_runtime::{ClipboardSelection, Runtime, WaylandProtocolAction, WaylandProtocolEvent};
use kani_session::protocols::{
    BackgroundEffectId, CaptureId, CaptureProtocol, GlobalShortcutId, IdleInhibitorId,
    IdleNotificationId, LockSurfaceId, LockSurfaceSpec, ScreenCorner, ScreenCornerSpec,
    SessionProtocols, ShortcutInhibitorId,
};
use kani_session::{
    ScreenInfo, SessionError, SessionPlan, SessionProtocolContract, WaylandAdapter, WindowId,
    WindowRecord,
};
use kani_wayland::{InputRegion, Rect};

pub mod frame_stats;
pub mod headless;
pub mod input;
pub mod lock_raster;
pub mod x11_live;

pub use frame_stats::{FrameStats, FrameStatsSnapshot};

pub use headless::{HeadlessReport, HeadlessShell, OffscreenSummary, OffscreenWindow};
pub use input::{
    HostInputState, key_output_to_qt, modifier_mask_from_xkb, pointer_button_from_evdev,
    qt_key_from_keysym, route_input_events,
};
pub use x11_live::{X11LiveConfig, X11LiveController, X11LiveStatus};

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
use kani_wayland::physical_size as scale_physical_size;
use kani_wayland::{
    Anchors, FrameInfo, KeyboardInteractivity, Layer, OutputInfo, StateConfig, SurfaceId,
    SurfacePhase, WaylandClient,
};

/// Outcome of [`ShellHost::wait`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostWait {
    /// Compositor events were dispatched (input, frame callbacks, ...).
    WaylandReady,
    /// The wakeup pipe fired (IPC request from a background thread, ...).
    Wakeup,
    /// The timeout elapsed with no events.
    Timeout,
}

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
    last_plan: SessionPlan,
    protocol_contract: SessionProtocolContract,
    protocol_bindings: HashMap<u64, LiveProtocolBinding>,
    last_lock_event: Option<(bool, bool, String, Option<u32>)>,
    last_idle: HashMap<u64, bool>,
    last_shortcut_active: HashMap<u64, bool>,
    input_state: HostInputState,
    /// Self-pipe used to wake [`ShellHost::wait`] from other threads (IPC).
    wake_rx: UnixStream,
    wake_tx: UnixStream,
    /// Last presented `(scene revision, width, height)` per window.
    presented: HashMap<WindowId, (u64, u32, u32)>,
    /// Staged QML lock content per `WlSessionLockSurface` object id, fed by
    /// the frontend each frame while locked. Rasterized into the live lock
    /// surface shm buffer via `kani_wayland` (CPU fallback; text/images are
    /// omitted — see `lock_raster` limits).
    lock_scenes: HashMap<u64, (u64, kani_wayland::LockSurfaceContent)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LiveProtocolBinding {
    LockSurface(LockSurfaceId),
    Capture(CaptureId),
    IdleInhibitor(IdleInhibitorId),
    IdleMonitor(IdleNotificationId),
    ShortcutInhibitor(ShortcutInhibitorId),
    BackgroundEffect(BackgroundEffectId),
    GlobalShortcut(GlobalShortcutId),
    Corner(ScreenCorner),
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
        let client = kani_engine::trace::timed("host_connect_wayland", "", || {
            WaylandClient::connect_with_config(StateConfig {
                shm_fallback: false,
                ..StateConfig::default()
            })
        })
        .map_err(|err| HostError::Connection(err.to_string()))?;
        let adapter = WaylandAdapter::from_client(client);
        Ok(Self::with_adapter(adapter))
    }

    fn with_adapter(adapter: WaylandAdapter) -> Self {
        let (wake_rx, wake_tx) = UnixStream::pair().expect("host wake pipe");
        let _ = wake_rx.set_nonblocking(true);
        let _ = wake_tx.set_nonblocking(true);
        Self {
            adapter,
            renderers: HashMap::new(),
            frames: Vec::new(),
            gpu: None,
            last_plan: SessionPlan::default(),
            protocol_contract: SessionProtocolContract::default(),
            protocol_bindings: HashMap::new(),
            last_lock_event: None,
            last_idle: HashMap::new(),
            last_shortcut_active: HashMap::new(),
            input_state: HostInputState::default(),
            wake_rx,
            wake_tx,
            presented: HashMap::new(),
            lock_scenes: HashMap::new(),
        }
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
        let adapter =
            WaylandAdapter::connect().map_err(|err| HostError::Connection(err.to_string()))?;
        let mut host = Self::with_adapter(adapter);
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
        let mut host = Self::with_adapter(adapter);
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
        self.last_plan = plan.clone();
        let mut effective = plan.clone();
        let protocol_plan = self.protocol_contract.to_host_plan();
        for window in protocol_plan.windows {
            if !effective
                .windows
                .iter()
                .any(|existing| existing.key() == window.key())
            {
                effective.windows.push(window);
            }
        }
        let ids = kani_engine::trace::timed("host_apply_plan_session", "", || {
            self.adapter.apply_plan(&effective)
        })?;
        kani_engine::trace::timed(
            "host_apply_plan_flush_configure",
            "",
            || -> Result<(), HostError> {
                self.adapter.flush()?;
                self.pump_initial_configure(8)?;
                Ok(())
            },
        )?;
        kani_engine::trace::timed("host_sync_renderers", "", || self.sync_renderers())?;
        kani_engine::trace::phase(
            "host_apply_plan_done",
            &format!("windows={} renderers={}", ids.len(), self.renderers.len()),
        );
        Ok(ids)
    }

    /// Drain compositor input events queued since the last call (live client
    /// protocol dispatch populates the platform state).
    pub fn take_input_events(&mut self) -> Vec<kani_wayland::CompositorInputEvent> {
        self.adapter
            .session_mut()
            .backend_mut()
            .state_mut()
            .take_input_events()
    }

    pub fn input_state(&self) -> &HostInputState {
        &self.input_state
    }

    pub fn input_state_mut(&mut self) -> &mut HostInputState {
        &mut self.input_state
    }

    /// Route queued platform input events into the QML window objects.
    pub fn route_pending_input(
        &mut self,
        engine: &mut kani_engine::Engine,
        window_objects: &std::collections::BTreeMap<WindowId, kani_engine::ObjectId>,
    ) -> usize {
        let events = self.take_input_events();
        if events.is_empty() {
            return 0;
        }
        let mut surface_objects = std::collections::BTreeMap::new();
        for record in self.adapter.windows() {
            if let (Some(surface), Some(object)) = (record.surface, window_objects.get(&record.id))
            {
                surface_objects.insert(surface, *object);
            }
        }
        route_input_events(&mut self.input_state, engine, &surface_objects, &events)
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

    /// Wake a thread blocked in [`ShellHost::wait`] (best effort).
    pub fn wake(&self) {
        let mut tx = &self.wake_tx;
        let _ = tx.write_all(&[1u8]);
    }

    /// A clone of the wakeup sender, for IPC request callbacks etc.
    pub fn wake_sender(&self) -> Option<UnixStream> {
        self.wake_tx.try_clone().ok()
    }

    /// Drain any pending wakeup bytes (called by [`ShellHost::wait`]).
    fn drain_wake(&mut self) {
        let mut buf = [0u8; 64];
        loop {
            match self.wake_rx.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => continue,
            }
        }
    }

    /// Block until Wayland events are ready, the wakeup pipe fires, or
    /// `timeout` elapses (`None` waits indefinitely). Already-queued events
    /// are dispatched first and reported immediately. This replaces busy
    /// polling: an idle shell sleeps here instead of ticking at 60 Hz.
    pub fn wait(&mut self, timeout: Option<Duration>) -> Result<HostWait, HostError> {
        // Dispatch everything already queued without blocking.
        let dispatched = self
            .adapter
            .session_mut()
            .backend_mut()
            .dispatch_pending()
            .map_err(|err| HostError::Connection(err.to_string()))?;
        self.frames.extend(self.adapter.take_frame_ready());
        if dispatched > 0 || !self.frames.is_empty() {
            return Ok(HostWait::WaylandReady);
        }
        // Flush outgoing requests so the compositor can answer.
        self.adapter
            .flush()
            .map_err(|err| HostError::Connection(err.to_string()))?;

        let client = self.adapter.session_mut().backend_mut();
        let Some(guard) = client.prepare_read() else {
            // Another reader holds the queue; just dispatch what is queued.
            let _ = self.poll()?;
            return Ok(HostWait::WaylandReady);
        };
        use std::os::fd::AsRawFd as _;
        let outcome = kani_wayland::WaylandClient::poll_readable(
            &guard,
            Some(self.wake_rx.as_fd().as_raw_fd()),
            timeout,
        )
        .map_err(|err| HostError::Connection(err.to_string()))?;
        match outcome {
            kani_wayland::PollReadable::Wakeup => {
                drop(guard);
                self.drain_wake();
                Ok(HostWait::Wakeup)
            }
            kani_wayland::PollReadable::WaylandData => {
                guard
                    .read()
                    .map_err(|err| HostError::Connection(err.to_string()))?;
                self.adapter
                    .session_mut()
                    .backend_mut()
                    .dispatch_pending()
                    .map_err(|err| HostError::Connection(err.to_string()))?;
                self.frames.extend(self.adapter.take_frame_ready());
                Ok(HostWait::WaylandReady)
            }
            kani_wayland::PollReadable::TimedOut => {
                drop(guard);
                Ok(HostWait::Timeout)
            }
        }
    }

    /// Whether `window` was already presented for this scene revision and
    /// size (so rebuilding/presenting again would be redundant work).
    pub fn is_scene_current(&self, window: WindowId, revision: u64) -> bool {
        let Some(&(rev, width, height)) = self.presented.get(&window) else {
            return false;
        };
        if rev != revision {
            return false;
        }
        match self.renderers.get(&window) {
            Some(entry) => entry.width == width && entry.height == height,
            None => false,
        }
    }

    /// Forget all presented-scene records (for example after a reload), so
    /// the next keyed render presents every window again.
    pub fn invalidate_presented(&mut self) {
        self.presented.clear();
    }

    /// Register in-memory font data (for example a QML `FontLoader` font)
    /// with every live window renderer's font store.
    pub fn register_font_data(&mut self, data: Vec<u8>) {
        for surface in self.renderers.values_mut() {
            let _ = surface.renderer.register_font_data(data.clone());
        }
    }

    /// Synchronize fonts loaded through QML `FontLoader` into every live
    /// renderer. Call before rendering a scene built from `runtime`.
    pub fn sync_runtime_fonts(&mut self, fonts: &[(String, Vec<u8>)]) {
        for surface in self.renderers.values_mut() {
            for (_, bytes) in fonts {
                let _ = surface.renderer.register_font_data(bytes.clone());
            }
        }
    }

    /// Render one scene to the window's wgpu surface and queue a frame
    /// callback request.
    pub fn render_window(
        &mut self,
        window: WindowId,
        scene: &Scene,
    ) -> Result<RenderStats, HostError> {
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
        kani_engine::trace::phase(
            "host_first_render",
            &format!("window={} nodes={}", window.0, stats.nodes),
        );
        Ok(stats)
    }

    /// Present `scene` only when it differs from the last presented scene
    /// for this window (by caller revision and surface size). Returns
    /// `Ok(false)` and performs no GPU work and no frame-callback request
    /// when the scene is already current.
    pub fn render_window_keyed(
        &mut self,
        window: WindowId,
        scene: &Scene,
        revision: u64,
    ) -> Result<bool, HostError> {
        if self.is_scene_current(window, revision) {
            return Ok(false);
        }
        let entry = self
            .renderers
            .get_mut(&window)
            .ok_or(HostError::MissingSurface(window))?;
        let (width, height) = (entry.width, entry.height);
        let physical_scene;
        let scene = if (entry.scale - 1.0).abs() > 1e-4 {
            physical_scene = scene.scaled(entry.scale);
            &physical_scene
        } else {
            scene
        };
        entry.renderer.mark_frame_dirty();
        entry.renderer.render_surface(scene)?;
        let _ = self.adapter.request_frame(window);
        self.presented.insert(window, (revision, width, height));
        Ok(true)
    }

    /// Render every mapped window using a caller-provided scene provider.
    pub fn render_all<F>(
        &mut self,
        mut scene_for: F,
    ) -> Result<Vec<(WindowId, RenderStats)>, HostError>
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

    /// Stage rasterized QML content for a lock surface object. `revision`
    /// dedupes unchanged scenes. Content is pushed to the live client on
    /// the next [`Self::poll_protocol_to_runtime`] / flush when the surface
    /// is configured.
    pub fn stage_lock_content(
        &mut self,
        object: u64,
        revision: u64,
        content: kani_wayland::LockSurfaceContent,
    ) {
        let entry = self
            .lock_scenes
            .entry(object)
            .or_insert((0, content.clone()));
        if entry.0 != revision {
            entry.0 = revision;
            entry.1 = content;
        }
    }

    /// Push staged lock content for all bound lock surfaces to the client.
    fn push_lock_content(&mut self) {
        if self.lock_scenes.is_empty() {
            return;
        }
        let staged: Vec<(u64, kani_wayland::LockSurfaceContent)> = self
            .lock_scenes
            .iter()
            .map(|(obj, (_, content))| (*obj, content.clone()))
            .collect();
        let client = self.adapter.session_mut().backend_mut();
        for (object, content) in staged {
            let Some(LiveProtocolBinding::LockSurface(id)) =
                self.protocol_bindings.get(&object).copied()
            else {
                continue;
            };
            let _ = client.set_lock_surface_content(id, content);
        }
    }

    /// Live session/security protocol state owned by the Wayland client.
    pub fn session_protocols(&self) -> &SessionProtocols {
        self.adapter.session().backend().session_protocols()
    }

    /// Live ext-workspace groups/workspaces bound from the compositor.
    pub fn workspaces(&self) -> &kani_wayland::WorkspaceState {
        self.adapter.session().backend().workspaces()
    }

    pub fn activate_workspace(&mut self, id: u64, activate: bool) {
        self.adapter
            .session_mut()
            .backend_mut()
            .activate_workspace(id, activate);
    }

    pub fn remove_workspace(&mut self, id: u64) {
        self.adapter
            .session_mut()
            .backend_mut()
            .remove_workspace(id);
    }

    pub fn create_workspace(&mut self, group_id: u64, name: impl Into<String>) {
        self.adapter
            .session_mut()
            .backend_mut()
            .create_workspace(group_id, name);
    }

    /// Apply an explicit session protocol contract to the live session plan.
    pub fn apply_protocol_contract(
        &mut self,
        contract: SessionProtocolContract,
    ) -> Result<Vec<WindowId>, HostError> {
        self.protocol_contract = contract;
        let plan = self.last_plan.clone();
        self.apply_plan(&plan)
    }

    /// Release every runtime-owned protocol object on reload/replacement.
    pub fn release_protocol_objects(&mut self) -> Result<(), HostError> {
        let bindings: Vec<(u64, LiveProtocolBinding)> = std::mem::take(&mut self.protocol_bindings)
            .into_iter()
            .collect();
        let mut plan_changed = false;
        {
            let client = self.adapter.session_mut().backend_mut();
            for (_object, binding) in bindings {
                match binding {
                    LiveProtocolBinding::LockSurface(_) => {
                        plan_changed = true;
                    }
                    LiveProtocolBinding::Capture(id) => {
                        let _ = client.destroy_capture(id);
                    }
                    LiveProtocolBinding::IdleInhibitor(id) => {
                        client.destroy_idle_inhibitor(id);
                    }
                    LiveProtocolBinding::IdleMonitor(id) => {
                        client.destroy_idle_monitor(id);
                    }
                    LiveProtocolBinding::ShortcutInhibitor(id) => {
                        client.destroy_shortcut_inhibitor(id);
                    }
                    LiveProtocolBinding::BackgroundEffect(id) => {
                        client.destroy_background_effect(id);
                    }
                    LiveProtocolBinding::GlobalShortcut(id) => {
                        let _ = client.unbind_global_shortcut(id);
                    }
                    LiveProtocolBinding::Corner(_) => {
                        plan_changed = true;
                    }
                }
            }
            if client.session_protocols().lock.phase().is_active() {
                let _ = client.unlock_session();
                plan_changed = true;
            }
            client.cancel_pending_transfers();
        }
        self.protocol_contract = SessionProtocolContract::default();
        self.last_lock_event = None;
        self.last_idle.clear();
        self.last_shortcut_active.clear();
        if plan_changed {
            let plan = self.last_plan.clone();
            self.adapter.session_mut().apply_plan(&plan)?;
            self.adapter.flush()?;
        }
        Ok(())
    }

    /// Route QML protocol actions into the live Wayland client.
    pub fn apply_runtime_protocol_actions(
        &mut self,
        actions: Vec<WaylandProtocolAction>,
    ) -> Result<(), HostError> {
        if actions.is_empty() {
            return Ok(());
        }
        let mut plan_changed = false;
        let mut flush_needed = false;
        for action in actions {
            match action {
                WaylandProtocolAction::ClipboardCopy { text, selection } => {
                    let client = self.adapter.session_mut().backend_mut();
                    let result = match selection {
                        ClipboardSelection::Clipboard => client.copy_text(text),
                        ClipboardSelection::Primary => client.set_primary_selection(text),
                    };
                    let _ = result;
                    flush_needed = true;
                }
                WaylandProtocolAction::ClipboardClear { selection } => {
                    self.adapter
                        .session_mut()
                        .backend_mut()
                        .clear_clipboard_selection(match selection {
                            ClipboardSelection::Clipboard => kani_wayland::SelectionKind::Clipboard,
                            ClipboardSelection::Primary => kani_wayland::SelectionKind::Primary,
                        });
                    flush_needed = true;
                }
                WaylandProtocolAction::ClipboardReceive { selection } => {
                    let kind = match selection {
                        ClipboardSelection::Clipboard => kani_wayland::SelectionKind::Clipboard,
                        ClipboardSelection::Primary => kani_wayland::SelectionKind::Primary,
                    };
                    let _ = self.adapter.session_mut().backend_mut().receive_clipboard(
                        kind,
                        &[kani_wayland::MIME_TEXT, kani_wayland::MIME_TEXT_PLAIN],
                    );
                    flush_needed = true;
                }
                WaylandProtocolAction::ClipboardHistoryClear => {
                    self.adapter
                        .session_mut()
                        .backend_mut()
                        .clear_clipboard_history();
                    flush_needed = true;
                }
                WaylandProtocolAction::TextInputEnable {
                    surrounding,
                    cursor,
                    anchor,
                    cursor_rect,
                    hint,
                    purpose,
                } => {
                    let surface = self
                        .adapter
                        .session()
                        .windows()
                        .find_map(|record| record.surface)
                        .unwrap_or(kani_wayland::SurfaceId(1));
                    let client = self.adapter.session_mut().backend_mut();
                    let _ = client.enable_text_input(surface);
                    if let Some(surrounding) = surrounding {
                        let _ = client.set_text_input_surrounding_text(surrounding, cursor, anchor);
                    }
                    let _ = client.set_text_input_content_type(hint, purpose);
                    if let Some([x, y, width, height]) = cursor_rect {
                        let _ = client.set_text_input_cursor_rectangle(Rect::new(
                            x as i32,
                            y as i32,
                            width.max(0.0) as i32,
                            height.max(0.0) as i32,
                        ));
                    }
                    let _ = client.commit_text_input();
                    flush_needed = true;
                }
                WaylandProtocolAction::TextInputUpdate {
                    surrounding,
                    cursor,
                    anchor,
                    cursor_rect,
                    hint,
                    purpose,
                } => {
                    let client = self.adapter.session_mut().backend_mut();
                    if let Some(surrounding) = surrounding {
                        let _ = client.set_text_input_surrounding_text(surrounding, cursor, anchor);
                    }
                    let _ = client.set_text_input_content_type(hint, purpose);
                    if let Some([x, y, width, height]) = cursor_rect {
                        let _ = client.set_text_input_cursor_rectangle(Rect::new(
                            x as i32,
                            y as i32,
                            width.max(0.0) as i32,
                            height.max(0.0) as i32,
                        ));
                    }
                    let _ = client.commit_text_input();
                    flush_needed = true;
                }
                WaylandProtocolAction::TextInputDisable => {
                    let _ = self
                        .adapter
                        .session_mut()
                        .backend_mut()
                        .disable_text_input();
                    flush_needed = true;
                }
                WaylandProtocolAction::TextInputCommit => {
                    let _ = self.adapter.session_mut().backend_mut().commit_text_input();
                    flush_needed = true;
                }
                WaylandProtocolAction::InputMethodPreedit {
                    text,
                    cursor_begin,
                    cursor_end,
                } => {
                    self.adapter
                        .session_mut()
                        .backend_mut()
                        .input_method_set_preedit_string(text, cursor_begin, cursor_end);
                }
                WaylandProtocolAction::InputMethodCommit { text } => {
                    self.adapter
                        .session_mut()
                        .backend_mut()
                        .input_method_commit_string(text);
                }
                WaylandProtocolAction::InputMethodDeleteSurrounding { before, after } => {
                    self.adapter
                        .session_mut()
                        .backend_mut()
                        .input_method_delete_surrounding(before, after);
                }
                WaylandProtocolAction::SessionLock { locked, outputs } => {
                    if locked {
                        let output_specs: Vec<(String, u32, u32)> = if outputs.is_empty() {
                            self.adapter
                                .session()
                                .screens()
                                .map(|screen| (screen.name.clone(), screen.width, screen.height))
                                .collect()
                        } else {
                            outputs
                                .into_iter()
                                .map(|name| {
                                    let screen = self
                                        .adapter
                                        .session()
                                        .screen(&name)
                                        .map(|screen| (screen.width, screen.height))
                                        .unwrap_or((1920, 1080));
                                    (name, screen.0, screen.1)
                                })
                                .collect()
                        };
                        let already_locked_surface = self
                            .protocol_bindings
                            .values()
                            .any(|binding| matches!(binding, LiveProtocolBinding::LockSurface(_)));
                        let client = self.adapter.session_mut().backend_mut();
                        if let Ok(_serial) = client.lock_session() {
                            for (output, width, height) in output_specs {
                                if already_locked_surface {
                                    continue;
                                }
                                if let Ok(id) = client.create_lock_surface(LockSurfaceSpec::new(
                                    Some(output),
                                    width,
                                    height,
                                )) {
                                    self.protocol_bindings
                                        .insert(id.0, LiveProtocolBinding::LockSurface(id));
                                }
                            }
                        }
                    } else {
                        let client = self.adapter.session_mut().backend_mut();
                        if client.session_protocols().lock.phase().is_active() {
                            let _ = client.unlock_session();
                        }
                        self.protocol_bindings.retain(|_, binding| {
                            !matches!(binding, LiveProtocolBinding::LockSurface(_))
                        });
                    }
                    flush_needed = true;
                }
                WaylandProtocolAction::SessionUnlock => {
                    let client = self.adapter.session_mut().backend_mut();
                    if client.session_protocols().lock.phase().is_active() {
                        let _ = client.unlock_session();
                    }
                    self.protocol_bindings.retain(|_, binding| {
                        !matches!(binding, LiveProtocolBinding::LockSurface(_))
                    });
                    flush_needed = true;
                }
                WaylandProtocolAction::SessionLockSurface {
                    object,
                    output,
                    width,
                    height,
                    configured,
                    active,
                } => {
                    if !active {
                        self.protocol_bindings.remove(&object);
                        continue;
                    }
                    let client = self.adapter.session_mut().backend_mut();
                    if configured {
                        let mut id = match self.protocol_bindings.get(&object).copied() {
                            Some(LiveProtocolBinding::LockSurface(id)) => Some(id),
                            _ => None,
                        };
                        if id.is_none() {
                            id = client
                                .session_protocols()
                                .lock
                                .surfaces()
                                .find(|surface| surface.spec.output == output)
                                .map(|surface| surface.id);
                        }
                        if id.is_none() {
                            if !client.session_protocols().lock.phase().is_active() {
                                let _ = client.lock_session();
                            }
                            if let Ok(created) = client
                                .create_lock_surface(LockSurfaceSpec::new(output, width, height))
                            {
                                id = Some(created);
                            }
                        }
                        if let Some(id) = id {
                            self.protocol_bindings
                                .insert(object, LiveProtocolBinding::LockSurface(id));
                        }
                    }
                    flush_needed = true;
                }
                WaylandProtocolAction::ScreencopyRequest {
                    object,
                    target,
                    live: _,
                    paint_cursor,
                    width,
                    height,
                } => {
                    // Disambiguate the capture source before borrowing the
                    // client mutably: a target matching a foreign toplevel
                    // (app_id/title/identifier/protocol id) uses ext-image-copy
                    // toplevel capture; anything else is an output name.
                    let fallback_output = self
                        .adapter
                        .session()
                        .screens()
                        .next()
                        .map(|screen| screen.name.clone())
                        .unwrap_or_else(|| "display".into());
                    let client = self.adapter.session_mut().backend_mut();
                    if let Some(LiveProtocolBinding::Capture(old)) =
                        self.protocol_bindings.remove(&object)
                    {
                        let _ = client.destroy_capture(old);
                    }
                    let target_name = target.clone();
                    let is_toplevel = target_name.as_deref().is_some_and(|name| {
                        !name.is_empty()
                            && client.foreign_toplevels().iter().any(|(proto, info)| {
                                proto.to_string() == name
                                    || info.app_id == name
                                    || info.identifier == name
                                    || info.title == name
                            })
                    });
                    let id = if is_toplevel {
                        client.capture_toplevel(
                            CaptureProtocol::ExtImageCopy,
                            target_name.unwrap(),
                            false,
                        )
                    } else {
                        let output = target.unwrap_or(fallback_output);
                        client.capture_output(
                            CaptureProtocol::WlrScreencopy,
                            output,
                            paint_cursor,
                            false,
                        )
                    };
                    let _ = (width, height);
                    self.protocol_bindings
                        .insert(object, LiveProtocolBinding::Capture(id));
                    flush_needed = true;
                }
                WaylandProtocolAction::ScreencopyStop { object } => {
                    if let Some(LiveProtocolBinding::Capture(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        let _ = self.adapter.session_mut().backend_mut().destroy_capture(id);
                    }
                }
                WaylandProtocolAction::IdleInhibit {
                    object,
                    surface,
                    active,
                    reason,
                } => {
                    let fallback_surface = self
                        .adapter
                        .session()
                        .windows()
                        .find_map(|record| record.surface);
                    let surface_id = surface.and_then(|_| fallback_surface).or(fallback_surface);
                    let client = self.adapter.session_mut().backend_mut();
                    if let Some(LiveProtocolBinding::IdleInhibitor(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        client.destroy_idle_inhibitor(id);
                    }
                    if active {
                        let id = client.create_idle_inhibitor(surface_id, reason);
                        self.protocol_bindings
                            .insert(object, LiveProtocolBinding::IdleInhibitor(id));
                    }
                }
                WaylandProtocolAction::IdleMonitor {
                    object,
                    timeout_ms,
                    enabled,
                } => {
                    let client = self.adapter.session_mut().backend_mut();
                    if let Some(LiveProtocolBinding::IdleMonitor(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        client.destroy_idle_monitor(id);
                    }
                    if enabled && timeout_ms > 0 {
                        let id = client.create_idle_monitor(None, timeout_ms);
                        self.protocol_bindings
                            .insert(object, LiveProtocolBinding::IdleMonitor(id));
                    }
                }
                WaylandProtocolAction::IdleMonitorDestroy { object } => {
                    if let Some(LiveProtocolBinding::IdleMonitor(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        self.adapter
                            .session_mut()
                            .backend_mut()
                            .destroy_idle_monitor(id);
                    }
                }
                WaylandProtocolAction::ShortcutInhibit {
                    object,
                    surface,
                    active,
                } => {
                    let surface_id = self
                        .adapter
                        .session()
                        .windows()
                        .find_map(|record| record.surface)
                        .unwrap_or(kani_wayland::SurfaceId(surface.unwrap_or(object).max(1)));
                    let client = self.adapter.session_mut().backend_mut();
                    if let Some(LiveProtocolBinding::ShortcutInhibitor(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        client.destroy_shortcut_inhibitor(id);
                    }
                    if active {
                        if let Ok(id) = client.inhibit_shortcuts(None, surface_id) {
                            self.protocol_bindings
                                .insert(object, LiveProtocolBinding::ShortcutInhibitor(id));
                        }
                    }
                }
                WaylandProtocolAction::BackgroundEffect {
                    object,
                    surface,
                    enabled,
                    blur_rects,
                } => {
                    let surface_id = self
                        .adapter
                        .session()
                        .windows()
                        .find_map(|record| record.surface)
                        .unwrap_or(kani_wayland::SurfaceId(surface.unwrap_or(object).max(1)));
                    let client = self.adapter.session_mut().backend_mut();
                    if let Some(LiveProtocolBinding::BackgroundEffect(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        client.destroy_background_effect(id);
                    }
                    if enabled || !blur_rects.is_empty() {
                        let id = client.create_background_effect(surface_id);
                        if !blur_rects.is_empty() {
                            let rects: Vec<Rect> = blur_rects
                                .iter()
                                .map(|[x, y, w, h]| {
                                    Rect::new(
                                        *x as i32,
                                        *y as i32,
                                        w.max(0.0) as i32,
                                        h.max(0.0) as i32,
                                    )
                                })
                                .collect();
                            let _ = client.set_background_blur_region(
                                id,
                                Some(InputRegion::from_rects(rects)),
                            );
                        }
                        self.protocol_bindings
                            .insert(object, LiveProtocolBinding::BackgroundEffect(id));
                    }
                }
                WaylandProtocolAction::BackgroundEffectDestroyed { object } => {
                    if let Some(LiveProtocolBinding::BackgroundEffect(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        self.adapter
                            .session_mut()
                            .backend_mut()
                            .destroy_background_effect(id);
                    }
                }
                WaylandProtocolAction::ScreenCorner {
                    object,
                    corner,
                    size,
                    radius,
                    active,
                } => {
                    let corner = match corner.as_str() {
                        "topRight" | "TopRight" => ScreenCorner::TopRight,
                        "bottomLeft" | "BottomLeft" => ScreenCorner::BottomLeft,
                        "bottomRight" | "BottomRight" => ScreenCorner::BottomRight,
                        _ => ScreenCorner::TopLeft,
                    };
                    if active {
                        let mut spec =
                            ScreenCornerSpec::new(corner, size.max(1), size.max(1), radius);
                        if let Some(screen) = self.adapter.session().screens().next() {
                            spec = spec.with_output(screen.name.clone());
                        }
                        self.protocol_contract.protocols.screen_corners.set(spec);
                        self.protocol_bindings
                            .insert(object, LiveProtocolBinding::Corner(corner));
                        plan_changed = true;
                    } else {
                        self.protocol_contract
                            .protocols
                            .screen_corners
                            .remove(corner);
                        self.protocol_bindings.remove(&object);
                        plan_changed = true;
                    }
                }
                WaylandProtocolAction::GlobalShortcutBind {
                    object,
                    name,
                    description,
                    trigger,
                } => {
                    let client = self.adapter.session_mut().backend_mut();
                    if let Some(LiveProtocolBinding::GlobalShortcut(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        let _ = client.unbind_global_shortcut(id);
                    }
                    if let Ok(id) = client.bind_global_shortcut(name, description, trigger, None) {
                        self.protocol_bindings
                            .insert(object, LiveProtocolBinding::GlobalShortcut(id));
                    }
                }
                WaylandProtocolAction::GlobalShortcutUnbind { object, name } => {
                    let binding = self.protocol_bindings.remove(&object).or_else(|| {
                        self.protocol_bindings
                            .iter()
                            .find_map(|(object, binding)| match binding {
                                LiveProtocolBinding::GlobalShortcut(id) => {
                                    Some((*object, LiveProtocolBinding::GlobalShortcut(*id)))
                                }
                                _ => None,
                            })
                            .map(|(_, binding)| binding)
                    });
                    let _ = name;
                    if let Some(LiveProtocolBinding::GlobalShortcut(id)) = binding {
                        let _ = self
                            .adapter
                            .session_mut()
                            .backend_mut()
                            .unbind_global_shortcut(id);
                    }
                }
                WaylandProtocolAction::GlobalShortcutState {
                    object,
                    name,
                    pressed,
                } => {
                    let id = match self.protocol_bindings.get(&object).copied() {
                        Some(LiveProtocolBinding::GlobalShortcut(id)) => Some(id),
                        _ => self
                            .session_protocols()
                            .global_shortcuts
                            .shortcut_by_name(&name)
                            .map(|shortcut| shortcut.id),
                    };
                    if let Some(id) = id {
                        let client = self.adapter.session_mut().backend_mut();
                        if pressed {
                            let _ = client.global_shortcut_pressed(id, 0);
                        } else {
                            let _ = client.global_shortcut_released(id, 0);
                        }
                    }
                }
                WaylandProtocolAction::ToplevelActivate { .. }
                | WaylandProtocolAction::ToplevelClose { .. }
                | WaylandProtocolAction::WindowSetActivate { .. }
                | WaylandProtocolAction::WindowSetDeactivate { .. } => {}
            }
        }
        if plan_changed {
            let plan = self.last_plan.clone();
            self.apply_plan(&plan)?;
        }
        if flush_needed {
            self.adapter.flush()?;
        }
        Ok(())
    }

    /// Feed live client protocol events back into QML runtime properties and
    /// signals.
    pub fn poll_protocol_to_runtime(&mut self, runtime: &mut Runtime) {
        self.push_lock_content();
        let mut events: Vec<WaylandProtocolEvent> = Vec::new();
        {
            let client = self.adapter.session_mut().backend_mut();
            for selection in client.take_clipboard_changes() {
                let kind = selection;
                let text = client.clipboard().paste_text(kind).unwrap_or_default();
                let mimes = client.clipboard().selection(kind).mime_types().to_vec();
                let history: Vec<String> = client
                    .clipboard()
                    .history()
                    .iter()
                    .rev()
                    .filter_map(|entry| entry.content.text())
                    .collect();
                if client.clipboard().selection_owner(kind).is_none() && text.is_empty() {
                    events.push(WaylandProtocolEvent::ClipboardCleared {
                        selection: map_clipboard_selection(kind),
                    });
                } else {
                    events.push(WaylandProtocolEvent::Clipboard {
                        selection: map_clipboard_selection(kind),
                        text,
                        mime_types: mimes,
                        history,
                    });
                }
            }
            let edits = client.take_text_input_edits();
            for edit in edits {
                events.push(WaylandProtocolEvent::TextInput {
                    enabled: client.text_input().is_enabled(),
                    preedit: edit
                        .preedit
                        .as_ref()
                        .map(|preedit| preedit.text.clone())
                        .or_else(|| {
                            client
                                .text_input()
                                .preedit()
                                .map(|preedit| preedit.text.clone())
                        }),
                    commit: edit.committed.clone(),
                    delete: edit.delete_surrounding,
                    surrounding_text: client
                        .text_input()
                        .surrounding_text()
                        .map(|text| text.text.clone()),
                });
            }
            let method = client.input_method();
            events.push(WaylandProtocolEvent::InputMethod {
                active: method.is_active(),
                unavailable: method.is_unavailable(),
                preedit: method.preedit().map(|preedit| preedit.text.clone()),
            });
            for notification in client.take_capture_notifications() {
                match notification {
                    kani_wayland::CaptureAction::FrameCompleted {
                        request,
                        width,
                        height,
                        ..
                    } => {
                        let object = self.protocol_bindings.iter().find_map(|(object, binding)| {
                            matches!(binding, LiveProtocolBinding::Capture(id) if *id == request)
                                .then_some(*object)
                        });
                        if let Some(object) = object {
                            events.push(WaylandProtocolEvent::ScreencopyFrame {
                                object,
                                width,
                                height,
                                has_content: true,
                                stopped: false,
                            });
                        }
                    }
                    kani_wayland::CaptureAction::FrameFailed { request, .. } => {
                        let object = self.protocol_bindings.iter().find_map(|(object, binding)| {
                            matches!(binding, LiveProtocolBinding::Capture(id) if *id == request)
                                .then_some(*object)
                        });
                        if let Some(object) = object {
                            events.push(WaylandProtocolEvent::ScreencopyFrame {
                                object,
                                width: 0,
                                height: 0,
                                has_content: false,
                                stopped: true,
                            });
                        }
                    }
                    _ => {}
                }
            }
            let lock = &client.session_protocols().lock;
            let locked = lock.phase().is_locked();
            let secure = locked;
            let phase = format!("{:?}", lock.phase());
            let serial = lock.lock_serial();
            let current_lock = (locked, secure, phase, serial);
            if self.last_lock_event.as_ref() != Some(&current_lock) {
                self.last_lock_event = Some(current_lock.clone());
                events.push(WaylandProtocolEvent::SessionLock {
                    locked,
                    secure,
                    phase: current_lock.2,
                    serial: current_lock.3,
                });
            }
            let mut idle_events = Vec::new();
            let mut shortcut_events = Vec::new();
            for (object, binding) in &self.protocol_bindings {
                match binding {
                    LiveProtocolBinding::IdleMonitor(id) => {
                        let idle = client
                            .session_protocols()
                            .idle_monitor
                            .notification(*id)
                            .map(|notification| {
                                notification.phase == kani_wayland::IdlePhase::Idled
                            })
                            .unwrap_or(false);
                        let previous = self.last_idle.get(object).copied().unwrap_or(false);
                        if previous != idle {
                            self.last_idle.insert(*object, idle);
                            idle_events.push(WaylandProtocolEvent::IdleMonitor {
                                object: *object,
                                idle,
                            });
                        }
                    }
                    LiveProtocolBinding::ShortcutInhibitor(id) => {
                        let active = client
                            .session_protocols()
                            .shortcut_inhibit
                            .inhibitor(*id)
                            .map(|inhibitor| inhibitor.active)
                            .unwrap_or(false);
                        let previous = self
                            .last_shortcut_active
                            .get(object)
                            .copied()
                            .unwrap_or(false);
                        if previous != active {
                            self.last_shortcut_active.insert(*object, active);
                            shortcut_events.push(WaylandProtocolEvent::ShortcutInhibitor {
                                object: *object,
                                active,
                            });
                        }
                    }
                    _ => {}
                }
            }
            events.extend(idle_events);
            events.extend(shortcut_events);
            for signal in client.take_global_shortcut_signals() {
                match signal {
                    kani_wayland::GlobalShortcutSignal::Pressed { id, name, .. } => {
                        let object = self.protocol_bindings.iter().find_map(|(object, binding)| {
                            matches!(binding, LiveProtocolBinding::GlobalShortcut(sid) if *sid == id)
                                .then_some(*object)
                        });
                        if let Some(object) = object {
                            events.push(WaylandProtocolEvent::GlobalShortcut {
                                object,
                                name,
                                pressed: true,
                                phase: "Bound".into(),
                            });
                        }
                    }
                    kani_wayland::GlobalShortcutSignal::Released { id, name, .. } => {
                        let object = self.protocol_bindings.iter().find_map(|(object, binding)| {
                            matches!(binding, LiveProtocolBinding::GlobalShortcut(sid) if *sid == id)
                                .then_some(*object)
                        });
                        if let Some(object) = object {
                            events.push(WaylandProtocolEvent::GlobalShortcut {
                                object,
                                name,
                                pressed: false,
                                phase: "Bound".into(),
                            });
                        }
                    }
                    kani_wayland::GlobalShortcutSignal::Denied { id, name, .. } => {
                        let object = self.protocol_bindings.iter().find_map(|(object, binding)| {
                            matches!(binding, LiveProtocolBinding::GlobalShortcut(sid) if *sid == id)
                                .then_some(*object)
                        });
                        if let Some(object) = object {
                            events.push(WaylandProtocolEvent::GlobalShortcut {
                                object,
                                name,
                                pressed: false,
                                phase: "Denied".into(),
                            });
                        }
                    }
                    kani_wayland::GlobalShortcutSignal::Revoked { id, name } => {
                        let object = self.protocol_bindings.iter().find_map(|(object, binding)| {
                            matches!(binding, LiveProtocolBinding::GlobalShortcut(sid) if *sid == id)
                                .then_some(*object)
                        });
                        if let Some(object) = object {
                            events.push(WaylandProtocolEvent::GlobalShortcut {
                                object,
                                name,
                                pressed: false,
                                phase: "Revoked".into(),
                            });
                        }
                    }
                    kani_wayland::GlobalShortcutSignal::Activated { .. } => {}
                }
            }
        }
        for event in events {
            runtime.apply_wayland_protocol_event(event);
        }
    }

    /// Close every window/popup and flush the compositor connection.
    pub fn shutdown(&mut self) -> Result<(), HostError> {
        let _ = self.release_protocol_objects();
        self.renderers.clear();
        self.adapter.shutdown()?;
        Ok(())
    }

    fn pump_initial_configure(&mut self, rounds: usize) -> Result<(), HostError> {
        for _ in 0..rounds {
            let all_ready = self.adapter.windows().all(|record| match record.surface {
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
        let active: Vec<(
            WindowId,
            Option<SurfaceId>,
            u32,
            u32,
            f32,
            i32,
            Option<(i32, i32)>,
        )> = self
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
        self.presented.retain(|id, _| active_ids.contains(id));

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
    let (physical_width, physical_height) =
        resolve_physical_size(logical_width, logical_height, scale);
    let buffer_scale = fractional_buffer_scale(scale);
    let viewport_destination = needs_viewport(scale, buffer_scale)
        .then_some((logical_width as i32, logical_height as i32));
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

fn map_clipboard_selection(selection: kani_wayland::SelectionKind) -> ClipboardSelection {
    match selection {
        kani_wayland::SelectionKind::Clipboard => ClipboardSelection::Clipboard,
        kani_wayland::SelectionKind::Primary => ClipboardSelection::Primary,
    }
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
            .or_else(|| output.mode.map(|(w, h)| (w.max(1) as u32, h.max(1) as u32)))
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
