// SPDX-License-Identifier: AGPL-3.0-only
//! Pure state diffing for the unified window manager model.

use std::collections::BTreeMap;

use crate::model::{Screen, Toplevel, Windowset, WindowsetProjection, WmState};

/// A property of a [`Windowset`] that changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowsetField {
    Id,
    Name,
    Coordinates,
    Active,
    Projection,
    ShouldDisplay,
    Urgent,
    CanActivate,
    CanDeactivate,
    CanRemove,
    CanSetProjection,
}

/// Windowset change with the list of fields that differ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsetChange {
    pub id: String,
    pub fields: Vec<WindowsetField>,
}

/// A property of a [`WindowsetProjection`] that changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProjectionField {
    Screens,
    Windowsets,
}

/// Projection change with the list of fields that differ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectionChange {
    pub id: String,
    pub fields: Vec<ProjectionField>,
}

/// A property of a [`Toplevel`] that changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToplevelField {
    Title,
    AppId,
    Pid,
    Workspace,
    Screen,
    Geometry,
    Floating,
    Fullscreen,
    Focused,
    Urgent,
    Mapped,
}

/// Toplevel change with the list of fields that differ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToplevelChange {
    pub id: String,
    pub fields: Vec<ToplevelField>,
}

/// Structural diff between two [`WmState`] values.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChangeSet {
    pub provider_changed: bool,
    pub screens_added: Vec<String>,
    pub screens_removed: Vec<String>,
    pub screens_updated: Vec<String>,
    pub windowsets_added: Vec<String>,
    pub windowsets_removed: Vec<String>,
    pub windowsets_changed: Vec<WindowsetChange>,
    pub projections_added: Vec<String>,
    pub projections_removed: Vec<String>,
    pub projections_changed: Vec<ProjectionChange>,
    pub screen_projections_changed: Vec<String>,
    pub windows_added: Vec<String>,
    pub windows_removed: Vec<String>,
    pub windows_changed: Vec<ToplevelChange>,
    pub focus_changed: bool,
    pub active_changed: bool,
    pub layout_changed: bool,
    pub degraded_changed: bool,
}

impl ChangeSet {
    /// True when no field differs between the two states.
    pub fn is_empty(&self) -> bool {
        !self.provider_changed
            && self.screens_added.is_empty()
            && self.screens_removed.is_empty()
            && self.screens_updated.is_empty()
            && self.windowsets_added.is_empty()
            && self.windowsets_removed.is_empty()
            && self.windowsets_changed.is_empty()
            && self.projections_added.is_empty()
            && self.projections_removed.is_empty()
            && self.projections_changed.is_empty()
            && self.screen_projections_changed.is_empty()
            && self.windows_added.is_empty()
            && self.windows_removed.is_empty()
            && self.windows_changed.is_empty()
            && !self.focus_changed
            && !self.active_changed
            && !self.layout_changed
            && !self.degraded_changed
    }

    /// Convenience inverse of [`ChangeSet::is_empty`].
    pub fn has_changes(&self) -> bool {
        !self.is_empty()
    }

    /// Field diff for a specific windowset id, if present.
    pub fn windowset_change(&self, id: &str) -> Option<&WindowsetChange> {
        self.windowsets_changed.iter().find(|change| change.id == id)
    }

    /// Field diff for a specific window id, if present.
    pub fn window_change(&self, id: &str) -> Option<&ToplevelChange> {
        self.windows_changed.iter().find(|change| change.id == id)
    }
}

