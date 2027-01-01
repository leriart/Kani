// SPDX-License-Identifier: AGPL-3.0-only
//! Headless multi-window shell host: real `kani_session::Session<EventLoop>`
//! driven by a QML shell manifest plan, with deterministic ticks and optional
//! offscreen `kani-render` scene rendering.

use std::collections::BTreeMap;

use kani_engine::{ManifestSessionPlan, ObjectId, ShellRuntime};
use kani_render::{GpuShared, RenderStats, Renderer, Scene};
use kani_runtime::{
    ClipboardSelection, RuntimeConfig, WaylandProtocolAction, WaylandProtocolEvent,
};
use kani_session::protocols::{
    BackgroundEffectCapabilities, CaptureEvent, CaptureId, CaptureProtocol, GlobalShortcutId,
    IdleInhibitorId, IdleNotificationId, LockSurfaceId, ScreenCorner, ScreenCornerSpec,
    ShortcutInhibitorId,
};
use kani_session::{
    PopupRequest, ScreenInfo, Session, SessionPlan, SessionProtocolContract, WindowId, WindowRole,
};
use kani_wayland::{CompositorEvent, EventLoop, InputRegion, Rect, SurfaceId};

use crate::input::{route_input_events, HostInputState};
use crate::x11_live::{X11LiveConfig, X11LiveController};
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
    /// Per-window scenes actually rebuilt by offscreen renders.
    pub scenes_built: u64,
    /// Offscreen renders served from the per-window scene cache.
    pub scenes_reused: u64,
}

/// One cached offscreen scene together with the key it was built for.
struct CachedScene {
    revision: u64,
    render_width: u32,
    render_height: u32,
    scene: Scene,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProtocolBinding {
    LockSurface(LockSurfaceId),
    Capture(CaptureId),
    IdleInhibitor(IdleInhibitorId),
    IdleMonitor(IdleNotificationId),
    ShortcutInhibitor(ShortcutInhibitorId),
    BackgroundEffect(kani_session::protocols::BackgroundEffectId),
    GlobalShortcut(GlobalShortcutId),
    Corner(ScreenCorner),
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
    protocol_bindings: BTreeMap<u64, ProtocolBinding>,
    manifest_windows: usize,
    ticks: u32,
    root_type: String,
    objects: usize,
    diagnostics: usize,
    gpu: Option<GpuShared>,
    renderers: BTreeMap<WindowId, Renderer>,
    /// FontLoader keys already registered into each window renderer.
    registered_fonts: BTreeMap<WindowId, std::collections::BTreeSet<(String, usize)>>,
    frame_dirty: bool,
    input_state: HostInputState,
    x11_live: Option<X11LiveController>,
    /// Per-window offscreen scene cache keyed by runtime scene revision.
    scene_cache: BTreeMap<WindowId, CachedScene>,
    scenes_built: u64,
    scenes_reused: u64,
}

impl HeadlessShell {
    /// Create an empty headless shell for `screens` (the QML runtime exposes
    /// them through `Quickshell.screens`).
    pub fn new(config: RuntimeConfig, screens: Vec<ScreenInfo>) -> Self {
        let production = config.read_process_env && config.allow_real_reads;
        let x11_live = X11LiveController::from_environment(production);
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
            protocol_bindings: BTreeMap::new(),
            manifest_windows: 0,
            ticks: 0,
            root_type: "?".into(),
            objects: 0,
            diagnostics: 0,
            gpu: None,
            renderers: BTreeMap::new(),
            registered_fonts: BTreeMap::new(),
            frame_dirty: true,
            input_state: HostInputState::default(),
            x11_live,
            scene_cache: BTreeMap::new(),
            scenes_built: 0,
            scenes_reused: 0,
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
            protocol_bindings: BTreeMap::new(),
            manifest_windows: 0,
            ticks: 0,
            root_type: "?".into(),
            objects: 0,
            diagnostics: 0,
            gpu: None,
            renderers: BTreeMap::new(),
            registered_fonts: BTreeMap::new(),
            frame_dirty: true,
            input_state: HostInputState::default(),
            x11_live: None,
            scene_cache: BTreeMap::new(),
            scenes_built: 0,
            scenes_reused: 0,
        }
    }

    /// Load a QML shell file and reconcile the session against its manifest.
    pub fn load_file(&mut self, path: impl AsRef<std::path::Path>) -> Result<(), HostError> {
        self.release_protocol_bindings()?;
        self.runtime
            .load_file(path)
            .map_err(|err| HostError::Load(err.to_string()))?;
        self.refresh_metadata();
        kani_engine::trace::timed("host_apply_manifest", "", || self.apply_manifest())?;
        kani_engine::trace::timed("host_flush", "", || self.runtime.flush());
        let _ = self.pump_protocol_actions()?;
        let _ = self.runtime.take_manifest_changed();
        self.frame_dirty = true;
        kani_engine::trace::phase(
            "headless_loaded",
            &format!("objects={} diagnostics={}", self.objects, self.diagnostics),
        );
        Ok(())
    }

