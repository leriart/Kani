// SPDX-License-Identifier: AGPL-3.0-only
//! Unified `WindowManagerService` combining provider snapshots/events into
//! the normalized [`WmState`] model and notifying listeners on changes.

use std::collections::BTreeMap;

use crate::diff::{diff_states, ChangeSet};
use crate::error::{Result, WmError};
use crate::model::{
    Degradation, DegradationCode, FocusState, LayoutAxis, Screen, ScreenProjection, Toplevel,
    Windowset, WindowsetProjection, WorkspaceLayout, WmState,
};
use crate::provider::{
    ProviderCapabilities, ProviderEvent, ProviderKind, ProviderSnapshot, WmCommand, WmProvider,
};

/// Opaque listener identifier returned by [`WindowManagerService::subscribe`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ListenerId(u64);

/// Notification delivered to service listeners.
#[derive(Debug, Clone, PartialEq)]
pub enum ServiceEvent {
    /// The active provider changed (including provider removal).
    ProviderChanged { provider: Option<ProviderKind> },
    /// The unified state changed.
    StateChanged { revision: u64, diff: ChangeSet },
    /// An error occurred while polling, refreshing or degrading the provider.
    Error { message: String },
}

type Listener = Box<dyn FnMut(&ServiceEvent)>;

/// Unified window manager service.
pub struct WindowManagerService {
    provider: Option<Box<dyn WmProvider>>,
    capabilities: ProviderCapabilities,
    raw: ProviderSnapshot,
    state: WmState,
    listeners: Vec<(ListenerId, Listener)>,
    next_listener: u64,
    revision: u64,
}

impl Default for WindowManagerService {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowManagerService {
    /// Create a service without a provider. The state is degraded with
    /// [`DegradationCode::NoProvider`].
    pub fn new() -> Self {
        Self {
            provider: None,
            capabilities: no_capabilities(),
            raw: ProviderSnapshot::default(),
            state: WmState::unavailable("no window manager provider available"),
            listeners: Vec::new(),
            next_listener: 1,
            revision: 0,
        }
    }

    /// Create a service without a provider but with an explicit degradation
    /// reason (for example a detected provider factory that failed).
    pub fn unavailable_with(
        code: DegradationCode,
        message: impl Into<String>,
    ) -> Self {
        let mut service = Self::new();
        service.state.degraded = Some(Degradation::new(code, message));
        service
    }

    /// Create a service and attach `provider`, loading its initial snapshot.
    pub fn with_provider(provider: Box<dyn WmProvider>) -> Self {
        let mut service = Self::new();
        service.set_provider(provider);
        service
    }

    /// Attach (or replace) the active provider and load its snapshot.
    ///
    /// A failing initial snapshot keeps the service usable in a degraded
    /// state instead of panicking.
    pub fn set_provider(&mut self, provider: Box<dyn WmProvider>) {
        let old_state = std::mem::take(&mut self.state);
        let old_provider = old_state.provider;
        let kind = provider.kind();
        let capabilities = provider.capabilities();
        self.provider = Some(provider);
        self.capabilities = capabilities;
        self.raw = ProviderSnapshot::default();

        let snapshot = match self.provider.as_mut() {
            Some(provider) => provider.snapshot(),
            None => Ok(ProviderSnapshot::default()),
        };

        let degraded = match snapshot {
            Ok(snapshot) => {
                self.raw = snapshot;
                None
            }
            Err(err) => Some(Degradation::new(classify_error(&err), err.to_string())),
        };
        self.state = normalize_snapshot(Some(kind), &self.raw, degraded);
        let provider_changed = old_provider != Some(kind);
        self.publish(&old_state, provider_changed);
    }

    /// Detach the active provider and clear all provider state.
    pub fn clear_provider(&mut self) {
        let old_state = std::mem::take(&mut self.state);
        let provider_changed = old_state.provider.is_some();
        self.provider = None;
        self.capabilities = no_capabilities();
        self.raw = ProviderSnapshot::default();
        self.state = WmState::unavailable("no window manager provider available");
        self.publish(&old_state, provider_changed);
    }

    /// Active provider kind, if any.
    pub fn provider_kind(&self) -> Option<ProviderKind> {
        self.state.provider
    }

