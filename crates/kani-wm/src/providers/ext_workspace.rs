// SPDX-License-Identifier: AGPL-3.0-only
//! Pure `ext-workspace-v1` adapter stub.
//!
//! The adapter mirrors the protocol's handle events and atomic `done` commit
//! semantics without depending on a live Wayland connection. The Wayland
//! registry/glue (for example in `kani-wayland`) forwards protocol events
//! into [`ExtWorkspaceAdapter::apply_event`] and drains normalized commands
//! from [`ExtWorkspaceProvider::take_commands`].

use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::error::{Result, WmError};
use crate::model::{FocusState, Screen, Windowset, WindowsetProjection};
use crate::provider::{
    ProviderCapabilities, ProviderEvent, ProviderKind, ProviderSnapshot, WmCommand, WmProvider,
};

pub const EXT_WORKSPACE_STATE_ACTIVE: u32 = 1;
pub const EXT_WORKSPACE_STATE_URGENT: u32 = 2;
pub const EXT_WORKSPACE_STATE_HIDDEN: u32 = 4;

pub const EXT_WORKSPACE_CAPABILITY_ACTIVATE: u32 = 1;
pub const EXT_WORKSPACE_CAPABILITY_DEACTIVATE: u32 = 2;
pub const EXT_WORKSPACE_CAPABILITY_REMOVE: u32 = 4;
pub const EXT_WORKSPACE_CAPABILITY_ASSIGN: u32 = 8;

pub const EXT_WORKSPACE_GROUP_CAPABILITY_CREATE: u32 = 1;

/// Decoded `ext_workspace_handle_v1.state` bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtWorkspaceFlags {
    pub active: bool,
    pub urgent: bool,
    pub hidden: bool,
}

impl ExtWorkspaceFlags {
    pub fn from_bits(bits: u32) -> Self {
        Self {
            active: bits & EXT_WORKSPACE_STATE_ACTIVE != 0,
            urgent: bits & EXT_WORKSPACE_STATE_URGENT != 0,
            hidden: bits & EXT_WORKSPACE_STATE_HIDDEN != 0,
        }
    }
}

/// Decoded `ext_workspace_handle_v1.capabilities` bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtWorkspaceCaps {
    pub activate: bool,
    pub deactivate: bool,
    pub remove: bool,
    pub assign: bool,
}

impl ExtWorkspaceCaps {
    pub fn from_bits(bits: u32) -> Self {
        Self {
            activate: bits & EXT_WORKSPACE_CAPABILITY_ACTIVATE != 0,
            deactivate: bits & EXT_WORKSPACE_CAPABILITY_DEACTIVATE != 0,
            remove: bits & EXT_WORKSPACE_CAPABILITY_REMOVE != 0,
            assign: bits & EXT_WORKSPACE_CAPABILITY_ASSIGN != 0,
        }
    }
}

/// Mirrors an `ext_workspace_group_handle_v1` object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtWorkspaceGroup {
    pub handle: u32,
    #[serde(default)]
    pub screens: Vec<String>,
    #[serde(default)]
    pub can_create_workspace: bool,
    #[serde(default)]
    pub workspaces: Vec<u32>,
}

impl ExtWorkspaceGroup {
    fn new(handle: u32) -> Self {
        Self {
            handle,
            screens: Vec::new(),
            can_create_workspace: false,
            workspaces: Vec::new(),
        }
    }
}

/// Mirrors an `ext_workspace_handle_v1` object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtWorkspaceRecord {
    pub handle: u32,
    #[serde(default)]
    pub workspace_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub coordinates: Vec<i32>,
    #[serde(default)]
    pub state: ExtWorkspaceFlags,
    #[serde(default)]
    pub capabilities: ExtWorkspaceCaps,
    #[serde(default)]
    pub group: Option<u32>,
}

impl ExtWorkspaceRecord {
    fn new(handle: u32) -> Self {
        Self {
            handle,
            workspace_id: String::new(),
            name: String::new(),
            coordinates: Vec::new(),
            state: ExtWorkspaceFlags::default(),
            capabilities: ExtWorkspaceCaps::default(),
            group: None,
        }
    }
}

/// Protocol events accepted by the pure adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtWorkspaceEvent {
    WorkspaceCreated { handle: u32 },
    WorkspaceId { handle: u32, id: String },
    WorkspaceName { handle: u32, name: String },
    WorkspaceCoordinates { handle: u32, coordinates: Vec<i32> },
    WorkspaceState { handle: u32, bits: u32 },
    WorkspaceCapabilities { handle: u32, bits: u32 },
    WorkspaceRemoved { handle: u32 },
    GroupCreated { handle: u32 },
    GroupCapabilities { handle: u32, bits: u32 },
    GroupOutputEnter { handle: u32, output: String },
    GroupOutputLeave { handle: u32, output: String },
    GroupWorkspaceEnter { group: u32, workspace: u32 },
    GroupWorkspaceLeave { group: u32, workspace: u32 },
    GroupRemoved { handle: u32 },
    /// `ext_workspace_manager_v1.done`: atomically commit pending changes.
    Done,
    /// `ext_workspace_manager_v1.finished`.
    Finished,
}