    /// Load QML source and reconcile the session against its manifest.
    pub fn load_str(&mut self, source: &str) -> Result<(), HostError> {
        self.release_protocol_bindings()?;
        self.runtime
            .load_str(source)
            .map_err(|err| HostError::Load(err.to_string()))?;
        self.refresh_metadata();
        kani_engine::trace::timed("host_apply_manifest", "", || self.apply_manifest())?;
        kani_engine::trace::timed("host_flush", "", || self.runtime.flush());
        let _ = self.pump_protocol_actions()?;
        let _ = self.runtime.take_manifest_changed();
        self.frame_dirty = true;
        kani_engine::trace::phase(
            "headless_loaded",
            &format!("objects={} diagnostics={}", self.objects, self.diagnostics),
        );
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
        self.scene_cache.retain(|id, _| live_ids.contains(id));
        self.frame_dirty = true;
        Ok(())
    }

    pub fn input_state(&self) -> &HostInputState {
        &self.input_state
    }

    /// Drain Wayland/compositor input events queued by the headless session
    /// and dispatch them into the QML window objects.
    pub fn route_pending_input(&mut self) -> usize {
        let events = self.session.backend_mut().state_mut().take_input_events();
        if events.is_empty() {
            return 0;
        }
        let mut surface_objects = BTreeMap::new();
        for record in self.session.windows() {
            if let (Some(surface), Some(object)) =
                (record.surface, self.window_objects.get(&record.id))
            {
                surface_objects.insert(surface, *object);
            }
        }
        let handled = route_input_events(
            &mut self.input_state,
            self.runtime.engine_mut(),
            &surface_objects,
            &events,
        );
        self.runtime.flush();
        if handled > 0 {
            self.frame_dirty = true;
        }
        handled
    }