    /// Active provider capabilities.
    pub fn capabilities(&self) -> ProviderCapabilities {
        self.capabilities
    }

    /// Current normalized state.
    pub fn state(&self) -> &WmState {
        &self.state
    }

    /// Monotonic state revision; increments on every change.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn windowsets(&self) -> &[Windowset] {
        &self.state.windowsets
    }

    pub fn windowset(&self, id: &str) -> Option<&Windowset> {
        self.state.windowset(id)
    }

    pub fn projections(&self) -> &[WindowsetProjection] {
        &self.state.projections
    }

    pub fn projection(&self, id: &str) -> Option<&WindowsetProjection> {
        self.state.projection(id)
    }

    pub fn screen_projections(&self) -> &[ScreenProjection] {
        &self.state.screen_projections
    }

    /// Aggregate projection for a screen (Quickshell `screenProjection()`).
    pub fn screen_projection(&self, screen: &str) -> Option<&ScreenProjection> {
        self.state.screen_projection(screen)
    }

    pub fn screens(&self) -> &[Screen] {
        &self.state.screens
    }

    pub fn windows(&self) -> &[Toplevel] {
        &self.state.windows
    }

    pub fn window(&self, id: &str) -> Option<&Toplevel> {
        self.state.window(id)
    }

    pub fn focus(&self) -> &FocusState {
        &self.state.focus
    }

    pub fn layout(&self, axis: LayoutAxis) -> Option<&WorkspaceLayout> {
        self.state.layout(axis)
    }

    pub fn degraded(&self) -> Option<&Degradation> {
        self.state.degraded.as_ref()
    }

    /// Subscribe to service notifications.
    pub fn subscribe<F>(&mut self, listener: F) -> ListenerId
    where
        F: FnMut(&ServiceEvent) + 'static,
    {
        let id = ListenerId(self.next_listener);
        self.next_listener += 1;
        self.listeners.push((id, Box::new(listener)));
        id
    }

    /// Remove a previously registered listener.
    pub fn unsubscribe(&mut self, id: ListenerId) -> bool {
        let before = self.listeners.len();
        self.listeners.retain(|(listener_id, _)| *listener_id != id);
        self.listeners.len() != before
    }

    fn emit(&mut self, event: &ServiceEvent) {
        for (_, listener) in self.listeners.iter_mut() {
            listener(event);
        }
    }

    /// Recompute the normalized state from the current raw snapshot and
    /// publish any diff. Returns the diff.
    fn publish(&mut self, old_state: &WmState, provider_changed: bool) -> ChangeSet {
        let diff = diff_states(old_state, &self.state);
        if provider_changed || diff.has_changes() {
            self.revision += 1;
            if provider_changed {
                let event = ServiceEvent::ProviderChanged {
                    provider: self.state.provider,
                };
                self.emit(&event);
            }
            if diff.has_changes() {
                let event = ServiceEvent::StateChanged {
                    revision: self.revision,
                    diff: diff.clone(),
                };
                self.emit(&event);
            }
        }
        diff
    }

    fn replace_state(&mut self, new_state: WmState) -> ChangeSet {
        let old_state = std::mem::replace(&mut self.state, new_state);
        self.publish(&old_state, false)
    }

    fn degrade(&mut self, code: DegradationCode, message: impl Into<String>) -> ChangeSet {
        let degradation = Degradation::new(code, message);
        let new_state = normalize_snapshot(
            self.state.provider,
            &self.raw,
            Some(degradation.clone()),
        );
        let diff = self.replace_state(new_state);
        let event = ServiceEvent::Error {
            message: degradation.message,
        };
        self.emit(&event);
        diff
    }

    /// Fetch a fresh snapshot from the active provider.
    pub fn refresh(&mut self) -> Result<()> {
        let fetched = match self.provider.as_mut() {
            Some(provider) => {
                let result = provider.snapshot();
                let capabilities = provider.capabilities();
                (result, capabilities)
            }
            None => {
                return Err(WmError::Unavailable(
                    "no window manager provider available".to_string(),
                ));
            }
        };
        let (result, capabilities) = fetched;
        self.capabilities = capabilities;
        match result {
            Ok(snapshot) => {
                self.raw = snapshot;
                let new_state =
                    normalize_snapshot(self.state.provider, &self.raw, None);
                self.replace_state(new_state);
                Ok(())
            }
            Err(err) => {
                let code = classify_error(&err);
                self.degrade(code, err.to_string());
                Err(err)
            }
        }
    }