/// Pure ext-workspace protocol state machine with batched `done` commits.
#[derive(Debug, Clone)]
pub struct ExtWorkspaceAdapter {
    screens: Vec<Screen>,
    pending_groups: BTreeMap<u32, ExtWorkspaceGroup>,
    pending_workspaces: BTreeMap<u32, ExtWorkspaceRecord>,
    committed_groups: BTreeMap<u32, ExtWorkspaceGroup>,
    committed_workspaces: BTreeMap<u32, ExtWorkspaceRecord>,
    finished: bool,
}

impl Default for ExtWorkspaceAdapter {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

impl ExtWorkspaceAdapter {
    pub fn new(screens: Vec<Screen>) -> Self {
        Self {
            screens,
            pending_groups: BTreeMap::new(),
            pending_workspaces: BTreeMap::new(),
            committed_groups: BTreeMap::new(),
            committed_workspaces: BTreeMap::new(),
            finished: false,
        }
    }

    /// Update the output list mapping to session screens.
    pub fn set_screens(&mut self, screens: Vec<Screen>) {
        self.screens = screens;
    }

    pub fn screens(&self) -> &[Screen] {
        &self.screens
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    pub fn committed_groups(&self) -> &BTreeMap<u32, ExtWorkspaceGroup> {
        &self.committed_groups
    }

    pub fn committed_workspaces(&self) -> &BTreeMap<u32, ExtWorkspaceRecord> {
        &self.committed_workspaces
    }

    fn workspace_mut(&mut self, handle: u32) -> &mut ExtWorkspaceRecord {
        self.pending_workspaces
            .entry(handle)
            .or_insert_with(|| ExtWorkspaceRecord::new(handle))
    }

    fn group_mut(&mut self, handle: u32) -> &mut ExtWorkspaceGroup {
        self.pending_groups
            .entry(handle)
            .or_insert_with(|| ExtWorkspaceGroup::new(handle))
    }

    /// Apply one protocol event. Returns `Ok(true)` when `Done` committed a
    /// new snapshot.
    pub fn apply_event(&mut self, event: ExtWorkspaceEvent) -> Result<bool> {
        match event {
            ExtWorkspaceEvent::WorkspaceCreated { handle } => {
                self.workspace_mut(handle);
            }
            ExtWorkspaceEvent::WorkspaceId { handle, id } => {
                self.workspace_mut(handle).workspace_id = id;
            }
            ExtWorkspaceEvent::WorkspaceName { handle, name } => {
                self.workspace_mut(handle).name = name;
            }
            ExtWorkspaceEvent::WorkspaceCoordinates {
                handle,
                coordinates,
            } => {
                self.workspace_mut(handle).coordinates = coordinates;
            }
            ExtWorkspaceEvent::WorkspaceState { handle, bits } => {
                self.workspace_mut(handle).state = ExtWorkspaceFlags::from_bits(bits);
            }
            ExtWorkspaceEvent::WorkspaceCapabilities { handle, bits } => {
                self.workspace_mut(handle).capabilities = ExtWorkspaceCaps::from_bits(bits);
            }
            ExtWorkspaceEvent::WorkspaceRemoved { handle } => {
                if let Some(group) = self.pending_workspaces.remove(&handle) {
                    if let Some(group_handle) = group.group {
                        if let Some(group) = self.pending_groups.get_mut(&group_handle) {
                            group.workspaces.retain(|workspace| *workspace != handle);
                        }
                    }
                }
            }
            ExtWorkspaceEvent::GroupCreated { handle } => {
                self.group_mut(handle);
            }
            ExtWorkspaceEvent::GroupCapabilities { handle, bits } => {
                self.group_mut(handle).can_create_workspace =
                    bits & EXT_WORKSPACE_GROUP_CAPABILITY_CREATE != 0;
            }
            ExtWorkspaceEvent::GroupOutputEnter { handle, output } => {
                let group = self.group_mut(handle);
                if !group.screens.contains(&output) {
                    group.screens.push(output);
                }
            }
            ExtWorkspaceEvent::GroupOutputLeave { handle, output } => {
                let group = self.group_mut(handle);
                group.screens.retain(|screen| screen != &output);
            }
            ExtWorkspaceEvent::GroupWorkspaceEnter { group, workspace } => {
                let group_obj = self.group_mut(group);
                if !group_obj.workspaces.contains(&workspace) {
                    group_obj.workspaces.push(workspace);
                }
                self.workspace_mut(workspace).group = Some(group);
            }
            ExtWorkspaceEvent::GroupWorkspaceLeave { group, workspace } => {
                if let Some(group_obj) = self.pending_groups.get_mut(&group) {
                    group_obj.workspaces.retain(|ws| *ws != workspace);
                }
                if let Some(ws) = self.pending_workspaces.get_mut(&workspace) {
                    if ws.group == Some(group) {
                        ws.group = None;
                    }
                }
            }
            ExtWorkspaceEvent::GroupRemoved { handle } => {
                self.pending_groups.remove(&handle);
                for ws in self.pending_workspaces.values_mut() {
                    if ws.group == Some(handle) {
                        ws.group = None;
                    }
                }
            }
            ExtWorkspaceEvent::Done => {
                self.committed_groups = self.pending_groups.clone();
                self.committed_workspaces = self.pending_workspaces.clone();
                return Ok(true);
            }
            ExtWorkspaceEvent::Finished => {
                self.finished = true;
            }
        }
        Ok(false)
    }

    /// Committed snapshot in provider form; pending changes are not visible
    /// until [`ExtWorkspaceEvent::Done`] is applied.
    pub fn snapshot(&self) -> ProviderSnapshot {
        let mut projections: Vec<WindowsetProjection> = self
            .committed_groups
            .values()
            .map(|group| {
                WindowsetProjection::new(
                    format!("group:{}", group.handle),
                    group.screens.clone(),
                )
            })
            .collect();
        let mut windowsets: Vec<Windowset> = Vec::new();
        for workspace in self.committed_workspaces.values() {
            let id = if workspace.workspace_id.is_empty() {
                format!("workspace-{}", workspace.handle)
            } else {
                workspace.workspace_id.clone()
            };
            let name = if workspace.name.is_empty() {
                id.clone()
            } else {
                workspace.name.clone()
            };
            let mut ws = Windowset::new(id.clone(), name)
                .with_coordinates(workspace.coordinates.clone())
                .with_active(workspace.state.active)
                .with_urgent(workspace.state.urgent)
                .with_should_display(!workspace.state.hidden)
                .with_capabilities(
                    workspace.capabilities.activate,
                    workspace.capabilities.deactivate,
                    workspace.capabilities.remove,
                    workspace.capabilities.assign,
                );
            if let Some(group) = workspace.group {
                let projection_id = format!("group:{group}");
                if !projections.iter().any(|p| p.id == projection_id) {
                    projections.push(WindowsetProjection::new(
                        projection_id.clone(),
                        Vec::new(),
                    ));
                }
                ws.projection = Some(projection_id);
            }
            windowsets.push(ws);
        }

        let focused_workspace = windowsets
            .iter()
            .find(|ws| ws.active)
            .map(|ws| ws.id.clone());
        let focused_screen = focused_workspace.as_ref().and_then(|workspace_id| {
            let ws = windowsets.iter().find(|ws| &ws.id == workspace_id)?;
            let projection_id = ws.projection.as_ref()?;
            let projection = projections
                .iter()
                .find(|projection| &projection.id == projection_id)?;
            projection.screens.first().cloned()
        });

        ProviderSnapshot {
            screens: self.screens.clone(),
            projections,
            windowsets,
            windows: Vec::new(),
            focus: FocusState {
                focused_screen,
                focused_workspace,
                focused_window: None,
            },
        }
    }

    pub fn workspace_by_id(&self, id: &str) -> Option<&ExtWorkspaceRecord> {
        self.committed_workspaces.values().find(|ws| {
            (if ws.workspace_id.is_empty() {
                format!("workspace-{}", ws.handle)
            } else {
                ws.workspace_id.clone()
            }) == id
        })
    }

    pub fn group_by_id(&self, id: &str) -> Option<&ExtWorkspaceGroup> {
        let handle: u32 = id.strip_prefix("group:")?.parse().ok()?;
        self.committed_groups.get(&handle)
    }
}

/// `ext-workspace-v1` provider backed by the pure adapter.
pub struct ExtWorkspaceProvider {
    adapter: ExtWorkspaceAdapter,
    capabilities: ProviderCapabilities,
    pending_events: VecDeque<ProviderEvent>,
    commands: Vec<WmCommand>,
}

impl ExtWorkspaceProvider {
    /// Explicit live entry point matching the other WM providers. The
    /// ext-workspace protocol arrives through the Wayland registry rather than
    /// a Unix socket, so connecting simply prepares the provider to receive
    /// `ExtWorkspaceEvent`s from the registry glue.
    pub fn connect(screens: Vec<Screen>) -> Self {
        Self::new(screens)
    }

