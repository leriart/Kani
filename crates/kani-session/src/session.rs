//! Headless session manager: owns logical windows per output, drives a
//! [`WindowBackend`], expands plans, reconciles reloads/hotplug/Game Mode and
//! tracks popups and frame callbacks.

use std::collections::{BTreeMap, BTreeSet};

use kani_shell::window::{Gravity, PopupSpec as ShellPopupSpec, PopupWindow};
use kani_wayland::{
    Action, Anchors, CompositorEvent, EventLoop, InputRegion, KeyboardInteractivity, Layer,
    PopupId, PopupSpec, StateConfig, StateError, SurfaceId, SurfacePhase, WindowSpec,
};

use crate::backend::{BackendError, WindowBackend};
use crate::convert::popup_spec_from_shell;
use crate::model::{ScreenInfo, SessionPlan, WindowConfig, WindowKey, WindowRole};

/// Stable logical identifier of a session window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(pub u64);

impl WindowId {
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Errors produced by session operations.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionError {
    UnknownWindow(WindowId),
    UnknownPopup(PopupId),
    UnknownScreen(String),
    DuplicateWindow(WindowKey),
    WindowNotMapped(WindowId),
    PopupRequiresParent,
    InvalidConfig(String),
    Backend(BackendError),
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionError::UnknownWindow(id) => write!(f, "unknown window {}", id.0),
            SessionError::UnknownPopup(id) => write!(f, "unknown popup {}", id.0),
            SessionError::UnknownScreen(name) => write!(f, "unknown screen {name}"),
            SessionError::DuplicateWindow(key) => {
                write!(f, "duplicate window key {key:?}")
            }
            SessionError::WindowNotMapped(id) => {
                write!(f, "window {} has no mapped surface", id.0)
            }
            SessionError::PopupRequiresParent => {
                write!(f, "popup surfaces must be opened with open_popup")
            }
            SessionError::InvalidConfig(message) => write!(f, "invalid window config: {message}"),
            SessionError::Backend(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for SessionError {}

impl From<BackendError> for SessionError {
    fn from(value: BackendError) -> Self {
        SessionError::Backend(value)
    }
}

impl From<StateError> for SessionError {
    fn from(value: StateError) -> Self {
        SessionError::Backend(BackendError::State(value))
    }
}

/// State of one session window (logical record + platform surface id).
#[derive(Debug, Clone, PartialEq)]
pub struct WindowRecord {
    pub id: WindowId,
    pub key: WindowKey,
    pub config: WindowConfig,
    /// Last spec pushed to the backend (output/scale resolved).
    pub spec: WindowSpec,
    /// Live `wl_surface` slot in the backend, if mapped.
    pub surface: Option<SurfaceId>,
    pub input_region: InputRegion,
    /// Effective visibility after fullscreen/Game Mode gates.
    pub visible: bool,
    /// Animation work paused (wallpaper/visualizer under fullscreen/Game Mode).
    pub paused: bool,
    pub frames_presented: u64,
    /// Content changed since the last presented frame.
    pub dirty: bool,
    /// A frame callback request is currently outstanding.
    pub frame_pending: bool,
}

impl WindowRecord {
    pub fn is_mapped(&self) -> bool {
        self.surface.is_some()
    }

    pub fn is_click_through(&self) -> bool {
        self.input_region.is_empty()
    }
}

/// Request to open an xdg popup attached to a mapped parent window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupRequest {
    pub parent: WindowId,
    pub namespace: String,
    pub width: u32,
    pub height: u32,
    pub anchor_x: i32,
    pub anchor_y: i32,
    pub anchor_width: u32,
    pub anchor_height: u32,
    pub anchor_gravity: Gravity,
    pub popup_gravity: Gravity,
    pub offset_x: i32,
    pub offset_y: i32,
    pub grab: bool,
    pub focusable: bool,
    pub visible: bool,
}

impl PopupRequest {
    pub fn new(parent: WindowId, width: u32, height: u32) -> Self {
        Self {
            parent,
            namespace: "popup".to_string(),
            width,
            height,
            anchor_x: 0,
            anchor_y: 0,
            anchor_width: 0,
            anchor_height: 0,
            anchor_gravity: Gravity::None,
            popup_gravity: Gravity::None,
            offset_x: 0,
            offset_y: 0,
            grab: false,
            focusable: true,
            visible: true,
        }
    }

    pub fn anchor_rect(mut self, x: i32, y: i32, width: u32, height: u32) -> Self {
        self.anchor_x = x;
        self.anchor_y = y;
        self.anchor_width = width;
        self.anchor_height = height;
        self
    }

    pub fn offset(mut self, x: i32, y: i32) -> Self {
        self.offset_x = x;
        self.offset_y = y;
        self
    }

    pub fn gravity(mut self, anchor: Gravity, popup: Gravity) -> Self {
        self.anchor_gravity = anchor;
        self.popup_gravity = popup;
        self
    }

    pub fn grab(mut self, grab: bool) -> Self {
        self.grab = grab;
        self
    }

    pub fn namespace(mut self, namespace: impl Into<String>) -> Self {
        self.namespace = namespace.into();
        self
    }

    /// Build a request from a `kani_shell::PopupWindow` model.
    pub fn from_shell_window(parent: WindowId, popup: &PopupWindow) -> Self {
        Self::from_shell_spec(parent, &popup.spec).namespace(popup.namespace.clone())
    }

    pub fn from_shell_spec(parent: WindowId, spec: &ShellPopupSpec) -> Self {
        Self {
            parent,
            namespace: "popup".to_string(),
            width: spec.width,
            height: spec.height,
            anchor_x: spec.anchor_x,
            anchor_y: spec.anchor_y,
            anchor_width: spec.anchor_width,
            anchor_height: spec.anchor_height,
            anchor_gravity: spec.anchor_gravity,
            popup_gravity: spec.popup_gravity,
            offset_x: spec.offset_x,
            offset_y: spec.offset_y,
            grab: spec.grab,
            focusable: spec.focusable,
            visible: spec.visible,
        }
    }

    pub fn shell_spec(&self) -> ShellPopupSpec {
        ShellPopupSpec {
            anchor_x: self.anchor_x,
            anchor_y: self.anchor_y,
            anchor_width: self.anchor_width,
            anchor_height: self.anchor_height,
            anchor_gravity: self.anchor_gravity,
            popup_gravity: self.popup_gravity,
            offset_x: self.offset_x,
            offset_y: self.offset_y,
            width: self.width,
            height: self.height,
            focusable: self.focusable,
            visible: self.visible,
            grab: self.grab,
        }
    }

    /// Conversion to the platform popup spec parented to `parent_surface`.
    pub fn to_wayland_spec(&self, parent_surface: SurfaceId) -> PopupSpec {
        popup_spec_from_shell(parent_surface, &self.shell_spec())
    }
}

/// Session record of a live popup.
#[derive(Debug, Clone, PartialEq)]
pub struct PopupRecord {
    pub id: PopupId,
    pub parent: WindowId,
    pub parent_surface: SurfaceId,
    pub namespace: String,
    pub request: PopupRequest,
    pub spec: PopupSpec,
}

/// Injected fullscreen / Game Mode state used by the pause and hide rules.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PresentationState {
    /// Output connector names currently covered by a fullscreen window.
    pub fullscreen_outputs: BTreeSet<String>,
    /// Global Game Mode switch.
    pub game_mode: bool,
}

/// Session-wide counters for tests and telemetry.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SessionStats {
    pub surfaces_created: u64,
    pub surfaces_reloaded: u64,
    pub surfaces_destroyed: u64,
    pub popups_created: u64,
    pub popups_closed: u64,
    pub frames_presented: u64,
}

