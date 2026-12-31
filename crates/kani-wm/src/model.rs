// SPDX-License-Identifier: AGPL-3.0-only
//! Pure models mirroring the public `Quickshell.WindowManager` API plus the
//! generic workspace layout projections used by Kani.

use serde::{Deserialize, Serialize};

use crate::provider::ProviderKind;

/// Physical or logical output known to the window manager.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Screen {
    /// Unique output connector name (`DP-1`, `HDMI-A-1`, ...).
    pub name: String,
    /// Human readable output description.
    #[serde(default)]
    pub description: String,
    /// Logical width in surface-local pixels.
    #[serde(default)]
    pub width: u32,
    /// Logical height in surface-local pixels.
    #[serde(default)]
    pub height: u32,
    /// Scale factor (`1.0`, `1.5`, ...).
    #[serde(default = "default_scale")]
    pub scale: f32,
    /// Logical position on the compositor layout canvas.
    #[serde(default)]
    pub x: i32,
    /// Logical position on the compositor layout canvas.
    #[serde(default)]
    pub y: i32,
    /// Preferred/primary output hint.
    #[serde(default)]
    pub primary: bool,
}

fn default_scale() -> f32 {
    1.0
}

impl Screen {
    pub fn new(name: impl Into<String>, width: u32, height: u32) -> Self {
        let name = name.into();
        Self {
            description: name.clone(),
            name,
            width,
            height,
            scale: 1.0,
            x: 0,
            y: 0,
            primary: false,
        }
    }

    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    pub fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    pub fn with_position(mut self, x: i32, y: i32) -> Self {
        self.x = x;
        self.y = y;
        self
    }

    pub fn primary(mut self, primary: bool) -> Self {
        self.primary = primary;
        self
    }

    /// Build a screen from the scalar fields of a `kani_session::ScreenInfo`
    /// without introducing a dependency on the session crate.
    pub fn from_session_fields(
        name: impl Into<String>,
        width: u32,
        height: u32,
        scale: f32,
        primary: bool,
    ) -> Self {
        let name = name.into();
        Self {
            description: name.clone(),
            name,
            width,
            height,
            scale,
            x: 0,
            y: 0,
            primary,
        }
    }
}

/// Generic windowset (workspace/tag) matching `Quickshell.WindowManager`'s
/// `Windowset` properties.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Windowset {
    /// Persistent identifier of the windowset.
    pub id: String,
    /// Human readable name.
    pub name: String,
    /// N-dimensional coordinates; conventionally X, Y, Z.
    #[serde(default)]
    pub coordinates: Vec<i32>,
    /// Whether the windowset is currently active/visible.
    #[serde(default)]
    pub active: bool,
    /// Identifier of the `WindowsetProjection` this windowset belongs to.
    #[serde(default)]
    pub projection: Option<String>,
    /// Whether pickers should display this windowset.
    #[serde(default = "default_true")]
    pub should_display: bool,
    /// Whether a window in this windowset is marked urgent.
    #[serde(default)]
    pub urgent: bool,
    /// Whether the windowset supports `activate()`.
    #[serde(default)]
    pub can_activate: bool,
    /// Whether the windowset supports `deactivate()`.
    #[serde(default)]
    pub can_deactivate: bool,
    /// Whether the windowset supports `remove()`.
    #[serde(default)]
    pub can_remove: bool,
    /// Whether the windowset supports moving to another projection.
    #[serde(default)]
    pub can_set_projection: bool,
}

fn default_true() -> bool {
    true
}

/// Alias used by compositors/specs that call windowsets "workspaces".
pub type Workspace = Windowset;

impl Windowset {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            coordinates: Vec::new(),
            active: false,
            projection: None,
            should_display: true,
            urgent: false,
            can_activate: true,
            can_deactivate: false,
            can_remove: false,
            can_set_projection: false,
        }
    }

    pub fn with_coordinates(mut self, coordinates: impl Into<Vec<i32>>) -> Self {
        self.coordinates = coordinates.into();
        self
    }

    pub fn with_active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn with_projection(mut self, projection: impl Into<String>) -> Self {
        self.projection = Some(projection.into());
        self
    }

    pub fn with_should_display(mut self, should_display: bool) -> Self {
        self.should_display = should_display;
        self
    }

    pub fn with_urgent(mut self, urgent: bool) -> Self {
        self.urgent = urgent;
        self
    }

    pub fn with_capabilities(
        mut self,
        can_activate: bool,
        can_deactivate: bool,
        can_remove: bool,
        can_set_projection: bool,
    ) -> Self {
        self.can_activate = can_activate;
        self.can_deactivate = can_deactivate;
        self.can_remove = can_remove;
        self.can_set_projection = can_set_projection;
        self
    }
}

/// A set of screens that windowsets can occupy (`Workgroup` in
/// ext-workspace terminology).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowsetProjection {
    /// Provider-specific projection identifier.
    pub id: String,
    /// Screens spanned by the projection.
    #[serde(default)]
    pub screens: Vec<String>,
    /// Windowsets belonging to this projection (recomputed by the service).
    #[serde(default)]
    pub windowsets: Vec<String>,
}