    pub fn new(screens: Vec<Screen>) -> Self {
        Self {
            adapter: ExtWorkspaceAdapter::new(screens),
            capabilities: ProviderCapabilities {
                activate: true,
                deactivate: true,
                remove: true,
                set_projection: true,
                create: true,
                rename: false,
                toplevels: false,
                events: true,
            },
            pending_events: VecDeque::new(),
            commands: Vec::new(),
        }
    }

    /// Update session screens; queues a snapshot event for the next poll.
    pub fn sync_screens(&mut self, screens: Vec<Screen>) {
        self.adapter.set_screens(screens);
        let snapshot = self.adapter.snapshot();
        self.pending_events
            .push_back(ProviderEvent::Snapshot { snapshot });
    }

    /// Apply one protocol event; on `Done` a full snapshot event is queued.
    pub fn push_event(&mut self, event: ExtWorkspaceEvent) -> Result<()> {
        if self.adapter.apply_event(event)? {
            let snapshot = self.adapter.snapshot();
            self.pending_events
                .push_back(ProviderEvent::Snapshot { snapshot });
        }
        Ok(())
    }

    pub fn adapter(&self) -> &ExtWorkspaceAdapter {
        &self.adapter
    }

    /// Commands queued for the Wayland protocol glue.
    pub fn queued_commands(&self) -> &[WmCommand] {
        &self.commands
    }