    /// Drain provider events, apply them to the unified state and notify
    /// listeners once with the combined diff.
    pub fn pump(&mut self) -> Result<ChangeSet> {
        let polled = match self.provider.as_mut() {
            Some(provider) => {
                let result = provider.poll_events();
                let capabilities = provider.capabilities();
                (result, capabilities)
            }
            None => {
                return Err(WmError::Unavailable(
                    "no window manager provider available".to_string(),
                ));
            }
        };
        let (result, capabilities) = polled;
        self.capabilities = capabilities;
        let events = match result {
            Ok(events) => events,
            Err(err) => {
                let code = classify_error(&err);
                self.degrade(code, err.to_string());
                return Err(err);
            }
        };
        self.apply_events(events)
    }

    /// Alias for [`WindowManagerService::pump`].
    pub fn poll(&mut self) -> Result<ChangeSet> {
        self.pump()
    }

    /// Apply one provider event (useful for injected adapters/tests).
    pub fn apply_provider_event(&mut self, event: ProviderEvent) -> Result<ChangeSet> {
        self.apply_events(vec![event])
    }

    /// Replace the raw provider snapshot and recompute the unified model.
    pub fn apply_snapshot(&mut self, snapshot: ProviderSnapshot) -> ChangeSet {
        self.raw = snapshot;
        let new_state = normalize_snapshot(self.state.provider, &self.raw, None);
        self.replace_state(new_state)
    }

    fn apply_events(&mut self, events: Vec<ProviderEvent>) -> Result<ChangeSet> {
        if self.provider.is_none() {
            return Err(WmError::Unavailable(
                "no window manager provider available".to_string(),
            ));
        }
        let old_state = self.state.clone();
        for event in events {
            if matches!(event, ProviderEvent::ResyncRequired) {
                let fetched = match self.provider.as_mut() {
                    Some(provider) => {
                        let result = provider.snapshot();
                        let capabilities = provider.capabilities();
                        (result, capabilities)
                    }
                    None => unreachable!("provider checked above"),
                };
                let (result, capabilities) = fetched;
                self.capabilities = capabilities;
                match result {
                    Ok(snapshot) => {
                        self.raw = snapshot;
                    }
                    Err(err) => {
                        let code = classify_error(&err);
                        self.degrade(code, err.to_string());
                        return Err(err);
                    }
                }
                continue;
            }
            apply_event_to_raw(&mut self.raw, event);
        }
        let new_state = normalize_snapshot(self.state.provider, &self.raw, None);
        // Publish against the state captured before the batch, not the
        // already-degraded state, so a resync clears degradation in one diff.
        self.state = new_state;
        let diff = diff_states(&old_state, &self.state);
        if diff.has_changes() {
            self.revision += 1;
            let event = ServiceEvent::StateChanged {
                revision: self.revision,
                diff: diff.clone(),
            };
            self.emit(&event);
        }
        Ok(diff)
    }

    fn provider_mut(&mut self) -> Result<&mut Box<dyn WmProvider>> {
        self.provider
            .as_mut()
            .ok_or_else(|| WmError::Unavailable("no window manager provider available".into()))
    }

    /// Dispatch a normalized command after provider availability checks.
    pub fn dispatch_command(&mut self, command: &WmCommand) -> Result<()> {
        self.provider_mut()?.dispatch(command)
    }

    /// Activate a windowset (`Windowset.activate()`).
    pub fn activate(&mut self, id: &str) -> Result<()> {
        let workspace = self.require_workspace(id)?;
        if !workspace.can_activate {
            return Err(WmError::Unsupported(format!(
                "windowset '{id}' cannot be activated"
            )));
        }
        self.dispatch_command(&WmCommand::Activate {
            workspace: id.to_string(),
        })
    }

    /// Deactivate a windowset (`Windowset.deactivate()`).
    pub fn deactivate(&mut self, id: &str) -> Result<()> {
        let workspace = self.require_workspace(id)?;
        if !workspace.can_deactivate {
            return Err(WmError::Unsupported(format!(
                "windowset '{id}' cannot be deactivated"
            )));
        }
        self.dispatch_command(&WmCommand::Deactivate {
            workspace: id.to_string(),
        })
    }