/// Alias matching ext-workspace "workgroup" naming.
pub type Workgroup = WindowsetProjection;

impl WindowsetProjection {
    pub fn new(id: impl Into<String>, screens: impl Into<Vec<String>>) -> Self {
        Self {
            id: id.into(),
            screens: screens.into(),
            windowsets: Vec::new(),
        }
    }
}

/// Internal projection covering one screen and aggregating every windowset on
/// all provider projections that span that screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenProjection {
    /// Screen connector name.
    pub screen: String,
    /// Aggregate windowsets visible on the screen.
    #[serde(default)]
    pub windowsets: Vec<String>,
}

impl ScreenProjection {
    pub fn new(screen: impl Into<String>, windowsets: impl Into<Vec<String>>) -> Self {
        Self {
            screen: screen.into(),
            windowsets: windowsets.into(),
        }
    }
}

/// Focus/active state tracked alongside the windowset model.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusState {
    /// Currently focused screen/output, if known.
    #[serde(default)]
    pub focused_screen: Option<String>,
    /// Currently focused windowset id, if known.
    #[serde(default)]
    pub focused_workspace: Option<String>,
    /// Currently focused toplevel window id, if known.
    #[serde(default)]
    pub focused_window: Option<String>,
}

/// Toplevel application window tracked by a provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Toplevel {
    /// Provider-specific stable window identifier.
    pub id: String,
    /// Window title.
    #[serde(default)]
    pub title: String,
    /// Wayland app id / X11 class.
    #[serde(default)]
    pub app_id: String,
    /// Process id when the compositor exposes it.
    #[serde(default)]
    pub pid: Option<i32>,
    /// Windowset id the window belongs to.
    #[serde(default)]
    pub workspace: Option<String>,
    /// Screen connector name the window is on.
    #[serde(default)]
    pub screen: Option<String>,
    /// Window origin x.
    #[serde(default)]
    pub x: i32,
    /// Window origin y.
    #[serde(default)]
    pub y: i32,
    /// Window width.
    #[serde(default)]
    pub width: u32,
    /// Window height.
    #[serde(default)]
    pub height: u32,
    /// Floating (unmanaged) window.
    #[serde(default)]
    pub floating: bool,
    /// Fullscreen window.
    #[serde(default)]
    pub fullscreen: bool,
    /// Window is focused.
    #[serde(default)]
    pub focused: bool,
    /// Window requests attention.
    #[serde(default)]
    pub urgent: bool,
    /// Whether the compositor reports the window as mapped/visible.
    #[serde(default = "default_true")]
    pub mapped: bool,
}

impl Toplevel {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            app_id: String::new(),
            pid: None,
            workspace: None,
            screen: None,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            floating: false,
            fullscreen: false,
            focused: false,
            urgent: false,
            mapped: true,
        }
    }

    pub fn with_app_id(mut self, app_id: impl Into<String>) -> Self {
        self.app_id = app_id.into();
        self
    }

    pub fn with_geometry(mut self, x: i32, y: i32, width: u32, height: u32) -> Self {
        self.x = x;
        self.y = y;
        self.width = width;
        self.height = height;
        self
    }

    pub fn with_workspace(mut self, workspace: impl Into<String>) -> Self {
        self.workspace = Some(workspace.into());
        self
    }

    pub fn with_screen(mut self, screen: impl Into<String>) -> Self {
        self.screen = Some(screen.into());
        self
    }
}

/// Workspace layout axis for generic layout projections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LayoutAxis {
    /// Coordinates grow left-to-right across columns.
    Horizontal,
    /// Coordinates grow top-to-bottom across rows.
    Vertical,
}

/// One cell of a generic workspace layout projection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceLayoutCell {
    pub id: String,
    pub name: String,
    pub coordinates: Vec<i32>,
    pub row: u32,
    pub column: u32,
    pub active: bool,
    pub urgent: bool,
}

/// Generic grid projection of windowsets derived from their coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceLayout {
    pub axis: LayoutAxis,
    pub rows: u32,
    pub columns: u32,
    pub cells: Vec<WorkspaceLayoutCell>,
}

