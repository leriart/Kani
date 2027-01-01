// SPDX-License-Identifier: AGPL-3.0-only
//! Quickshell-facing `WindowManager` and `ToplevelManager` models.
//!
//! These wrappers expose the public properties, methods and change signals
//! expected by QML consumers (`Quickshell.WindowManager` and
//! `Quickshell.Wayland.ToplevelManager`/`Toplevel`) on top of the pure
//! `WindowManagerService` / `WmState` models.

use std::cell::RefCell;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::diff::ChangeSet;
use crate::error::{Result, WmError};
use crate::model::{FocusState, Screen, ScreenProjection, Toplevel, Windowset, WindowsetProjection, WmState};
use crate::provider::{ProviderKind, WmCommand, WmProvider};
use crate::service::{ListenerId, ServiceEvent, WindowManagerService};

/// Signals emitted by the Quickshell `WindowManager` model.
#[derive(Debug, Clone, PartialEq)]
pub enum WindowManagerSignal {
    ProviderChanged { provider: Option<ProviderKind> },
    WindowsetsChanged,
    ProjectionsChanged,
    ScreenProjectionsChanged,
    ScreensChanged,
    WindowsChanged,
    FocusChanged,
    StateChanged { revision: u64, diff: ChangeSet },
    Error { message: String },
}

/// QML-facing window manager facade with explicit signal log.
pub struct WindowManager {
    service: WindowManagerService,
    events: Rc<RefCell<Vec<ServiceEvent>>>,
    _listener: ListenerId,
    signals: Vec<WindowManagerSignal>,
}

impl WindowManager {
    pub fn new() -> Self {
        Self::with_service(WindowManagerService::new())
    }

    pub fn with_provider(provider: Box<dyn WmProvider>) -> Self {
        Self::with_service(WindowManagerService::with_provider(provider))
    }

    pub fn with_service(service: WindowManagerService) -> Self {
        let events = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&events);
        let mut service = service;
        let listener = service.subscribe(move |event| {
            sink.borrow_mut().push(event.clone());
        });
        Self {
            service,
            events,
            _listener: listener,
            signals: Vec::new(),
        }
    }

    pub fn service(&self) -> &WindowManagerService {
        &self.service
    }

    pub fn service_mut(&mut self) -> &mut WindowManagerService {
        &mut self.service
    }

    pub fn state(&self) -> &WmState {
        self.service.state()
    }

    pub fn provider(&self) -> Option<ProviderKind> {
        self.service.provider_kind()
    }

    pub fn screens(&self) -> &[Screen] {
        self.service.screens()
    }

    pub fn windowsets(&self) -> &[Windowset] {
        self.service.windowsets()
    }

    pub fn projections(&self) -> &[WindowsetProjection] {
        self.service.projections()
    }

    pub fn screen_projections(&self) -> &[ScreenProjection] {
        self.service.screen_projections()
    }

    pub fn screen_projection(&self, screen: &str) -> Option<&ScreenProjection> {
        self.service.screen_projection(screen)
    }

    pub fn windows(&self) -> &[Toplevel] {
        self.service.windows()
    }

    pub fn focus(&self) -> &FocusState {
        self.service.focus()
    }

    pub fn revision(&self) -> u64 {
        self.service.revision()
    }

    pub fn signals(&self) -> &[WindowManagerSignal] {
        &self.signals
    }

    pub fn take_signals(&mut self) -> Vec<WindowManagerSignal> {
        self.drain_service_events();
        std::mem::take(&mut self.signals)
    }

    fn drain_service_events(&mut self) {
        let events: Vec<ServiceEvent> = self.events.borrow_mut().drain(..).collect();
        for event in events {
            match event {
                ServiceEvent::ProviderChanged { provider } => {
                    self.signals
                        .push(WindowManagerSignal::ProviderChanged { provider });
                    self.signals.push(WindowManagerSignal::ScreensChanged);
                    self.signals.push(WindowManagerSignal::WindowsetsChanged);
                    self.signals.push(WindowManagerSignal::ProjectionsChanged);
                    self.signals.push(WindowManagerSignal::ScreenProjectionsChanged);
                    self.signals.push(WindowManagerSignal::WindowsChanged);
                    self.signals.push(WindowManagerSignal::FocusChanged);
                }
                ServiceEvent::StateChanged { revision, diff } => {
                    if diff.provider_changed {
                        self.signals.push(WindowManagerSignal::ProviderChanged {
                            provider: self.service.provider_kind(),
                        });
                    }
                    if !diff.screens_added.is_empty()
                        || !diff.screens_removed.is_empty()
                        || !diff.screens_updated.is_empty()
                    {
                        self.signals.push(WindowManagerSignal::ScreensChanged);
                    }
                    if !diff.windowsets_added.is_empty()
                        || !diff.windowsets_removed.is_empty()
                        || !diff.windowsets_changed.is_empty()
                        || diff.active_changed
                        || diff.layout_changed
                    {
                        self.signals.push(WindowManagerSignal::WindowsetsChanged);
                    }
                    if !diff.projections_added.is_empty()
                        || !diff.projections_removed.is_empty()
                        || !diff.projections_changed.is_empty()
                    {
                        self.signals.push(WindowManagerSignal::ProjectionsChanged);
                    }
                    if !diff.screen_projections_changed.is_empty() {
                        self.signals
                            .push(WindowManagerSignal::ScreenProjectionsChanged);
                    }
                    if !diff.windows_added.is_empty()
                        || !diff.windows_removed.is_empty()
                        || !diff.windows_changed.is_empty()
                    {
                        self.signals.push(WindowManagerSignal::WindowsChanged);
                    }
                    if diff.focus_changed {
                        self.signals.push(WindowManagerSignal::FocusChanged);
                    }
                    self.signals
                        .push(WindowManagerSignal::StateChanged { revision, diff });
                }
                ServiceEvent::Error { message } => {
                    self.signals.push(WindowManagerSignal::Error { message });
                }
            }
        }
    }

    pub fn refresh(&mut self) -> Result<()> {
        let result = self.service.refresh();
        self.drain_service_events();
        result
    }

    pub fn pump(&mut self) -> Result<ChangeSet> {
        let result = self.service.pump();
        self.drain_service_events();
        result
    }

    pub fn dispatch_command(&mut self, command: &WmCommand) -> Result<()> {
        let result = self.service.dispatch_command(command);
        self.drain_service_events();
        result
    }

    pub fn activate(&mut self, windowset: &str) -> Result<()> {
        let result = self.service.activate(windowset);
        self.drain_service_events();
        result
    }

    pub fn deactivate(&mut self, windowset: &str) -> Result<()> {
        let result = self.service.deactivate(windowset);
        self.drain_service_events();
        result
    }

    pub fn remove(&mut self, windowset: &str) -> Result<()> {
        let result = self.service.remove(windowset);
        self.drain_service_events();
        result
    }

    pub fn set_projection(&mut self, windowset: &str, projection: &str) -> Result<()> {
        let result = self.service.set_projection(windowset, projection);
        self.drain_service_events();
        result
    }

    pub fn set_projection_for_screen(&mut self, windowset: &str, screen: &str) -> Result<()> {
        let result = self.service.set_projection_for_screen(windowset, screen);
        self.drain_service_events();
        result
    }

    pub fn create_workspace(&mut self, name: &str, projection: Option<&str>) -> Result<()> {
        let result = self.service.create_workspace(name, projection);
        self.drain_service_events();
        result
    }

    pub fn rename_workspace(&mut self, windowset: &str, name: &str) -> Result<()> {
        let result = self.service.rename_workspace(windowset, name);
        self.drain_service_events();
        result
    }
}