    /// Remove a windowset (`Windowset.remove()`).
    pub fn remove(&mut self, id: &str) -> Result<()> {
        let workspace = self.require_workspace(id)?;
        if !workspace.can_remove {
            return Err(WmError::Unsupported(format!(
                "windowset '{id}' cannot be removed"
            )));
        }
        self.dispatch_command(&WmCommand::Remove {
            workspace: id.to_string(),
        })
    }

    /// Move a windowset to a provider projection (`Windowset.setProjection()`).
    pub fn set_projection(&mut self, id: &str, projection_id: &str) -> Result<()> {
        let workspace = self.require_workspace(id)?;
        if !workspace.can_set_projection {
            return Err(WmError::Unsupported(format!(
                "windowset '{id}' cannot change projection"
            )));
        }
        if self.state.projection(projection_id).is_none() {
            return Err(WmError::NotFound(format!(
                "windowset projection '{projection_id}'"
            )));
        }
        self.dispatch_command(&WmCommand::AssignProjection {
            workspace: id.to_string(),
            projection: projection_id.to_string(),
        })
    }

    /// Resolve a screen's aggregate projection to the first provider
    /// projection spanning the screen and assign the windowset to it
    /// (mirrors Quickshell's `ScreenProjection` behaviour).
    pub fn set_projection_for_screen(&mut self, id: &str, screen: &str) -> Result<()> {
        let workspace = self.require_workspace(id)?;
        if !workspace.can_set_projection {
            return Err(WmError::Unsupported(format!(
                "windowset '{id}' cannot change projection"
            )));
        }
        if !self.state.screens.iter().any(|s| s.name == screen) {
            return Err(WmError::NotFound(format!("screen '{screen}'")));
        }
        let projection_id = self
            .state
            .projections
            .iter()
            .find(|projection| projection.screens.iter().any(|s| s == screen))
            .map(|projection| projection.id.clone())
            .ok_or_else(|| {
                WmError::NotFound(format!("windowset projection covering screen '{screen}'"))
            })?;
        self.dispatch_command(&WmCommand::AssignProjection {
            workspace: id.to_string(),
            projection: projection_id,
        })
    }

    /// Create a workspace if the provider supports it.
    pub fn create_workspace(&mut self, name: &str, projection: Option<&str>) -> Result<()> {
        if self.provider.is_none() {
            return Err(WmError::Unavailable(
                "no window manager provider available".to_string(),
            ));
        }
        if !self.capabilities.create {
            return Err(WmError::Unsupported(
                "provider cannot create workspaces".to_string(),
            ));
        }
        if name.trim().is_empty() {
            return Err(WmError::InvalidState(
                "workspace name must not be empty".to_string(),
            ));
        }
        if let Some(projection) = projection {
            if self.state.projection(projection).is_none() {
                return Err(WmError::NotFound(format!(
                    "windowset projection '{projection}'"
                )));
            }
        }
        self.dispatch_command(&WmCommand::Create {
            name: name.to_string(),
            projection: projection.map(str::to_string),
        })
    }

    /// Rename a workspace if the provider supports it.
    pub fn rename_workspace(&mut self, id: &str, name: &str) -> Result<()> {
        self.require_workspace(id)?;
        if self.provider.is_none() {
            return Err(WmError::Unavailable(
                "no window manager provider available".to_string(),
            ));
        }
        if !self.capabilities.rename {
            return Err(WmError::Unsupported(
                "provider cannot rename workspaces".to_string(),
            ));
        }
        if name.trim().is_empty() {
            return Err(WmError::InvalidState(
                "workspace name must not be empty".to_string(),
            ));
        }
        self.dispatch_command(&WmCommand::Rename {
            workspace: id.to_string(),
            name: name.to_string(),
        })
    }

    fn require_workspace(&self, id: &str) -> Result<&Windowset> {
        if self.provider.is_none() {
            return Err(WmError::Unavailable(
                "no window manager provider available".to_string(),
            ));
        }
        self.state
            .windowset(id)
            .ok_or_else(|| WmError::NotFound(format!("windowset '{id}'")))
    }
}