impl WorkspaceLayout {
    /// Project windowsets onto a row/column grid.
    ///
    /// `coordinates[0]` is X and `coordinates[1]` is Y (missing Y is 0;
    /// missing coordinates fall back to the list index). For
    /// `LayoutAxis::Horizontal` X selects columns and Y selects rows; for
    /// `LayoutAxis::Vertical` X selects rows and Y selects columns. Coordinates
    /// are normalized so the smallest row/column is zero.
    pub fn project(axis: LayoutAxis, windowsets: &[Windowset]) -> Self {
        if windowsets.is_empty() {
            return Self {
                axis,
                rows: 0,
                columns: 0,
                cells: Vec::new(),
            };
        }

        let mut raw: Vec<(usize, i64, i64)> = Vec::with_capacity(windowsets.len());
        for (index, ws) in windowsets.iter().enumerate() {
            let x = ws
                .coordinates
                .first()
                .map(|v| *v as i64)
                .unwrap_or(index as i64);
            let y = ws.coordinates.get(1).map(|v| *v as i64).unwrap_or(0);
            let (row, column) = match axis {
                LayoutAxis::Horizontal => (y, x),
                LayoutAxis::Vertical => (x, y),
            };
            raw.push((index, row, column));
        }

        let min_row = raw.iter().map(|(_, r, _)| *r).min().unwrap_or(0);
        let min_col = raw.iter().map(|(_, _, c)| *c).min().unwrap_or(0);

        let mut cells = Vec::with_capacity(windowsets.len());
        let mut max_row = 0u32;
        let mut max_col = 0u32;
        for (index, raw_row, raw_col) in raw {
            let ws = &windowsets[index];
            let row = clamp_u32(raw_row - min_row);
            let column = clamp_u32(raw_col - min_col);
            max_row = max_row.max(row);
            max_col = max_col.max(column);
            cells.push(WorkspaceLayoutCell {
                id: ws.id.clone(),
                name: ws.name.clone(),
                coordinates: ws.coordinates.clone(),
                row,
                column,
                active: ws.active,
                urgent: ws.urgent,
            });
        }

        cells.sort_by(|a, b| {
            (a.row, a.column, a.id.as_str()).cmp(&(b.row, b.column, b.id.as_str()))
        });

        Self {
            axis,
            rows: max_row.saturating_add(1),
            columns: max_col.saturating_add(1),
            cells,
        }
    }

    pub fn cell(&self, id: &str) -> Option<&WorkspaceLayoutCell> {
        self.cells.iter().find(|cell| cell.id == id)
    }
}

fn clamp_u32(value: i64) -> u32 {
    if value <= 0 {
        0
    } else if value >= u32::MAX as i64 {
        u32::MAX - 1
    } else {
        value as u32
    }
}

/// Reason why the unified window manager service is degraded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DegradationCode {
    /// No WM provider is attached or detected.
    NoProvider,
    /// The provider socket/IPC could not be reached or queried.
    ProviderUnavailable,
    /// The provider returned malformed or unsupported protocol data.
    ProtocolError,
    /// A partial state was kept after an error.
    PartialState,
}

/// Human readable degradation state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Degradation {
    pub code: DegradationCode,
    pub message: String,
}

impl Degradation {
    pub fn new(code: DegradationCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Unified window manager model consumed by the QML layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WmState {
    /// Active provider backend.
    #[serde(default)]
    pub provider: Option<ProviderKind>,
    /// Screens in deterministic name order.
    #[serde(default)]
    pub screens: Vec<Screen>,
    /// Windowsets in deterministic `(coordinates, id)` order.
    #[serde(default)]
    pub windowsets: Vec<Windowset>,
    /// Provider projections in deterministic id order.
    #[serde(default)]
    pub projections: Vec<WindowsetProjection>,
    /// Per-screen internal projections.
    #[serde(default)]
    pub screen_projections: Vec<ScreenProjection>,
    /// Toplevel windows in deterministic id order.
    #[serde(default)]
    pub windows: Vec<Toplevel>,
    /// Focus/active state.
    #[serde(default)]
    pub focus: FocusState,
    /// Generic horizontal and vertical workspace layouts.
    #[serde(default)]
    pub layouts: Vec<WorkspaceLayout>,
    /// Degradation information when the provider is unavailable/partial.
    #[serde(default)]
    pub degraded: Option<Degradation>,
}

impl Default for WmState {
    fn default() -> Self {
        Self {
            provider: None,
            screens: Vec::new(),
            windowsets: Vec::new(),
            projections: Vec::new(),
            screen_projections: Vec::new(),
            windows: Vec::new(),
            focus: FocusState::default(),
            layouts: Vec::new(),
            degraded: None,
        }
    }
}

impl WmState {
    /// State produced when no provider is available.
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            degraded: Some(Degradation::new(DegradationCode::NoProvider, reason)),
            ..Self::default()
        }
    }

    pub fn windowset(&self, id: &str) -> Option<&Windowset> {
        self.windowsets.iter().find(|ws| ws.id == id)
    }

    pub fn projection(&self, id: &str) -> Option<&WindowsetProjection> {
        self.projections.iter().find(|p| p.id == id)
    }

    pub fn screen_projection(&self, screen: &str) -> Option<&ScreenProjection> {
        self.screen_projections
            .iter()
            .find(|p| p.screen == screen)
    }

    pub fn layout(&self, axis: LayoutAxis) -> Option<&WorkspaceLayout> {
        self.layouts.iter().find(|layout| layout.axis == axis)
    }

    pub fn window(&self, id: &str) -> Option<&Toplevel> {
        self.windows.iter().find(|window| window.id == id)
    }

    pub fn screen(&self, name: &str) -> Option<&Screen> {
        self.screens.iter().find(|screen| screen.name == name)
    }

    pub fn is_degraded(&self) -> bool {
        self.degraded.is_some()
    }
}