    /// Drain commands to forward to `ext_workspace_handle_v1`/group requests.
    pub fn take_commands(&mut self) -> Vec<WmCommand> {
        std::mem::take(&mut self.commands)
    }
}

impl WmProvider for ExtWorkspaceProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::ExtWorkspace
    }

    fn capabilities(&self) -> ProviderCapabilities {
        self.capabilities
    }

    fn snapshot(&mut self) -> Result<ProviderSnapshot> {
        Ok(self.adapter.snapshot())
    }

    fn poll_events(&mut self) -> Result<Vec<ProviderEvent>> {
        Ok(self.pending_events.drain(..).collect())
    }

    fn dispatch(&mut self, command: &WmCommand) -> Result<()> {
        match command {
            WmCommand::Activate { workspace } => {
                if self.adapter.workspace_by_id(workspace).is_none() {
                    return Err(WmError::NotFound(format!("windowset '{workspace}'")));
                }
                if !self
                    .adapter
                    .workspace_by_id(workspace)
                    .is_some_and(|ws| ws.capabilities.activate)
                {
                    return Err(WmError::Unsupported(format!(
                        "windowset '{workspace}' cannot be activated"
                    )));
                }
            }
            WmCommand::Deactivate { workspace } => {
                let ws = self
                    .adapter
                    .workspace_by_id(workspace)
                    .ok_or_else(|| WmError::NotFound(format!("windowset '{workspace}'")))?;
                if !ws.capabilities.deactivate {
                    return Err(WmError::Unsupported(format!(
                        "windowset '{workspace}' cannot be deactivated"
                    )));
                }
            }
            WmCommand::Remove { workspace } => {
                let ws = self
                    .adapter
                    .workspace_by_id(workspace)
                    .ok_or_else(|| WmError::NotFound(format!("windowset '{workspace}'")))?;
                if !ws.capabilities.remove {
                    return Err(WmError::Unsupported(format!(
                        "windowset '{workspace}' cannot be removed"
                    )));
                }
            }
            WmCommand::AssignProjection {
                workspace,
                projection,
            } => {
                let ws = self
                    .adapter
                    .workspace_by_id(workspace)
                    .ok_or_else(|| WmError::NotFound(format!("windowset '{workspace}'")))?;
                if !ws.capabilities.assign {
                    return Err(WmError::Unsupported(format!(
                        "windowset '{workspace}' cannot change projection"
                    )));
                }
                if self.adapter.group_by_id(projection).is_none() {
                    return Err(WmError::NotFound(format!(
                        "windowset projection '{projection}'"
                    )));
                }
            }
            WmCommand::Create { name, projection } => {
                if name.trim().is_empty() {
                    return Err(WmError::InvalidState("empty workspace name".into()));
                }
                let group = match projection {
                    Some(projection) => Some(
                        self.adapter
                            .group_by_id(projection)
                            .ok_or_else(|| {
                                WmError::NotFound(format!(
                                    "windowset projection '{projection}'"
                                ))
                            })?,
                    ),
                    None => self
                        .adapter
                        .committed_groups()
                        .values()
                        .find(|group| group.can_create_workspace),
                };
                if !group.is_some_and(|group| group.can_create_workspace) {
                    return Err(WmError::Unsupported(
                        "no ext-workspace group allows creating workspaces".into(),
                    ));
                }
            }
            WmCommand::Rename { .. } => {
                return Err(WmError::Unsupported(
                    "ext-workspace has no workspace rename request".into(),
                ));
            }
        }
        self.commands.push(command.clone());
        Ok(())
    }
}