/// Policy when an output disappears.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenRemovalPolicy {
    /// Close all windows and popups on the removed output.
    RemoveWindows,
    /// Move windows to another existing output before removing the screen.
    MoveTo(String),
}

/// Frontend-facing query trait for driving surface ids/work without depending
/// on the concrete backend or any renderer.
pub trait SessionDaemon {
    fn screen_names(&self) -> Vec<String>;
    fn window_surface(&self, window: WindowId) -> Option<SurfaceId>;
    fn frame_count(&self, window: WindowId) -> u64;
    fn popup_count(&self) -> usize;
}

/// Headless/injected session manager.
pub struct Session<B: WindowBackend = EventLoop> {
    backend: B,
    screens: BTreeMap<String, ScreenInfo>,
    windows: BTreeMap<WindowId, WindowRecord>,
    keys: BTreeMap<WindowKey, WindowId>,
    popups: BTreeMap<PopupId, PopupRecord>,
    presentation: PresentationState,
    stats: SessionStats,
    next_window_id: u64,
    focused_window: Option<WindowId>,
    focused_popup: Option<PopupId>,
}

impl Session<EventLoop> {
    /// Create a fully headless session backed by an `EventLoop`.
    pub fn headless() -> Self {
        Self::new(EventLoop::new())
    }