fn no_capabilities() -> ProviderCapabilities {
    ProviderCapabilities {
        activate: false,
        deactivate: false,
        remove: false,
        set_projection: false,
        create: false,
        rename: false,
        toplevels: false,
        events: false,
    }
}

fn classify_error(err: &WmError) -> DegradationCode {
    match err {
        WmError::Unavailable(_) | WmError::Io(_) => DegradationCode::ProviderUnavailable,
        WmError::Protocol(_) | WmError::Json(_) | WmError::CommandFailed(_) => {
            DegradationCode::ProtocolError
        }
        WmError::Unsupported(_)
        | WmError::NotFound(_)
        | WmError::InvalidState(_) => DegradationCode::PartialState,
    }
}

fn apply_event_to_raw(raw: &mut ProviderSnapshot, event: ProviderEvent) {
    match event {
        ProviderEvent::Snapshot { snapshot } => *raw = snapshot,
        ProviderEvent::WorkspaceUpsert { workspace } => {
            if let Some(existing) = raw.windowsets.iter_mut().find(|w| w.id == workspace.id) {
                *existing = workspace;
            } else {
                raw.windowsets.push(workspace);
            }
        }
        ProviderEvent::WorkspacesReplaced { workspaces } => {
            raw.windowsets = workspaces;
        }
        ProviderEvent::WorkspaceRemove { id } => {
            raw.windowsets.retain(|workspace| workspace.id != id);
        }
        ProviderEvent::WorkspaceActive { id, active } => {
            if let Some(workspace) = raw.windowsets.iter_mut().find(|w| w.id == id) {
                workspace.active = active;
            }
        }
        ProviderEvent::WorkspaceUrgent { id, urgent } => {
            if let Some(workspace) = raw.windowsets.iter_mut().find(|w| w.id == id) {
                workspace.urgent = urgent;
            }
        }
        ProviderEvent::WorkspaceName { id, name } => {
            if let Some(workspace) = raw.windowsets.iter_mut().find(|w| w.id == id) {
                workspace.name = name;
            }
        }
        ProviderEvent::ProjectionUpsert { projection } => {
            if let Some(existing) = raw.projections.iter_mut().find(|p| p.id == projection.id) {
                *existing = projection;
            } else {
                raw.projections.push(projection);
            }
        }
        ProviderEvent::ProjectionRemove { id } => {
            raw.projections.retain(|projection| projection.id != id);
        }
        ProviderEvent::ScreenUpsert { screen } => {
            if let Some(existing) = raw.screens.iter_mut().find(|s| s.name == screen.name) {
                *existing = screen;
            } else {
                raw.screens.push(screen);
            }
        }
        ProviderEvent::ScreenRemove { name } => {
            raw.screens.retain(|screen| screen.name != name);
        }
        ProviderEvent::WindowUpsert { window } => {
            if let Some(existing) = raw.windows.iter_mut().find(|w| w.id == window.id) {
                *existing = window;
            } else {
                raw.windows.push(window);
            }
        }
        ProviderEvent::WindowsReplaced { windows } => {
            raw.windows = windows;
        }
        ProviderEvent::WindowRemove { id } => {
            raw.windows.retain(|window| window.id != id);
        }
        ProviderEvent::FocusChanged { focus } => {
            raw.focus = focus;
        }
        ProviderEvent::ResyncRequired => {}
    }
}

