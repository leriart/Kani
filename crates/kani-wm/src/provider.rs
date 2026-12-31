// SPDX-License-Identifier: AGPL-3.0-only
//! Provider abstraction shared by every window manager backend.

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::model::{FocusState, Screen, Toplevel, Windowset, WindowsetProjection};

/// Window manager/compositor backend kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// Hyprland IPC request/event sockets.
    Hyprland,
    /// Sway/i3 i3-ipc socket.
    I3,
    /// niri newline-delimited JSON IPC socket.
    Niri,
    /// Wayland `ext-workspace-v1` protocol adapter.
    ExtWorkspace,
    /// In-memory provider used by deterministic tests and embedders.
    Static,
}

impl ProviderKind {
    /// Short stable identifier used in configuration and logs.
    pub const fn name(self) -> &'static str {
        match self {
            ProviderKind::Hyprland => "hyprland",
            ProviderKind::I3 => "i3",
            ProviderKind::Niri => "niri",
            ProviderKind::ExtWorkspace => "ext-workspace",
            ProviderKind::Static => "static",
        }
    }

    /// Parse identifiers accepted by `KANI_WM_PROVIDER` and tests.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "hyprland" | "hypr" => Some(ProviderKind::Hyprland),
            "i3" | "sway" | "i3-ipc" => Some(ProviderKind::I3),
            "niri" => Some(ProviderKind::Niri),
            "ext-workspace" | "ext_workspace" | "extworkspace" | "wayland" => {
                Some(ProviderKind::ExtWorkspace)
            }
            "static" | "mock" => Some(ProviderKind::Static),
            _ => None,
        }
    }
}

/// Provider-level capabilities used for validation and UI affordances.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCapabilities {
    pub activate: bool,
    pub deactivate: bool,
    pub remove: bool,
    pub set_projection: bool,
    pub create: bool,
    pub rename: bool,
    pub toplevels: bool,
    pub events: bool,
}

impl Default for ProviderCapabilities {
    fn default() -> Self {
        Self {
            activate: true,
            deactivate: false,
            remove: false,
            set_projection: false,
            create: false,
            rename: false,
            toplevels: false,
            events: true,
        }
    }
}

impl ProviderCapabilities {
    pub const fn all() -> Self {
        Self {
            activate: true,
            deactivate: true,
            remove: true,
            set_projection: true,
            create: true,
            rename: true,
            toplevels: true,
            events: true,
        }
    }
}

/// Full state snapshot returned by a provider.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSnapshot {
    #[serde(default)]
    pub screens: Vec<Screen>,
    #[serde(default)]
    pub projections: Vec<WindowsetProjection>,
    #[serde(default)]
    pub windowsets: Vec<Windowset>,
    #[serde(default)]
    pub windows: Vec<Toplevel>,
    #[serde(default)]
    pub focus: FocusState,
}

/// Incremental event emitted by a provider into the unified service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProviderEvent {
    /// Replace the whole provider snapshot.
    Snapshot { snapshot: ProviderSnapshot },
    /// Insert or replace a windowset.
    WorkspaceUpsert { workspace: Windowset },
    /// Replace the complete windowset list (niri `WorkspacesChanged`, refresh).
    WorkspacesReplaced { workspaces: Vec<Windowset> },
    /// Remove a windowset by id.
    WorkspaceRemove { id: String },
    /// Change the active flag of a windowset.
    WorkspaceActive { id: String, active: bool },
    /// Change the urgency flag of a windowset.
    WorkspaceUrgent { id: String, urgent: bool },
    /// Rename a windowset.
    WorkspaceName { id: String, name: String },
    /// Insert or replace a projection.
    ProjectionUpsert { projection: WindowsetProjection },
    /// Remove a projection by id.
    ProjectionRemove { id: String },
    /// Insert or replace a screen.
    ScreenUpsert { screen: Screen },
    /// Remove a screen by name.
    ScreenRemove { name: String },
    /// Insert or replace a toplevel window.
    WindowUpsert { window: Toplevel },
    /// Replace the complete toplevel list (niri `WindowsChanged`).
    WindowsReplaced { windows: Vec<Toplevel> },
    /// Remove a toplevel window by id.
    WindowRemove { id: String },
    /// Replace focus/active state.
    FocusChanged { focus: FocusState },
    /// Ask the service to fetch a fresh provider snapshot before continuing.
    ResyncRequired,
}

/// Normalized command dispatched by the service to a provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WmCommand {
    /// Activate a windowset/workspace.
    Activate { workspace: String },
    /// Deactivate a windowset/workspace.
    Deactivate { workspace: String },
    /// Remove/destroy a windowset/workspace.
    Remove { workspace: String },
    /// Assign a windowset to an existing provider projection.
    AssignProjection { workspace: String, projection: String },
    /// Create a workspace, optionally on a projection.
    Create {
        name: String,
        #[serde(default)]
        projection: Option<String>,
    },
    /// Rename a workspace.
    Rename { workspace: String, name: String },
}

/// Backend provider interface implemented by every compositor adapter.
///
/// Implementations must not connect to live sockets from constructors:
/// [`crate::providers::hyprland::HyprlandProvider::connect`] and friends are
/// explicit entry points, while `from_transport`/`new` accept injected
/// transports for headless tests.
pub trait WmProvider {
    /// Backend identity.
    fn kind(&self) -> ProviderKind;

    /// Provider capabilities.
    fn capabilities(&self) -> ProviderCapabilities;

    /// Query the current full snapshot.
    fn snapshot(&mut self) -> Result<ProviderSnapshot>;

    /// Drain pending provider events without blocking.
    fn poll_events(&mut self) -> Result<Vec<ProviderEvent>>;

    /// Dispatch a normalized command to the compositor.
    fn dispatch(&mut self, command: &WmCommand) -> Result<()>;
}