    /// Create a headless session with a custom state configuration.
    pub fn headless_with_config(config: StateConfig) -> Self {
        Self::new(EventLoop::with_config(config))
    }
}

impl<B: WindowBackend> Default for Session<B>
where
    B: Default,
{
    fn default() -> Self {
        Self::new(B::default())
    }
}

impl<B: WindowBackend> Session<B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            screens: BTreeMap::new(),
            windows: BTreeMap::new(),
            keys: BTreeMap::new(),
            popups: BTreeMap::new(),
            presentation: PresentationState::default(),
            stats: SessionStats::default(),
            next_window_id: 1,
            focused_window: None,
            focused_popup: None,
        }
    }

    /// Window that last received compositor keyboard focus (via injected
    /// `KeyboardEnter` events in the headless backend).
    pub fn focused_window(&self) -> Option<WindowId> {
        self.focused_window
    }

    /// Popup that last received keyboard focus.
    pub fn focused_popup(&self) -> Option<PopupId> {
        self.focused_popup
    }

    /// Mark a window's content dirty so the next present schedules a frame.
    pub fn mark_dirty(&mut self, window: WindowId) -> Result<(), SessionError> {
        let record = self
            .windows
            .get_mut(&window)
            .ok_or(SessionError::UnknownWindow(window))?;
        record.dirty = true;
        Ok(())
    }

    /// Windows marked dirty since their last presented frame.
    pub fn dirty_windows(&self) -> Vec<WindowId> {
        self.windows
            .values()
            .filter(|record| record.dirty && record.visible && record.surface.is_some())
            .map(|record| record.id)
            .collect()
    }

    /// Schedule a frame callback for a dirty window.
    ///
    /// Returns `true` when a frame callback request was emitted. Clean windows
    /// are skipped unless `force` is requested via [`Session::present_window`].
    pub fn schedule_present(&mut self, window: WindowId) -> Result<bool, SessionError> {
        let record = self
            .windows
            .get(&window)
            .ok_or(SessionError::UnknownWindow(window))?;
        if !record.dirty {
            return Ok(false);
        }
        self.present_window(window)
    }

    /// Request a frame callback for a window regardless of its dirty flag.
    pub fn present_window(&mut self, window: WindowId) -> Result<bool, SessionError> {
        let surface = self
            .windows
            .get(&window)
            .ok_or(SessionError::UnknownWindow(window))?
            .surface
            .ok_or(SessionError::WindowNotMapped(window))?;
        let requested = self.backend.request_frame(surface)?;
        if let Some(record) = self.windows.get_mut(&window) {
            if requested {
                record.frame_pending = true;
            }
        }
        Ok(requested)
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    pub fn stats(&self) -> &SessionStats {
        &self.stats
    }

    pub fn presentation(&self) -> &PresentationState {
        &self.presentation
    }

    pub fn screen(&self, name: &str) -> Option<&ScreenInfo> {
        self.screens.get(name)
    }

    pub fn screens(&self) -> impl Iterator<Item = &ScreenInfo> {
        self.screens.values()
    }

    pub fn add_screen(&mut self, screen: ScreenInfo) {
        self.screens.insert(screen.name.clone(), screen);
    }

    pub fn set_screens(&mut self, screens: impl IntoIterator<Item = ScreenInfo>) {
        self.screens = screens
            .into_iter()
            .map(|screen| (screen.name.clone(), screen))
            .collect();
    }

    /// Update one screen's scale and reload all windows assigned to it.
    pub fn set_screen_scale(&mut self, name: &str, scale: f32) -> Result<(), SessionError> {
        let screen = self
            .screens
            .get_mut(name)
            .ok_or_else(|| SessionError::UnknownScreen(name.to_string()))?;
        screen.scale = scale;
        let ids: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|(_, record)| record.config.screen.as_deref() == Some(name))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.sync_window(id)?;
        }
        Ok(())
    }

    /// Update logical geometry/metadata of a screen. Explicit window sizes are
    /// reconciled through the caller's next plan; scale and output changes
    /// take effect immediately on the next `sync_window`/`reconcile`.
    pub fn update_screen(&mut self, screen: ScreenInfo) {
        self.screens.insert(screen.name.clone(), screen);
    }

    /// Remove an output following `policy` (close its windows or move them).
    pub fn remove_screen(
        &mut self,
        name: &str,
        policy: ScreenRemovalPolicy,
    ) -> Result<Vec<WindowId>, SessionError> {
        if !self.screens.contains_key(name) {
            return Err(SessionError::UnknownScreen(name.to_string()));
        }
        let affected: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|(_, record)| record.config.screen.as_deref() == Some(name))
            .map(|(id, _)| *id)
            .collect();
        match policy {
            ScreenRemovalPolicy::RemoveWindows => {
                for id in &affected {
                    self.remove_window(*id)?;
                }
            }
            ScreenRemovalPolicy::MoveTo(target) => {
                if target == name {
                    return Err(SessionError::InvalidConfig(
                        "cannot move windows to the removed screen".to_string(),
                    ));
                }
                if !self.screens.contains_key(&target) {
                    return Err(SessionError::UnknownScreen(target));
                }
                for id in &affected {
                    let old_key = self
                        .windows
                        .get(id)
                        .ok_or(SessionError::UnknownWindow(*id))?
                        .key
                        .clone();
                    let new_key = WindowKey {
                        role: old_key.role,
                        screen: Some(target.clone()),
                        instance: old_key.instance.clone(),
                    };
                    if let Some(existing) = self.keys.get(&new_key) {
                        if existing != id {
                            // The destination already owns a window with the
                            // same role/instance (e.g. its own bar): keep the
                            // destination window and close the duplicate.
                            self.remove_window(*id)?;
                            continue;
                        }
                    }
                    self.move_window(*id, &target)?;
                }
            }
        }
        self.screens.remove(name);
        if self.presentation.fullscreen_outputs.remove(name) {
            self.reconcile()?;
        }
        Ok(affected)
    }

    /// Move a window to a different screen, updating its key, output and scale.
    pub fn move_window(&mut self, id: WindowId, target: &str) -> Result<(), SessionError> {
        if !self.screens.contains_key(target) {
            return Err(SessionError::UnknownScreen(target.to_string()));
        }
        let old_key = self
            .windows
            .get(&id)
            .ok_or(SessionError::UnknownWindow(id))?
            .key
            .clone();
        if old_key.screen.as_deref() == Some(target) {
            return Ok(());
        }
        let new_key = WindowKey {
            role: old_key.role,
            screen: Some(target.to_string()),
            instance: old_key.instance.clone(),
        };
        if let Some(existing) = self.keys.get(&new_key) {
            if *existing != id {
                return Err(SessionError::DuplicateWindow(new_key));
            }
        }
        self.keys.remove(&old_key);
        self.keys.insert(new_key.clone(), id);
        let record = self.windows.get_mut(&id).unwrap();
        record.key = new_key;
        record.config.screen = Some(target.to_string());
        self.sync_window(id)
    }

    pub fn window(&self, id: WindowId) -> Option<&WindowRecord> {
        self.windows.get(&id)
    }

    pub fn windows(&self) -> impl Iterator<Item = &WindowRecord> {
        self.windows.values()
    }

    pub fn window_by_key(&self, key: &WindowKey) -> Option<&WindowRecord> {
        self.keys
            .get(key)
            .and_then(|id| self.windows.get(id))
    }

    pub fn surface_id(&self, id: WindowId) -> Option<SurfaceId> {
        self.windows.get(&id).and_then(|record| record.surface)
    }

    pub fn window_for_surface(&self, surface: SurfaceId) -> Option<WindowId> {
        self.windows
            .iter()
            .find(|(_, record)| record.surface == Some(surface))
            .map(|(id, _)| *id)
    }

    pub fn popup(&self, id: PopupId) -> Option<&PopupRecord> {
        self.popups.get(&id)
    }

    pub fn popups(&self) -> impl Iterator<Item = &PopupRecord> {
        self.popups.values()
    }

    pub fn popup_count(&self) -> usize {
        self.popups.len()
    }

    /// Window that owns `popup`.
    pub fn window_for_popup(&self, popup: PopupId) -> Option<WindowId> {
        self.popups.get(&popup).map(|record| record.parent)
    }

    /// Open popups attached to `parent`.
    pub fn popups_for_parent(&self, parent: WindowId) -> Vec<PopupId> {
        self.popups
            .values()
            .filter(|record| record.parent == parent)
            .map(|record| record.id)
            .collect()
    }

    fn allocate_window_id(&mut self) -> WindowId {
        let id = WindowId(self.next_window_id);
        self.next_window_id += 1;
        id
    }

    /// Add a logical window and create its backend surface when visible.
    pub fn add_window(&mut self, config: WindowConfig) -> Result<WindowId, SessionError> {
        if config.role == WindowRole::Popup {
            return Err(SessionError::PopupRequiresParent);
        }
        let key = config.key();
        if self.keys.contains_key(&key) {
            return Err(SessionError::DuplicateWindow(key));
        }
        if let Some(screen) = config.screen.as_deref() {
            if !self.screens.contains_key(screen) {
                return Err(SessionError::UnknownScreen(screen.to_string()));
            }
        }
        let id = self.allocate_window_id();
        let screen = config
            .screen
            .as_deref()
            .and_then(|name| self.screens.get(name))
            .cloned();
        let spec = config.to_wayland_spec(screen.as_ref());
        let input_region = config.effective_input_region();
        self.keys.insert(key.clone(), id);
        self.windows.insert(
            id,
            WindowRecord {
                id,
                key,
                config,
                spec,
                surface: None,
                input_region,
                visible: false,
                paused: false,
                frames_presented: 0,
                dirty: true,
                frame_pending: false,
            },
        );
        if let Err(err) = self.sync_window(id) {
            self.windows.remove(&id);
            self.keys.retain(|_, value| *value != id);
            return Err(err);
        }
        Ok(id)
    }

    /// Add a window described directly by a platform `WindowSpec`.
    pub fn add_spec(
        &mut self,
        role: WindowRole,
        spec: &WindowSpec,
    ) -> Result<WindowId, SessionError> {
        self.add_window(WindowConfig::from_wayland_spec(role, spec))
    }

    /// Replace a window's config, reloading/recreating its surface as needed.
    pub fn update_window(&mut self, id: WindowId, config: WindowConfig) -> Result<(), SessionError> {
        if config.role == WindowRole::Popup {
            return Err(SessionError::PopupRequiresParent);
        }
        let old_key = self
            .windows
            .get(&id)
            .ok_or(SessionError::UnknownWindow(id))?
            .key
            .clone();
        if let Some(screen) = config.screen.as_deref() {
            if !self.screens.contains_key(screen) {
                return Err(SessionError::UnknownScreen(screen.to_string()));
            }
        }
        let new_key = config.key();
        if new_key != old_key {
            if let Some(existing) = self.keys.get(&new_key) {
                if *existing != id {
                    return Err(SessionError::DuplicateWindow(new_key));
                }
            }
            self.keys.remove(&old_key);
            self.keys.insert(new_key.clone(), id);
            let record = self.windows.get_mut(&id).unwrap();
            record.key = new_key;
        }
        self.windows.get_mut(&id).unwrap().config = config;
        self.sync_window(id)
    }

    /// Replace a window's spec from raw platform spec data.
    pub fn update_spec(&mut self, id: WindowId, spec: &WindowSpec) -> Result<(), SessionError> {
        let role = self
            .windows
            .get(&id)
            .ok_or(SessionError::UnknownWindow(id))?
            .config
            .role;
        let mut config = WindowConfig::from_wayland_spec(role, spec);
        if let Some(old) = self.windows.get(&id) {
            config.instance = old.config.instance.clone();
        }
        self.update_window(id, config)
    }

    /// Remove a window, closing its popups and backend surface.
    pub fn remove_window(&mut self, id: WindowId) -> Result<(), SessionError> {
        let record = self
            .windows
            .get(&id)
            .ok_or(SessionError::UnknownWindow(id))?
            .clone();
        self.close_popups_for_parent(id)?;
        if let Some(surface) = record.surface {
            self.backend.close_surface(surface)?;
            self.stats.surfaces_destroyed += 1;
            let _ = self.backend.discard_surface(surface);
        }
        self.keys.remove(&record.key);
        self.windows.remove(&id);
        if self.focused_window == Some(id) {
            self.focused_window = None;
        }
        Ok(())
    }

    /// Reconcile the session against a desired plan.
    ///
    /// Windows with matching keys are updated in place (or reloaded through
    /// the surface pool); new keys are created; keys missing from the plan
    /// are closed.  Applying the same plan twice is a no-op.
    pub fn apply_plan(&mut self, plan: &SessionPlan) -> Result<Vec<WindowId>, SessionError> {
        let mut desired: BTreeMap<WindowKey, WindowConfig> = BTreeMap::new();
        for config in &plan.windows {
            if let Some(existing) = desired.get(&config.key()) {
                if existing != config {
                    return Err(SessionError::InvalidConfig(format!(
                        "duplicate key {:?} in plan",
                        config.key()
                    )));
                }
            }
            desired.insert(config.key(), config.clone());
        }

        let to_remove: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|(_, record)| !desired.contains_key(&record.key))
            .map(|(id, _)| *id)
            .collect();
        for id in to_remove {
            self.remove_window(id)?;
        }

        let mut ids = Vec::with_capacity(desired.len());
        for (key, config) in desired {
            if let Some(id) = self.keys.get(&key).copied() {
                self.update_window(id, config)?;
                ids.push(id);
            } else {
                ids.push(self.add_window(config)?);
            }
        }
        Ok(ids)
    }

    /// Re-sync every window (used after injected events or presentation
    /// changes).
    pub fn reconcile(&mut self) -> Result<(), SessionError> {
        let ids: Vec<WindowId> = self.windows.keys().copied().collect();
        for id in ids {
            self.sync_window(id)?;
        }
        Ok(())
    }

    fn sync_window(&mut self, id: WindowId) -> Result<(), SessionError> {
        let (config, old_spec, old_surface, old_region) = {
            let record = self
                .windows
                .get(&id)
                .ok_or(SessionError::UnknownWindow(id))?;
            (
                record.config.clone(),
                record.spec.clone(),
                record.surface,
                record.input_region.clone(),
            )
        };
        let screen = match config.screen.as_deref() {
            Some(name) => Some(
                self.screens
                    .get(name)
                    .cloned()
                    .ok_or_else(|| SessionError::UnknownScreen(name.to_string()))?,
            ),
            None => None,
        };
        let spec = config.to_wayland_spec(screen.as_ref());
        let region = config.effective_input_region();
        let is_fullscreen = config
            .screen
            .as_deref()
            .is_some_and(|name| self.presentation.fullscreen_outputs.contains(name));
        let paused =
            config.pause_on_fullscreen && (self.presentation.game_mode || is_fullscreen);
        let hidden_by_gate = (self.presentation.game_mode && config.hide_in_game_mode)
            || (is_fullscreen && config.hide_on_fullscreen);
        let effective_visible = config.visible && !hidden_by_gate;

        if !effective_visible && !config.keep_mapped_when_hidden {
            if let Some(surface) = old_surface {
                self.close_popups_for_parent(id)?;
                self.backend.close_surface(surface)?;
                self.stats.surfaces_destroyed += 1;
            }
            let record = self.windows.get_mut(&id).unwrap();
            record.config = config;
            record.spec = spec;
            record.input_region = region;
            record.surface = None;
            record.visible = false;
            record.paused = paused;
            record.frame_pending = false;
            return Ok(());
        }

        // A keep-mapped hidden window keeps its surface but is logically
        // invisible/paused (hot-edge panels and paused wallpapers).
        let logical_visible = effective_visible;
        let old_externally_closed = old_surface.is_some_and(|surface| {
            matches!(
                self.backend.surface_phase(surface),
                Some(SurfacePhase::Closed | SurfacePhase::Destroyed)
            )
        });
        let mut surface = if old_externally_closed {
            if let Some(closed) = old_surface {
                self.close_popups_for_parent(id)?;
                // `close_surface` is a no-op for already closed records; it
                // keeps the pool slot releasable for the recreate below.
                let _ = self.backend.close_surface(closed);
                if old_spec.kind() != spec.kind() {
                    let _ = self.backend.discard_surface(closed);
                }
            }
            None
        } else {
            old_surface
        };

        let needs_recreate = match surface {
            None => true,
            Some(_) => old_spec.kind() != spec.kind() || old_spec.output != spec.output,
        };

        if needs_recreate {
            if let Some(old) = surface.take() {
                self.close_popups_for_parent(id)?;
                self.backend.close_surface(old)?;
                self.stats.surfaces_destroyed += 1;
                if old_spec.kind() != spec.kind() {
                    let _ = self.backend.discard_surface(old);
                }
            }
            let new_surface = self.backend.create_surface(spec.clone())?;
            self.stats.surfaces_created += 1;
            if let Some(record) = self.windows.get_mut(&id) {
                record.dirty = true;
                record.frame_pending = false;
            }
            let default_region = InputRegion::for_namespace(spec.namespace_class(), 1, 1);
            if region != default_region {
                self.backend.set_input_region(new_surface, region.clone())?;
            }
            surface = Some(new_surface);
        } else if let Some(existing) = surface {
            if old_spec != spec {
                self.backend.reload_surface(existing, spec.clone())?;
                self.stats.surfaces_reloaded += 1;
                if let Some(record) = self.windows.get_mut(&id) {
                    record.dirty = true;
                }
                let default_region = InputRegion::for_namespace(spec.namespace_class(), 1, 1);
                if region != default_region {
                    self.backend.set_input_region(existing, region.clone())?;
                }
            } else if region != old_region {
                self.backend.set_input_region(existing, region.clone())?;
                if let Some(record) = self.windows.get_mut(&id) {
                    record.dirty = true;
                }
            }
        }

        let record = self.windows.get_mut(&id).unwrap();
        record.config = config;
        record.spec = spec;
        record.input_region = region;
        record.surface = surface;
        record.visible = logical_visible;
        record.paused = paused;
        Ok(())
    }

    // ------------------------------------------------------------------
    // Popups
    // ------------------------------------------------------------------

    /// Open an xdg popup attached to a mapped parent window.
    pub fn open_popup(&mut self, request: PopupRequest) -> Result<PopupId, SessionError> {
        let parent_surface = self
            .windows
            .get(&request.parent)
            .ok_or(SessionError::UnknownWindow(request.parent))?
            .surface
            .ok_or(SessionError::WindowNotMapped(request.parent))?;
        if request.width == 0 || request.height == 0 {
            return Err(SessionError::InvalidConfig(
                "popup dimensions must be non-zero".to_string(),
            ));
        }
        let spec = request.to_wayland_spec(parent_surface);
        let id = self.backend.create_popup(spec.clone())?;
        self.popups.insert(
            id,
            PopupRecord {
                id,
                parent: request.parent,
                parent_surface,
                namespace: request.namespace.clone(),
                request,
                spec,
            },
        );
        self.stats.popups_created += 1;
        Ok(id)
    }

    /// Open a popup from a `kani_shell::PopupWindow` model.
    pub fn open_popup_window(
        &mut self,
        parent: WindowId,
        popup: &PopupWindow,
    ) -> Result<PopupId, SessionError> {
        self.open_popup(PopupRequest::from_shell_window(parent, popup))
    }

    pub fn close_popup(&mut self, popup: PopupId) -> Result<(), SessionError> {
        let exists = self.popups.contains_key(&popup);
        let known_to_backend = exists;
        if !known_to_backend {
            // Allow closing a popup that the backend already knows (e.g.
            // created externally) only when tracked; otherwise error.
            return Err(SessionError::UnknownPopup(popup));
        }
        self.backend.close_popup(popup)?;
        self.popups.remove(&popup);
        self.stats.popups_closed += 1;
        if self.focused_popup == Some(popup) {
            self.focused_popup = None;
        }
        Ok(())
    }

    /// Close every popup attached to `parent` (before hiding/removing the
    /// parent surface so focus/grab teardown is deterministic).
    pub fn close_popups_for_parent(&mut self, parent: WindowId) -> Result<(), SessionError> {
        let ids: Vec<PopupId> = self
            .popups
            .values()
            .filter(|record| record.parent == parent)
            .map(|record| record.id)
            .collect();
        for id in ids {
            self.backend.close_popup(id)?;
            self.popups.remove(&id);
            self.stats.popups_closed += 1;
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Presentation / fullscreen / Game Mode
    // ------------------------------------------------------------------

    pub fn set_fullscreen(&mut self, output: &str, fullscreen: bool) -> Result<(), SessionError> {
        if !self.screens.contains_key(output) {
            return Err(SessionError::UnknownScreen(output.to_string()));
        }
        if fullscreen {
            self.presentation.fullscreen_outputs.insert(output.to_string());
        } else {
            self.presentation.fullscreen_outputs.remove(output);
        }
        self.reconcile()
    }

    pub fn set_game_mode(&mut self, enabled: bool) -> Result<(), SessionError> {
        self.presentation.game_mode = enabled;
        self.reconcile()
    }

    pub fn update_presentation(
        &mut self,
        presentation: PresentationState,
    ) -> Result<(), SessionError> {
        self.presentation = presentation;
        self.reconcile()
    }

    // ------------------------------------------------------------------
    // Frames / events / lifecycle
    // ------------------------------------------------------------------

    /// Request a frame callback on a mapped window's surface.
    pub fn request_frame(&mut self, window: WindowId) -> Result<bool, SessionError> {
        let surface = self
            .windows
            .get(&window)
            .ok_or(SessionError::UnknownWindow(window))?
            .surface
            .ok_or(SessionError::WindowNotMapped(window))?;
        let requested = self.backend.request_frame(surface).map_err(SessionError::from)?;
        if requested {
            if let Some(record) = self.windows.get_mut(&window) {
                record.frame_pending = true;
            }
        }
        Ok(requested)
    }

    /// Drain protocol actions produced by backend calls since the last drain
    /// (headless EventLoop; empty for the live client which applies actions
    /// internally).
    pub fn drain_actions(&mut self) -> Vec<Action> {
        self.backend.take_actions()
    }

    /// Inject a compositor event into a headless backend and fold resulting
    /// actions (frame callbacks, popup destruction) into session state.
    pub fn inject_event(&mut self, event: CompositorEvent) -> Vec<Action> {
        let actions = self.backend.inject_event(event.clone());
        self.absorb_actions(&actions);

        match &event {
            CompositorEvent::PopupDone { popup } => {
                if self.popups.remove(popup).is_some() {
                    self.stats.popups_closed += 1;
                }
                if self.focused_popup == Some(*popup) {
                    self.focused_popup = None;
                }
            }
            CompositorEvent::KeyboardEnter { target } => {
                match target {
                    kani_wayland::FocusTarget::Surface(surface) => {
                        self.focused_window = self.window_for_surface(*surface);
                        self.focused_popup = None;
                    }
                    kani_wayland::FocusTarget::Popup(popup) => {
                        self.focused_popup = Some(*popup);
                    }
                }
            }
            CompositorEvent::KeyboardLeave { target } => match target {
                kani_wayland::FocusTarget::Surface(surface) => {
                    if let Some(window) = self.window_for_surface(*surface) {
                        if self.focused_window == Some(window) {
                            self.focused_window = None;
                        }
                    }
                }
                kani_wayland::FocusTarget::Popup(popup) => {
                    if self.focused_popup == Some(*popup) {
                        self.focused_popup = None;
                    }
                }
            },
            CompositorEvent::LayerClosed { surface }
            | CompositorEvent::XdgToplevelClose { surface } => {
                if let Some(window) = self.window_for_surface(*surface) {
                    if self.focused_window == Some(window) {
                        self.focused_window = None;
                    }
                    let ids: Vec<PopupId> = self
                        .popups
                        .values()
                        .filter(|record| record.parent == window)
                        .map(|record| record.id)
                        .collect();
                    for id in ids {
                        self.popups.remove(&id);
                        self.stats.popups_closed += 1;
                        if self.focused_popup == Some(id) {
                            self.focused_popup = None;
                        }
                    }
                }
            }
            _ => {}
        }
        actions
    }

    fn absorb_actions(&mut self, actions: &[Action]) {
        for action in actions {
            match action {
                Action::FrameReady { surface, .. } => {
                    if let Some(window) = self.window_for_surface(*surface) {
                        if let Some(record) = self.windows.get_mut(&window) {
                            record.frames_presented += 1;
                            record.frame_pending = false;
                            record.dirty = false;
                        }
                        self.stats.frames_presented += 1;
                    }
                }
                Action::DestroyPopup { popup } => {
                    if self.popups.remove(popup).is_some() {
                        self.stats.popups_closed += 1;
                    }
                    if self.focused_popup == Some(*popup) {
                        self.focused_popup = None;
                    }
                }
                _ => {}
            }
        }
    }

    /// Close all popups and windows, then flush the backend.
    pub fn shutdown(&mut self) -> Result<(), SessionError> {
        let popup_ids: Vec<PopupId> = self.popups.keys().copied().collect();
        for popup in popup_ids {
            let _ = self.close_popup(popup);
        }
        let window_ids: Vec<WindowId> = self.windows.keys().copied().collect();
        for window in window_ids {
            let _ = self.remove_window(window);
        }
        self.backend.flush()?;
        Ok(())
    }

    /// Flush pending protocol requests (no-op for the headless loop).
    pub fn flush(&mut self) -> Result<(), SessionError> {
        self.backend.flush().map_err(SessionError::from)
    }
}

impl<B: WindowBackend> SessionDaemon for Session<B> {
    fn screen_names(&self) -> Vec<String> {
        self.screens.keys().cloned().collect()
    }

    fn window_surface(&self, window: WindowId) -> Option<SurfaceId> {
        self.surface_id(window)
    }

    fn frame_count(&self, window: WindowId) -> u64 {
        self.windows
            .get(&window)
            .map(|record| record.frames_presented)
            .unwrap_or(0)
    }

    fn popup_count(&self) -> usize {
        self.popups.len()
    }
}

/// Small helper re-exported for callers building panel-like configs.
pub fn panel_config(screen: &ScreenInfo, height: u32) -> WindowConfig {
    WindowConfig::for_role(WindowRole::Bar)
        .with_screen(&screen.name)
        .with_size(screen.width, height)
        .with_exclusive_zone(Some(height as i32))
        .with_anchors(Anchors::TOP | Anchors::LEFT | Anchors::RIGHT)
        .with_layer(Layer::Top)
        .with_keyboard_interactivity(KeyboardInteractivity::None)
}