impl Default for WindowManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Quickshell `Toplevel` handle with stable id and presentation properties.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToplevelHandle {
    pub id: String,
    pub title: String,
    pub app_id: String,
    pub pid: Option<i32>,
    pub workspace: Option<String>,
    pub screen: Option<String>,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub floating: bool,
    pub fullscreen: bool,
    pub maximized: bool,
    pub minimized: bool,
    /// Quickshell's `active` property maps to focused state.
    pub active: bool,
    pub urgent: bool,
    pub mapped: bool,
}

impl From<&Toplevel> for ToplevelHandle {
    fn from(window: &Toplevel) -> Self {
        Self {
            id: window.id.clone(),
            title: window.title.clone(),
            app_id: window.app_id.clone(),
            pid: window.pid,
            workspace: window.workspace.clone(),
            screen: window.screen.clone(),
            x: window.x,
            y: window.y,
            width: window.width,
            height: window.height,
            floating: window.floating,
            fullscreen: window.fullscreen,
            maximized: false,
            minimized: !window.mapped,
            active: window.focused,
            urgent: window.urgent,
            mapped: window.mapped,
        }
    }
}

impl ToplevelHandle {
    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn is_urgent(&self) -> bool {
        self.urgent
    }

    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    pub fn geometry(&self) -> (i32, i32, u32, u32) {
        (self.x, self.y, self.width, self.height)
    }
}

/// Commands requested from a `ToplevelHandle` method.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToplevelAction {
    Activate { id: String },
    Close { id: String },
    SetFullscreen { id: String, fullscreen: bool },
    SetMaximized { id: String, maximized: bool },
    SetMinimized { id: String, minimized: bool },
}

/// Signals emitted by `ToplevelManager`/`Toplevel`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToplevelManagerSignal {
    ToplevelsChanged,
    ActiveToplevelChanged { id: Option<String> },
    ToplevelChanged { id: String },
}