    /// Inject a synthetic compositor event through the headless session and
    /// route any resulting pointer/touch/key input into QML immediately.
    pub fn send_input_event(&mut self, event: CompositorEvent) -> Vec<kani_wayland::Action> {
        let actions = self.session.inject_event(event);
        let _ = self.route_pending_input();
        actions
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

    /// Whether a live X11 worker is attached (production auto-connect or an
    /// explicit test/injectable connection).
    pub fn has_x11_live(&self) -> bool {
        self.x11_live.is_some()
    }

    pub fn x11_live_status(&self) -> Option<crate::x11_live::X11LiveStatus> {
        self.x11_live.as_ref().map(|worker| worker.status())
    }

    /// Start/replace a live X11 connection to `display` in a background
    /// thread. Production shells call this automatically when `DISPLAY` is
    /// set; tests can call it with a private mock server.
    pub fn start_x11_live(&mut self, display: impl Into<String>) -> bool {
        if let Some(mut old) = self.x11_live.take() {
            old.shutdown();
        }
        self.x11_live = Some(X11LiveController::from_display(
            display,
            X11LiveConfig::default(),
        ));
        true
    }

    /// Attach an injected transport for deterministic live-X11 tests.
    pub fn start_x11_live_transport(
        &mut self,
        transport: Box<dyn kani_wayland::x11::Transport>,
        live_config: X11LiveConfig,
    ) -> bool {
        if let Some(mut old) = self.x11_live.take() {
            old.shutdown();
        }
        self.x11_live = Some(X11LiveController::from_transport(transport, live_config));
        true
    }

    /// Attach an already-created controller (for host frontends).
    pub fn attach_x11_live(&mut self, controller: X11LiveController) {
        if let Some(mut old) = self.x11_live.take() {
            old.shutdown();
        }
        self.x11_live = Some(controller);
    }

    fn pump_x11_live(&mut self) -> usize {
        let Some(worker) = self.x11_live.as_mut() else {
            return 0;
        };
        let (events, _actions) = worker.pump(self.runtime.runtime_mut());
        if events > 0 {
            self.runtime.flush();
            self.frame_dirty = true;
        }
        events
    }

    /// Public pump for host loops that drive frames manually.
    pub fn poll_x11_live(&mut self) -> usize {
        self.pump_x11_live()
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
        self.reconcile_protocol_plan()
    }

    fn reconcile_protocol_plan(&mut self) -> Result<Vec<WindowId>, HostError> {
        let mut plan = self.plan.plan.clone();
        let protocol_plan: SessionPlan = self.protocol_contract.to_host_plan();
        for window in protocol_plan.windows {
            if !plan
                .windows
                .iter()
                .any(|existing| existing.key() == window.key())
            {
                plan.windows.push(window);
            }
        }
        self.session.set_screens(self.screens.clone());
        let ids = self.session.apply_plan(&plan)?;
        let live: std::collections::HashSet<WindowId> =
            self.session.windows().map(|record| record.id).collect();
        self.window_objects.retain(|id, _| live.contains(id));
        Ok(ids)
    }

    fn sync_protocol_window_objects(&mut self) {
        let bindings: Vec<(u64, ProtocolBinding)> = self
            .protocol_bindings
            .iter()
            .map(|(object, binding)| (*object, *binding))
            .collect();
        for (object, binding) in bindings {
            match binding {
                ProtocolBinding::Corner(corner) => {
                    let instance = corner.namespace();
                    if let Some(record) = self.session.windows().find(|record| {
                        record.config.role == WindowRole::ScreenCorner
                            && record.config.instance == instance
                    }) {
                        self.window_objects.insert(record.id, ObjectId(object));
                    }
                }
                ProtocolBinding::LockSurface(id) => {
                    let output = self
                        .protocol_contract
                        .lock()
                        .surface(id)
                        .and_then(|surface| surface.spec.output.clone());
                    if let Some(record) = self.session.windows().find(|record| {
                        record.config.role == WindowRole::SessionLock
                            && record.config.screen == output
                    }) {
                        self.window_objects.insert(record.id, ObjectId(object));
                    }
                }
                _ => {}
            }
        }
    }

    /// Release every runtime-owned protocol object (inhibitors, captures,
    /// locks, effects, corners and shortcuts). Used on reload and shutdown.
    pub fn release_protocol_bindings(&mut self) -> Result<(), HostError> {
        let bindings: Vec<(u64, ProtocolBinding)> = std::mem::take(&mut self.protocol_bindings)
            .into_iter()
            .collect();
        let mut plan_changed = false;
        for (_object, binding) in bindings {
            match binding {
                ProtocolBinding::LockSurface(_) => {
                    plan_changed = true;
                }
                ProtocolBinding::Capture(id) => {
                    let _ = self.protocol_contract.capture_mut().destroy_request(id);
                }
                ProtocolBinding::IdleInhibitor(id) => {
                    self.protocol_contract.protocols.idle_inhibit.destroy(id);
                }
                ProtocolBinding::IdleMonitor(id) => {
                    self.protocol_contract
                        .protocols
                        .idle_monitor
                        .destroy_notification(id);
                }
                ProtocolBinding::ShortcutInhibitor(id) => {
                    self.protocol_contract
                        .protocols
                        .shortcut_inhibit
                        .destroy(id);
                }
                ProtocolBinding::BackgroundEffect(id) => {
                    self.protocol_contract
                        .protocols
                        .background_effect
                        .destroy(id);
                }
                ProtocolBinding::GlobalShortcut(id) => {
                    let _ = self.protocol_contract.protocols.global_shortcuts.unbind(id);
                }
                ProtocolBinding::Corner(corner) => {
                    self.protocol_contract
                        .protocols
                        .screen_corners
                        .remove(corner);
                    plan_changed = true;
                }
            }
        }
        if self.protocol_contract.lock().phase().is_active() {
            if self
                .protocol_contract
                .lock_mut()
                .unlock_and_destroy()
                .is_err()
            {
                self.protocol_contract.lock_mut().finished();
            }
            plan_changed = true;
        }
        if plan_changed {
            let _ = self.reconcile_protocol_plan();
        }
        Ok(())
    }

    /// Route QML protocol actions into the headless session/protocol contract
    /// and feed protocol events back into QML properties/signals.
    pub fn pump_protocol_actions(&mut self) -> Result<Vec<WindowId>, HostError> {
        let actions = self.runtime.runtime_mut().wayland_take_actions();
        if actions.is_empty() {
            return Ok(Vec::new());
        }
        let mut events: Vec<WaylandProtocolEvent> = Vec::new();
        let mut plan_changed = false;
        for action in actions {
            match action {
                WaylandProtocolAction::ClipboardCopy { text, selection } => {
                    let kind = map_selection(selection);
                    let state = self.session.backend_mut().state_mut();
                    let _ = match selection {
                        ClipboardSelection::Clipboard => state.copy_to_clipboard(text, 0),
                        ClipboardSelection::Primary => state.set_primary_selection(text, 0),
                    };
                    let payload = state.clipboard().paste_text(kind).unwrap_or_default();
                    let mimes = state.clipboard().selection(kind).mime_types().to_vec();
                    let history: Vec<String> = state
                        .clipboard()
                        .history()
                        .iter()
                        .rev()
                        .filter_map(|entry| entry.content.text())
                        .collect();
                    events.push(WaylandProtocolEvent::Clipboard {
                        selection,
                        text: payload,
                        mime_types: mimes,
                        history,
                    });
                }
                WaylandProtocolAction::ClipboardClear { selection } => {
                    let kind = map_selection(selection);
                    self.session
                        .backend_mut()
                        .state_mut()
                        .clear_clipboard_selection(kind);
                    events.push(WaylandProtocolEvent::ClipboardCleared { selection });
                }
                WaylandProtocolAction::ClipboardReceive { selection } => {
                    let kind = map_selection(selection);
                    let state = self.session.backend_mut().state_mut();
                    let text = state.clipboard().paste_text(kind).unwrap_or_default();
                    let mimes = state.clipboard().selection(kind).mime_types().to_vec();
                    if !text.is_empty() || !mimes.is_empty() {
                        events.push(WaylandProtocolEvent::Clipboard {
                            selection,
                            text,
                            mime_types: mimes,
                            history: Vec::new(),
                        });
                    }
                }
                WaylandProtocolAction::ClipboardHistoryClear => {
                    self.session
                        .backend_mut()
                        .state_mut()
                        .clipboard_mut()
                        .clear_history();
                    events.push(WaylandProtocolEvent::ClipboardHistory {
                        entries: Vec::new(),
                    });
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
                        .session
                        .windows()
                        .find_map(|record| record.surface)
                        .unwrap_or(SurfaceId(1));
                    let state = self.session.backend_mut().state_mut();
                    state.enable_text_input(surface);
                    if let Some(surrounding) = surrounding {
                        state
                            .text_input_mut()
                            .set_surrounding_text(surrounding, cursor, anchor);
                    }
                    state.text_input_mut().set_content_type(hint, purpose);
                    if let Some([x, y, width, height]) = cursor_rect {
                        state.set_text_input_cursor_rectangle(Rect::new(
                            x as i32,
                            y as i32,
                            width.max(0.0) as i32,
                            height.max(0.0) as i32,
                        ));
                    }
                    state.drain_text_input_requests();
                }
                WaylandProtocolAction::TextInputUpdate {
                    surrounding,
                    cursor,
                    anchor,
                    cursor_rect,
                    hint,
                    purpose,
                } => {
                    let state = self.session.backend_mut().state_mut();
                    if let Some(surrounding) = surrounding {
                        state
                            .text_input_mut()
                            .set_surrounding_text(surrounding, cursor, anchor);
                    }
                    state.text_input_mut().set_content_type(hint, purpose);
                    if let Some([x, y, width, height]) = cursor_rect {
                        state.text_input_mut().set_cursor_rectangle(Rect::new(
                            x as i32,
                            y as i32,
                            width.max(0.0) as i32,
                            height.max(0.0) as i32,
                        ));
                    }
                    state.commit_text_input();
                    state.drain_text_input_requests();
                }
                WaylandProtocolAction::TextInputDisable => {
                    self.session.backend_mut().state_mut().disable_text_input();
                }
                WaylandProtocolAction::TextInputCommit => {
                    self.session.backend_mut().state_mut().commit_text_input();
                }
                WaylandProtocolAction::InputMethodPreedit {
                    text,
                    cursor_begin,
                    cursor_end,
                } => {
                    let state = self.session.backend_mut().state_mut();
                    state
                        .input_method_mut()
                        .set_preedit_string(text, cursor_begin, cursor_end);
                    state.drain_input_method_requests();
                }
                WaylandProtocolAction::InputMethodCommit { text } => {
                    let state = self.session.backend_mut().state_mut();
                    state.input_method_mut().commit_string(text);
                    state.drain_input_method_requests();
                }
                WaylandProtocolAction::InputMethodDeleteSurrounding { before, after } => {
                    let state = self.session.backend_mut().state_mut();
                    state
                        .input_method_mut()
                        .delete_surrounding_text(before, after);
                    state.drain_input_method_requests();
                }
                WaylandProtocolAction::SessionLock { locked, outputs } => {
                    if locked {
                        if !self.protocol_contract.lock().phase().is_active() {
                            let _ = self.protocol_contract.lock_mut().lock(1);
                        }
                        let outputs = if outputs.is_empty() {
                            self.screens
                                .iter()
                                .map(|screen| screen.name.clone())
                                .collect()
                        } else {
                            outputs
                        };
                        for output in outputs {
                            let already = self.protocol_contract.lock().surfaces().any(|surface| {
                                surface.spec.output.as_deref() == Some(output.as_str())
                            });
                            if already {
                                continue;
                            }
                            let (width, height) = self
                                .screens
                                .iter()
                                .find(|screen| screen.name == output)
                                .map(|screen| (screen.width, screen.height))
                                .unwrap_or((1920, 1080));
                            let _ = self.protocol_contract.lock_mut().create_surface(
                                kani_session::protocols::LockSurfaceSpec::new(
                                    Some(output),
                                    width,
                                    height,
                                ),
                            );
                            plan_changed = true;
                        }
                    } else {
                        if self.protocol_contract.lock().phase().is_active() {
                            if self
                                .protocol_contract
                                .lock_mut()
                                .unlock_and_destroy()
                                .is_err()
                            {
                                self.protocol_contract.lock_mut().finished();
                            }
                        }
                        self.protocol_bindings.retain(|_, binding| {
                            !matches!(binding, ProtocolBinding::LockSurface(_))
                        });
                        plan_changed = true;
                        events.push(WaylandProtocolEvent::SessionLock {
                            locked: false,
                            secure: false,
                            phase: "Finished".into(),
                            serial: None,
                        });
                    }
                }
                WaylandProtocolAction::SessionUnlock => {
                    if self.protocol_contract.lock().phase().is_active() {
                        if self
                            .protocol_contract
                            .lock_mut()
                            .unlock_and_destroy()
                            .is_err()
                        {
                            self.protocol_contract.lock_mut().finished();
                        }
                    }
                    self.protocol_bindings
                        .retain(|_, binding| !matches!(binding, ProtocolBinding::LockSurface(_)));
                    plan_changed = true;
                    events.push(WaylandProtocolEvent::SessionLock {
                        locked: false,
                        secure: false,
                        phase: "Finished".into(),
                        serial: None,
                    });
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
                    let mut lock_surface_id = None;
                    if let Some(ProtocolBinding::LockSurface(id)) =
                        self.protocol_bindings.get(&object).copied()
                    {
                        lock_surface_id = Some(id);
                    }
                    if lock_surface_id.is_none() {
                        let existing = self
                            .protocol_contract
                            .lock()
                            .surfaces()
                            .find(|surface| surface.spec.output == output)
                            .map(|surface| surface.id);
                        if let Some(id) = existing {
                            lock_surface_id = Some(id);
                        } else {
                            if !self.protocol_contract.lock().phase().is_active() {
                                let _ = self.protocol_contract.lock_mut().lock(1);
                            }
                            if let Ok(id) = self.protocol_contract.lock_mut().create_surface(
                                kani_session::protocols::LockSurfaceSpec::new(
                                    output.clone(),
                                    width,
                                    height,
                                ),
                            ) {
                                lock_surface_id = Some(id);
                                plan_changed = true;
                            }
                        }
                    }
                    if let Some(id) = lock_surface_id {
                        self.protocol_bindings
                            .insert(object, ProtocolBinding::LockSurface(id));
                        if configured {
                            let _ = self
                                .protocol_contract
                                .lock_mut()
                                .configure(id, 1, width, height);
                            let _ = self.protocol_contract.lock_mut().commit(id);
                            events.push(WaylandProtocolEvent::SessionLockSurface {
                                object,
                                width,
                                height,
                                configured: true,
                                visible: true,
                            });
                        }
                    }
                }
                WaylandProtocolAction::ScreencopyRequest {
                    object,
                    target,
                    live: _,
                    paint_cursor,
                    width,
                    height,
                } => {
                    if let Some(ProtocolBinding::Capture(old)) =
                        self.protocol_bindings.remove(&object)
                    {
                        let _ = self.protocol_contract.capture_mut().destroy_request(old);
                        let _ = self.protocol_contract.capture_mut().remove_request(old);
                    }
                    let (screen_w, screen_h, screen_name) = self
                        .screens
                        .first()
                        .map(|screen| (screen.width, screen.height, screen.name.clone()))
                        .unwrap_or((1920, 1080, "display".into()));
                    let target_name = target.clone().unwrap_or(screen_name);
                    let frame_w = width.filter(|w| *w > 0).unwrap_or(screen_w);
                    let frame_h = height.filter(|h| *h > 0).unwrap_or(screen_h);
                    // Headless: known screen names capture as outputs; any
                    // other target is recorded as a toplevel capture so the
                    // model distinguishes the source kinds.
                    let is_screen = self.screens.iter().any(|s| s.name == target_name);
                    let id = if is_screen {
                        self.protocol_contract.capture_mut().capture_output(
                            CaptureProtocol::WlrScreencopy,
                            target_name,
                            paint_cursor,
                            false,
                        )
                    } else {
                        self.protocol_contract.capture_mut().capture_toplevel(
                            CaptureProtocol::ExtImageCopy,
                            target_name,
                            false,
                        )
                    };
                    let _ =
                        self.protocol_contract
                            .capture_mut()
                            .handle_event(CaptureEvent::Buffer {
                                request: id,
                                width: frame_w,
                                height: frame_h,
                                stride: frame_w.saturating_mul(4),
                                format: 0,
                            });
                    let _ =
                        self.protocol_contract
                            .capture_mut()
                            .handle_event(CaptureEvent::Ready {
                                request: id,
                                timestamp_mhz: 1,
                            });
                    self.protocol_bindings
                        .insert(object, ProtocolBinding::Capture(id));
                    events.push(WaylandProtocolEvent::ScreencopyFrame {
                        object,
                        width: frame_w,
                        height: frame_h,
                        has_content: true,
                        stopped: false,
                    });
                }
                WaylandProtocolAction::ScreencopyStop { object } => {
                    if let Some(ProtocolBinding::Capture(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        let _ = self.protocol_contract.capture_mut().destroy_request(id);
                        let _ = self.protocol_contract.capture_mut().remove_request(id);
                    }
                    events.push(WaylandProtocolEvent::ScreencopyFrame {
                        object,
                        width: 0,
                        height: 0,
                        has_content: false,
                        stopped: true,
                    });
                }
                WaylandProtocolAction::IdleInhibit {
                    object,
                    surface: _,
                    active,
                    reason,
                } => {
                    if let Some(ProtocolBinding::IdleInhibitor(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        self.protocol_contract.protocols.idle_inhibit.destroy(id);
                    }
                    if active {
                        let id = self
                            .protocol_contract
                            .protocols
                            .idle_inhibit
                            .create(None, reason);
                        self.protocol_bindings
                            .insert(object, ProtocolBinding::IdleInhibitor(id));
                    }
                }
                WaylandProtocolAction::IdleMonitor {
                    object,
                    timeout_ms,
                    enabled,
                } => {
                    if let Some(ProtocolBinding::IdleMonitor(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        self.protocol_contract
                            .protocols
                            .idle_monitor
                            .destroy_notification(id);
                    }
                    if enabled && timeout_ms > 0 {
                        let id = self
                            .protocol_contract
                            .protocols
                            .idle_monitor
                            .create_notification(None, timeout_ms);
                        self.protocol_bindings
                            .insert(object, ProtocolBinding::IdleMonitor(id));
                    }
                }
                WaylandProtocolAction::IdleMonitorDestroy { object } => {
                    if let Some(ProtocolBinding::IdleMonitor(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        self.protocol_contract
                            .protocols
                            .idle_monitor
                            .destroy_notification(id);
                    }
                }
                WaylandProtocolAction::ShortcutInhibit {
                    object,
                    surface,
                    active,
                } => {
                    if let Some(ProtocolBinding::ShortcutInhibitor(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        self.protocol_contract
                            .protocols
                            .shortcut_inhibit
                            .destroy(id);
                    }
                    if active {
                        let surface_id = SurfaceId(surface.unwrap_or(object).max(1));
                        if let Ok(id) = self
                            .protocol_contract
                            .protocols
                            .shortcut_inhibit
                            .inhibit(None, surface_id)
                        {
                            self.protocol_bindings
                                .insert(object, ProtocolBinding::ShortcutInhibitor(id));
                        }
                    }
                }
                WaylandProtocolAction::BackgroundEffect {
                    object,
                    surface,
                    enabled,
                    blur_rects,
                } => {
                    if let Some(ProtocolBinding::BackgroundEffect(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        self.protocol_contract
                            .protocols
                            .background_effect
                            .destroy(id);
                    }
                    if enabled || !blur_rects.is_empty() {
                        self.protocol_contract
                            .protocols
                            .background_effect
                            .set_capabilities(BackgroundEffectCapabilities { blur: true });
                        let surface_id = SurfaceId(surface.unwrap_or(object).max(1));
                        let id = self
                            .protocol_contract
                            .protocols
                            .background_effect
                            .create_effect(surface_id);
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
                            let _ = self
                                .protocol_contract
                                .protocols
                                .background_effect
                                .set_blur_region(id, Some(InputRegion::from_rects(rects)));
                        }
                        self.protocol_bindings
                            .insert(object, ProtocolBinding::BackgroundEffect(id));
                    }
                }
                WaylandProtocolAction::BackgroundEffectDestroyed { object } => {
                    if let Some(ProtocolBinding::BackgroundEffect(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        self.protocol_contract
                            .protocols
                            .background_effect
                            .destroy(id);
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
                        if let Some(screen) = self.screens.first() {
                            spec = spec.with_output(screen.name.clone());
                        }
                        self.protocol_contract.protocols.screen_corners.set(spec);
                        self.protocol_bindings
                            .insert(object, ProtocolBinding::Corner(corner));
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
                    if let Some(ProtocolBinding::GlobalShortcut(id)) =
                        self.protocol_bindings.remove(&object)
                    {
                        let _ = self.protocol_contract.protocols.global_shortcuts.unbind(id);
                    }
                    if let Ok(id) = self.protocol_contract.protocols.global_shortcuts.bind(
                        name,
                        description,
                        trigger,
                        None,
                    ) {
                        let _ = self.protocol_contract.protocols.global_shortcuts.bound(id);
                        self.protocol_bindings
                            .insert(object, ProtocolBinding::GlobalShortcut(id));
                    }
                }
                WaylandProtocolAction::GlobalShortcutUnbind { object, name } => {
                    let binding = self.protocol_bindings.remove(&object).or_else(|| {
                        self.protocol_contract
                            .protocols
                            .global_shortcuts
                            .shortcut_by_name(&name)
                            .map(|shortcut| ProtocolBinding::GlobalShortcut(shortcut.id))
                    });
                    if let Some(ProtocolBinding::GlobalShortcut(id)) = binding {
                        let _ = self.protocol_contract.protocols.global_shortcuts.unbind(id);
                    }
                }
                WaylandProtocolAction::GlobalShortcutState {
                    object,
                    name,
                    pressed,
                } => {
                    let id = match self.protocol_bindings.get(&object).copied() {
                        Some(ProtocolBinding::GlobalShortcut(id)) => Some(id),
                        _ => self
                            .protocol_contract
                            .protocols
                            .global_shortcuts
                            .shortcut_by_name(&name)
                            .map(|shortcut| shortcut.id),
                    };
                    if let Some(id) = id {
                        if pressed {
                            let _ = self
                                .protocol_contract
                                .protocols
                                .global_shortcuts
                                .pressed(id, 0);
                        } else {
                            let _ = self
                                .protocol_contract
                                .protocols
                                .global_shortcuts
                                .released(id, 0);
                        }
                    }
                }
                WaylandProtocolAction::ToplevelActivate { .. }
                | WaylandProtocolAction::ToplevelClose { .. }
                | WaylandProtocolAction::WindowSetActivate { .. }
                | WaylandProtocolAction::WindowSetDeactivate { .. } => {}
            }
        }
        // Headless compositor: once every lock surface has been configured
        // and committed, confirm the lock with its serial.
        if self.protocol_contract.lock().phase().is_active()
            && self.protocol_contract.lock().all_surfaces_ready()
        {
            let serial = self.protocol_contract.lock().lock_serial().unwrap_or(1);
            if self.protocol_contract.lock_mut().locked(serial).is_ok() {
                events.push(WaylandProtocolEvent::SessionLock {
                    locked: true,
                    secure: true,
                    phase: "Locked".into(),
                    serial: Some(serial),
                });
            }
        }
        let ids = if plan_changed {
            let ids = self.reconcile_protocol_plan()?;
            self.sync_protocol_window_objects();
            ids
        } else {
            Vec::new()
        };
        if !events.is_empty() {
            let runtime = self.runtime.runtime_mut();
            for event in events {
                runtime.apply_wayland_protocol_event(event);
            }
            self.runtime.flush();
        }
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
        self.pump_x11_live();
        self.runtime.tick(dt_ms);
        self.runtime.flush();
        if self.runtime.take_manifest_changed() {
            self.refresh_metadata();
            let _ = self.apply_manifest();
        }
        let _ = self.pump_protocol_actions();
        self.pump_x11_live();
        self.ticks += 1;
        if self.runtime.take_frame_dirty() {
            self.frame_dirty = true;
        }
        self.present_frame();
    }

    /// Tick using dirty/present scheduling: only dirty visible windows get a
    /// frame callback request in this pass. Clean idle ticks do no present work.
    pub fn tick_dirty(&mut self, dt_ms: f64) {
        self.pump_x11_live();
        let routed = self.route_pending_input();
        self.runtime.tick(dt_ms);
        self.runtime.flush();
        if self.runtime.take_manifest_changed() {
            self.refresh_metadata();
            let _ = self.apply_manifest();
        }
        let _ = self.pump_protocol_actions();
        self.ticks += 1;
        if routed > 0 || self.runtime.take_frame_dirty() {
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

    /// Number of per-window scenes rebuilt by offscreen renders so far.
    pub fn scenes_built(&self) -> u64 {
        self.scenes_built
    }

    /// Number of offscreen renders served from the scene cache so far.
    pub fn scenes_reused(&self) -> u64 {
        self.scenes_reused
    }

    /// Drop every cached offscreen scene (next render rebuilds all).
    pub fn invalidate_scene_cache(&mut self) {
        self.scene_cache.clear();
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

    /// Run `ticks` deterministic steps of 16 ms each, presenting only
    /// windows whose visual state changed (idle ticks present nothing).
    pub fn run_ticks(&mut self, ticks: u32) {
        kani_engine::trace::timed("headless_ticks", &format!("ticks={ticks}"), || {
            for _ in 0..ticks {
                self.tick_dirty(16.0);
            }
        });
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
            let _ = self
                .session
                .inject_event(CompositorEvent::FrameDone { surface });
        }
    }

    /// Snapshot the scene of one session window.
    pub fn window_scene(&self, window: WindowId) -> Option<(Scene, Vec<String>)> {
        let object = *self.window_objects.get(&window)?;
        let record = self.session.window(window)?;
        let (width, height, _) = window_render_size(record, &self.screens);
        Some(
            self.runtime
                .window_scene(object, Some(width as f32), Some(height as f32)),
        )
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
        // Per-window cache hits below decide reuse by scene revision, so no
        // global frame-dirty early-out is needed: unchanged windows skip
        // both the scene build and the GPU upload.
        // Drop renderers for windows that no longer exist (reloads) so GPU
        // resources and shared layer pool references stay bounded.
        let live_ids: std::collections::HashSet<WindowId> =
            self.session.windows().map(|record| record.id).collect();
        self.renderers.retain(|id, _| live_ids.contains(id));
        self.registered_fonts.retain(|id, _| live_ids.contains(id));
        self.scene_cache.retain(|id, _| live_ids.contains(id));

        let gpu = match &self.gpu {
            Some(gpu) => gpu.clone(),
            None => {
                let created = kani_engine::trace::timed("gpu_shared_new", "", || GpuShared::new())?;
                self.gpu = Some(created.clone());
                created
            }
        };
        let loaded_fonts = self.runtime.runtime().loaded_fonts();
        let revision = self.runtime.scene_revision();
        for (window, object, logical_width, logical_height, scale) in
            candidates.into_iter().take(max_windows)
        {
            let (physical_width, physical_height) =
                resolve_physical_size(logical_width, logical_height, scale);
            let (render_width, render_height) =
                scale_to_box(physical_width, physical_height, max_dimension.max(1));
            // Reuse the cached scene when the runtime revision has not
            // moved since it was built; rebuild only on visual changes.
            let cached = self.scene_cache.get(&window).and_then(|entry| {
                (entry.revision == revision
                    && entry.render_width == render_width
                    && entry.render_height == render_height)
                    .then(|| entry.scene.clone())
            });
            let (scene, cache_hit) = match cached {
                Some(scene) => {
                    self.scenes_reused += 1;
                    (scene, true)
                }
                None => {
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
                    self.scenes_built += 1;
                    self.scene_cache.insert(
                        window,
                        CachedScene {
                            revision,
                            render_width,
                            render_height,
                            scene: scene.clone(),
                        },
                    );
                    (scene, false)
                }
            };
            if !self.renderers.contains_key(&window) {
                let created =
                    Renderer::new_headless_with_shared(&gpu, render_width, render_height)?;
                self.renderers.insert(window, created);
            }
            let target = self.renderers.get_mut(&window).expect("renderer inserted");
            {
                let seen = self.registered_fonts.entry(window).or_default();
                for (key, bytes) in &loaded_fonts {
                    let signature = (key.clone(), bytes.len());
                    if seen.insert(signature) {
                        target.register_font_data(bytes.clone());
                    }
                }
            }
            if target.size() != Some((render_width, render_height)) {
                target.resize(render_width, render_height)?;
            }
            // A cache hit with an unchanged scene needs no GPU re-upload:
            // render_if_dirty returns None and the window counts as skipped.
            let stats = if cache_hit {
                target.render_if_dirty(&scene)?
            } else {
                target.mark_frame_dirty();
                Some(target.render(&scene)?)
            };
            let Some(stats) = stats else {
                continue;
            };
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
            scenes_built: self.scenes_built,
            scenes_reused: self.scenes_reused,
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

    /// Mutable offscreen renderer for one window (for tests/inspection).
    pub fn renderer_mut(&mut self, window: WindowId) -> Option<&mut Renderer> {
        self.renderers.get_mut(&window)
    }

    /// Shut down every surface and popup cleanly.
    pub fn shutdown(&mut self) -> Result<(), HostError> {
        if let Some(mut worker) = self.x11_live.take() {
            worker.shutdown();
        }
        self.release_protocol_bindings()?;
        self.session.shutdown()?;
        self.renderers.clear();
        self.scene_cache.clear();
        self.registered_fonts.clear();
        if let Some(gpu) = &self.gpu {
            gpu.set_layer_pool_limits(0, 0);
        }
        Ok(())
    }
}

fn map_selection(selection: ClipboardSelection) -> kani_wayland::SelectionKind {
    match selection {
        ClipboardSelection::Clipboard => kani_wayland::SelectionKind::Clipboard,
        ClipboardSelection::Primary => kani_wayland::SelectionKind::Primary,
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