/// Compute the structural diff from `old` to `new`.
pub fn diff_states(old: &WmState, new: &WmState) -> ChangeSet {
    let mut diff = ChangeSet {
        provider_changed: old.provider != new.provider,
        focus_changed: old.focus != new.focus,
        layout_changed: old.layouts != new.layouts,
        degraded_changed: old.degraded != new.degraded,
        ..ChangeSet::default()
    };

    // Screens keyed by connector name.
    let old_screens: BTreeMap<&str, &Screen> =
        old.screens.iter().map(|s| (s.name.as_str(), s)).collect();
    let new_screens: BTreeMap<&str, &Screen> =
        new.screens.iter().map(|s| (s.name.as_str(), s)).collect();
    for (name, screen) in &new_screens {
        match old_screens.get(name) {
            None => diff.screens_added.push((*name).to_string()),
            Some(old_screen) if *old_screen != *screen => {
                diff.screens_updated.push((*name).to_string());
            }
            Some(_) => {}
        }
    }
    for name in old_screens.keys() {
        if !new_screens.contains_key(name) {
            diff.screens_removed.push((*name).to_string());
        }
    }

    // Windowsets keyed by id.
    let old_ws: BTreeMap<&str, &Windowset> =
        old.windowsets.iter().map(|w| (w.id.as_str(), w)).collect();
    let new_ws: BTreeMap<&str, &Windowset> =
        new.windowsets.iter().map(|w| (w.id.as_str(), w)).collect();
    for (id, ws) in &new_ws {
        match old_ws.get(id) {
            None => diff.windowsets_added.push((*id).to_string()),
            Some(old_ws) => {
                let fields = windowset_fields(old_ws, ws);
                if !fields.is_empty() {
                    if fields.contains(&WindowsetField::Active) {
                        diff.active_changed = true;
                    }
                    diff.windowsets_changed.push(WindowsetChange {
                        id: (*id).to_string(),
                        fields,
                    });
                }
            }
        }
    }
    for id in old_ws.keys() {
        if !new_ws.contains_key(id) {
            diff.windowsets_removed.push((*id).to_string());
        }
    }

    // Projections keyed by id.
    let old_proj: BTreeMap<&str, &WindowsetProjection> = old
        .projections
        .iter()
        .map(|p| (p.id.as_str(), p))
        .collect();
    let new_proj: BTreeMap<&str, &WindowsetProjection> = new
        .projections
        .iter()
        .map(|p| (p.id.as_str(), p))
        .collect();
    for (id, projection) in &new_proj {
        match old_proj.get(id) {
            None => diff.projections_added.push((*id).to_string()),
            Some(old_proj) => {
                let mut fields = Vec::new();
                if old_proj.screens != projection.screens {
                    fields.push(ProjectionField::Screens);
                }
                if old_proj.windowsets != projection.windowsets {
                    fields.push(ProjectionField::Windowsets);
                }
                if !fields.is_empty() {
                    diff.projections_changed.push(ProjectionChange {
                        id: (*id).to_string(),
                        fields,
                    });
                }
            }
        }
    }
    for id in old_proj.keys() {
        if !new_proj.contains_key(id) {
            diff.projections_removed.push((*id).to_string());
        }
    }

    // Internal screen projections keyed by screen name.
    let old_sp: BTreeMap<&str, &crate::model::ScreenProjection> = old
        .screen_projections
        .iter()
        .map(|p| (p.screen.as_str(), p))
        .collect();
    let new_sp: BTreeMap<&str, &crate::model::ScreenProjection> = new
        .screen_projections
        .iter()
        .map(|p| (p.screen.as_str(), p))
        .collect();
    for (screen, projection) in &new_sp {
        match old_sp.get(screen) {
            None => diff
                .screen_projections_changed
                .push((*screen).to_string()),
            Some(old_projection) if *old_projection != *projection => diff
                .screen_projections_changed
                .push((*screen).to_string()),
            Some(_) => {}
        }
    }
    for screen in old_sp.keys() {
        if !new_sp.contains_key(screen) {
            diff.screen_projections_changed
                .push((*screen).to_string());
        }
    }

    // Toplevel windows keyed by id.
    let old_win: BTreeMap<&str, &Toplevel> =
        old.windows.iter().map(|w| (w.id.as_str(), w)).collect();
    let new_win: BTreeMap<&str, &Toplevel> =
        new.windows.iter().map(|w| (w.id.as_str(), w)).collect();
    for (id, window) in &new_win {
        match old_win.get(id) {
            None => diff.windows_added.push((*id).to_string()),
            Some(old_window) => {
                let fields = toplevel_fields(old_window, window);
                if !fields.is_empty() {
                    diff.windows_changed.push(ToplevelChange {
                        id: (*id).to_string(),
                        fields,
                    });
                }
            }
        }
    }
    for id in old_win.keys() {
        if !new_win.contains_key(id) {
            diff.windows_removed.push((*id).to_string());
        }
    }

    diff
}

fn windowset_fields(old: &Windowset, new: &Windowset) -> Vec<WindowsetField> {
    let mut fields = Vec::new();
    if old.id != new.id {
        fields.push(WindowsetField::Id);
    }
    if old.name != new.name {
        fields.push(WindowsetField::Name);
    }
    if old.coordinates != new.coordinates {
        fields.push(WindowsetField::Coordinates);
    }
    if old.active != new.active {
        fields.push(WindowsetField::Active);
    }
    if old.projection != new.projection {
        fields.push(WindowsetField::Projection);
    }
    if old.should_display != new.should_display {
        fields.push(WindowsetField::ShouldDisplay);
    }
    if old.urgent != new.urgent {
        fields.push(WindowsetField::Urgent);
    }
    if old.can_activate != new.can_activate {
        fields.push(WindowsetField::CanActivate);
    }
    if old.can_deactivate != new.can_deactivate {
        fields.push(WindowsetField::CanDeactivate);
    }
    if old.can_remove != new.can_remove {
        fields.push(WindowsetField::CanRemove);
    }
    if old.can_set_projection != new.can_set_projection {
        fields.push(WindowsetField::CanSetProjection);
    }
    fields
}

fn toplevel_fields(old: &Toplevel, new: &Toplevel) -> Vec<ToplevelField> {
    let mut fields = Vec::new();
    if old.title != new.title {
        fields.push(ToplevelField::Title);
    }
    if old.app_id != new.app_id {
        fields.push(ToplevelField::AppId);
    }
    if old.pid != new.pid {
        fields.push(ToplevelField::Pid);
    }
    if old.workspace != new.workspace {
        fields.push(ToplevelField::Workspace);
    }
    if old.screen != new.screen {
        fields.push(ToplevelField::Screen);
    }
    if (old.x, old.y, old.width, old.height) != (new.x, new.y, new.width, new.height) {
        fields.push(ToplevelField::Geometry);
    }
    if old.floating != new.floating {
        fields.push(ToplevelField::Floating);
    }
    if old.fullscreen != new.fullscreen {
        fields.push(ToplevelField::Fullscreen);
    }
    if old.focused != new.focused {
        fields.push(ToplevelField::Focused);
    }
    if old.urgent != new.urgent {
        fields.push(ToplevelField::Urgent);
    }
    if old.mapped != new.mapped {
        fields.push(ToplevelField::Mapped);
    }
    fields
}