/// Quickshell `ToplevelManager` model.
#[derive(Debug, Clone, Default)]
pub struct ToplevelManager {
    toplevels: Vec<ToplevelHandle>,
    active: Option<String>,
    actions: Vec<ToplevelAction>,
    signals: Vec<ToplevelManagerSignal>,
}

impl ToplevelManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_state(state: &WmState) -> Self {
        let mut manager = Self::new();
        manager.sync_state(state);
        manager.signals.clear();
        manager
    }

    /// Synchronize from the unified `WmState`, emitting change signals.
    pub fn sync_state(&mut self, state: &WmState) -> bool {
        let next: Vec<ToplevelHandle> = state.windows.iter().map(ToplevelHandle::from).collect();
        let next_active = next
            .iter()
            .find(|toplevel| toplevel.active)
            .map(|toplevel| toplevel.id.clone())
            .or_else(|| state.focus.focused_window.clone());
        let mut changed = false;
        if next != self.toplevels {
            self.toplevels = next;
            self.signals.push(ToplevelManagerSignal::ToplevelsChanged);
            changed = true;
        } else {
            self.toplevels = next;
        }
        if next_active != self.active {
            self.active = next_active.clone();
            self.signals.push(ToplevelManagerSignal::ActiveToplevelChanged {
                id: next_active,
            });
            changed = true;
        }
        changed
    }

    pub fn toplevels(&self) -> &[ToplevelHandle] {
        &self.toplevels
    }

    pub fn toplevel(&self, id: &str) -> Option<&ToplevelHandle> {
        self.toplevels.iter().find(|toplevel| toplevel.id == id)
    }

    pub fn active_toplevel(&self) -> Option<&ToplevelHandle> {
        self.active
            .as_deref()
            .and_then(|id| self.toplevel(id))
            .or_else(|| self.toplevels.iter().find(|toplevel| toplevel.active))
    }

    pub fn active_id(&self) -> Option<&str> {
        self.active.as_deref()
    }

    pub fn signals(&self) -> &[ToplevelManagerSignal] {
        &self.signals
    }

    pub fn take_signals(&mut self) -> Vec<ToplevelManagerSignal> {
        std::mem::take(&mut self.signals)
    }

    pub fn actions(&self) -> &[ToplevelAction] {
        &self.actions
    }

    pub fn take_actions(&mut self) -> Vec<ToplevelAction> {
        std::mem::take(&mut self.actions)
    }

    fn require(&self, id: &str) -> Result<&ToplevelHandle> {
        self.toplevel(id)
            .ok_or_else(|| WmError::NotFound(format!("toplevel '{id}'")))
    }

    /// `Toplevel.activate()`
    pub fn activate(&mut self, id: &str) -> Result<ToplevelAction> {
        self.require(id)?;
        let action = ToplevelAction::Activate { id: id.to_string() };
        self.actions.push(action.clone());
        Ok(action)
    }

    /// `Toplevel.close()`
    pub fn close(&mut self, id: &str) -> Result<ToplevelAction> {
        self.require(id)?;
        let action = ToplevelAction::Close { id: id.to_string() };
        self.actions.push(action.clone());
        Ok(action)
    }

    pub fn set_fullscreen(&mut self, id: &str, fullscreen: bool) -> Result<ToplevelAction> {
        self.require(id)?;
        if let Some(toplevel) = self.toplevels.iter_mut().find(|t| t.id == id) {
            toplevel.fullscreen = fullscreen;
        }
        self.signals
            .push(ToplevelManagerSignal::ToplevelChanged { id: id.to_string() });
        let action = ToplevelAction::SetFullscreen {
            id: id.to_string(),
            fullscreen,
        };
        self.actions.push(action.clone());
        Ok(action)
    }

    pub fn set_maximized(&mut self, id: &str, maximized: bool) -> Result<ToplevelAction> {
        self.require(id)?;
        if let Some(toplevel) = self.toplevels.iter_mut().find(|t| t.id == id) {
            toplevel.maximized = maximized;
        }
        self.signals
            .push(ToplevelManagerSignal::ToplevelChanged { id: id.to_string() });
        let action = ToplevelAction::SetMaximized {
            id: id.to_string(),
            maximized,
        };
        self.actions.push(action.clone());
        Ok(action)
    }

    pub fn set_minimized(&mut self, id: &str, minimized: bool) -> Result<ToplevelAction> {
        self.require(id)?;
        if let Some(toplevel) = self.toplevels.iter_mut().find(|t| t.id == id) {
            toplevel.minimized = minimized;
            toplevel.mapped = !minimized;
        }
        self.signals
            .push(ToplevelManagerSignal::ToplevelChanged { id: id.to_string() });
        let action = ToplevelAction::SetMinimized {
            id: id.to_string(),
            minimized,
        };
        self.actions.push(action.clone());
        Ok(action)
    }
}