/// Normalize a provider snapshot into the unified model:
///
/// * screens are sorted by connector name;
/// * windowsets are sorted by `(coordinates, id)`;
/// * projections are sorted by id and their `windowsets` lists are recomputed;
/// * a per-screen aggregate projection is derived for every screen;
/// * missing toplevel screens are inferred from their workspace projection;
/// * horizontal and vertical generic workspace layouts are computed.
pub fn normalize_snapshot(
    provider: Option<ProviderKind>,
    snapshot: &ProviderSnapshot,
    degraded: Option<Degradation>,
) -> WmState {
    let mut screen_map: BTreeMap<String, Screen> = BTreeMap::new();
    for screen in &snapshot.screens {
        screen_map.insert(screen.name.clone(), screen.clone());
    }
    let screens: Vec<Screen> = screen_map.into_values().collect();

    let mut ws_map: BTreeMap<String, Windowset> = BTreeMap::new();
    for ws in &snapshot.windowsets {
        ws_map.insert(ws.id.clone(), ws.clone());
    }

    let mut projection_map: BTreeMap<String, WindowsetProjection> = BTreeMap::new();
    for projection in &snapshot.projections {
        projection_map.insert(
            projection.id.clone(),
            WindowsetProjection {
                id: projection.id.clone(),
                screens: projection.screens.clone(),
                windowsets: Vec::new(),
            },
        );
    }
    // Make references consistent: a workspace pointing at an unknown
    // projection gets an implicit projection so QML never observes a broken id.
    for ws in ws_map.values() {
        if let Some(projection_id) = &ws.projection {
            projection_map
                .entry(projection_id.clone())
                .or_insert_with(|| WindowsetProjection {
                    id: projection_id.clone(),
                    screens: Vec::new(),
                    windowsets: Vec::new(),
                });
        }
    }

    let mut windowsets: Vec<Windowset> = ws_map.into_values().collect();
    windowsets.sort_by(|a, b| {
        (a.coordinates.as_slice(), a.id.as_str()).cmp(&(b.coordinates.as_slice(), b.id.as_str()))
    });

    let mut ws_by_id: BTreeMap<&str, &Windowset> = BTreeMap::new();
    for ws in &windowsets {
        ws_by_id.insert(ws.id.as_str(), ws);
    }

    for ws in &windowsets {
        if let Some(projection_id) = &ws.projection {
            if let Some(projection) = projection_map.get_mut(projection_id) {
                projection.windowsets.push(ws.id.clone());
            }
        }
    }

    let projections: Vec<WindowsetProjection> = projection_map.into_values().collect();

    // Per-screen aggregate projections.
    let mut screen_projections = Vec::with_capacity(screens.len());
    for screen in &screens {
        let mut ids = Vec::new();
        for projection in &projections {
            if !projection.screens.iter().any(|s| s == &screen.name) {
                continue;
            }
            for ws_id in &projection.windowsets {
                if !ids.contains(ws_id) {
                    ids.push(ws_id.clone());
                }
            }
        }
        ids.sort_by(|a, b| {
            let ca = ws_by_id
                .get(a.as_str())
                .map(|ws| ws.coordinates.as_slice())
                .unwrap_or(&[]);
            let cb = ws_by_id
                .get(b.as_str())
                .map(|ws| ws.coordinates.as_slice())
                .unwrap_or(&[]);
            (ca, a.as_str()).cmp(&(cb, b.as_str()))
        });
        screen_projections.push(ScreenProjection {
            screen: screen.name.clone(),
            windowsets: ids,
        });
    }

    // Sort toplevels and infer missing screens from workspaces/projections.
    let mut windows: Vec<Toplevel> = snapshot
        .windows
        .iter()
        .map(|window| {
            let mut window = window.clone();
            if window.screen.is_none() {
                if let Some(ws_id) = &window.workspace {
                    if let Some(ws) = ws_by_id.get(ws_id.as_str()) {
                        if let Some(projection_id) = &ws.projection {
                            if let Some(projection) =
                                projections.iter().find(|p| &p.id == projection_id)
                            {
                                window.screen = projection.screens.first().cloned();
                            }
                        }
                    }
                }
            }
            window
        })
        .collect();
    windows.sort_by(|a, b| a.id.cmp(&b.id));

    let layouts = vec![
        WorkspaceLayout::project(LayoutAxis::Horizontal, &windowsets),
        WorkspaceLayout::project(LayoutAxis::Vertical, &windowsets),
    ];

    // Derive focused screen from the focused workspace when the provider did
    // not report it explicitly.
    let mut focus = snapshot.focus.clone();
    if focus.focused_screen.is_none() {
        if let Some(ws_id) = &focus.focused_workspace {
            if let Some(ws) = ws_by_id.get(ws_id.as_str()) {
                if let Some(projection_id) = &ws.projection {
                    if let Some(projection) = projections.iter().find(|p| &p.id == projection_id) {
                        focus.focused_screen = projection.screens.first().cloned();
                    }
                }
            }
        }
    }

    WmState {
        provider,
        screens,
        windowsets,
        projections,
        screen_projections,
        windows,
        focus,
        layouts,
        degraded,
    }
}
