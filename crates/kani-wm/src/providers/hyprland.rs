// SPDX-License-Identifier: AGPL-3.0-only
//! Hyprland IPC provider: `hyprctl -j` JSON parsing, request/event socket
//! transports, command encoding and pure event parsing/mapping.

use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{Result, WmError};
use crate::model::{FocusState, Screen, Toplevel, Windowset, WindowsetProjection};
use crate::provider::{
    ProviderCapabilities, ProviderEvent, ProviderKind, ProviderSnapshot, WmCommand, WmProvider,
};
use crate::registry::WmEnvironment;

/// Resolved Hyprland request (`hyprctl`) and event (`socket2`) sockets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HyprlandPaths {
    pub request_socket: PathBuf,
    pub event_socket: PathBuf,
}

impl HyprlandPaths {
    /// Resolve socket paths from `HYPRLAND_INSTANCE_SIGNATURE` and
    /// `XDG_RUNTIME_DIR` (falling back to `/tmp/hypr`).
    pub fn from_environment(env: &WmEnvironment) -> Option<Self> {
        Self::candidates(env).into_iter().next()
    }

    /// All plausible socket locations, XDG runtime dir first.
    pub fn candidates(env: &WmEnvironment) -> Vec<Self> {
        let Some(signature) = env
            .hyprland_instance_signature
            .as_deref()
            .filter(|s| !s.is_empty())
        else {
            return Vec::new();
        };
        let mut bases: Vec<PathBuf> = Vec::new();
        if let Some(runtime) = &env.xdg_runtime_dir {
            bases.push(PathBuf::from(runtime).join("hypr").join(signature));
        }
        let tmp = PathBuf::from("/tmp/hypr").join(signature);
        if !bases.iter().any(|base| base == &tmp) {
            bases.push(tmp);
        }
        bases
            .into_iter()
            .map(|base| Self {
                request_socket: base.join(".socket.sock"),
                event_socket: base.join(".socket2.sock"),
            })
            .collect()
    }

    /// Pick the first candidate whose request socket exists, falling back to
    /// the first candidate so callers still get an explicit connection error.
    pub fn resolve(env: &WmEnvironment) -> Option<Self> {
        let candidates = Self::candidates(env);
        let first = candidates.first().cloned();
        candidates
            .into_iter()
            .find(|paths| paths.request_socket.exists())
            .or(first)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HyprlandWorkspaceRef {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HyprlandMonitor {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub x: i64,
    #[serde(default)]
    pub y: i64,
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default)]
    pub focused: bool,
    #[serde(default, rename = "activeWorkspace")]
    pub active_workspace: Option<HyprlandWorkspaceRef>,
}

fn default_scale() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HyprlandWorkspaceRaw {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub monitor: String,
    #[serde(default, rename = "monitorID")]
    pub monitor_id: Option<i64>,
    #[serde(default)]
    pub windows: u32,
    #[serde(default, rename = "hasfullscreen")]
    pub has_fullscreen: bool,
    #[serde(default, rename = "ispersistent")]
    pub is_persistent: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HyprlandClientRaw {
    #[serde(default)]
    pub address: String,
    #[serde(default = "default_true")]
    pub mapped: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub at: [i64; 2],
    #[serde(default)]
    pub size: [i64; 2],
    #[serde(default)]
    pub workspace: Option<HyprlandWorkspaceRef>,
    #[serde(default)]
    pub floating: bool,
    #[serde(default)]
    pub fullscreen: i32,
    #[serde(default)]
    pub pid: Option<i32>,
    #[serde(default)]
    pub title: String,
    #[serde(default, rename = "class")]
    pub class: String,
    #[serde(default, rename = "initialClass")]
    pub initial_class: String,
    #[serde(default)]
    pub monitor: Option<i64>,
    #[serde(default, rename = "focusHistoryID")]
    pub focus_history_id: Option<i32>,
}

fn default_true() -> bool {
    true
}

/// Parse the JSON returned by `hyprctl -j monitors`.
pub fn parse_monitors(json: &str) -> Result<Vec<HyprlandMonitor>> {
    Ok(serde_json::from_str(json)?)
}

/// Parse the JSON returned by `hyprctl -j workspaces`.
pub fn parse_workspaces(json: &str) -> Result<Vec<HyprlandWorkspaceRaw>> {
    Ok(serde_json::from_str(json)?)
}

/// Parse the JSON returned by `hyprctl -j clients`.
pub fn parse_clients(json: &str) -> Result<Vec<HyprlandClientRaw>> {
    Ok(serde_json::from_str(json)?)
}

/// Parse the JSON returned by `hyprctl -j activewindow` (empty object/null
/// means no active window).
pub fn parse_active_window(json: &str) -> Result<Option<HyprlandClientRaw>> {
    let trimmed = json.trim();
    if trimmed.is_empty() || trimmed == "null" || trimmed == "{}" {
        return Ok(None);
    }
    let client: HyprlandClientRaw = serde_json::from_str(trimmed)?;
    if client.address.is_empty() {
        Ok(None)
    } else {
        Ok(Some(client))
    }
}

fn workspace_key(id: i64, name: &str) -> String {
    if name.is_empty() {
        id.to_string()
    } else {
        name.to_string()
    }
}

fn clamp_i32(value: i64) -> i32 {
    value.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

fn clamp_u32(value: i64) -> u32 {
    value.clamp(0, u32::MAX as i64) as u32
}

/// Build a normalized provider snapshot from the four `j/` IPC payloads.
pub fn snapshot_from_json(
    monitors_json: &str,
    workspaces_json: &str,
    clients_json: &str,
    active_window_json: Option<&str>,
) -> Result<ProviderSnapshot> {
    let monitors = parse_monitors(monitors_json)?;
    let workspaces = parse_workspaces(workspaces_json)?;
    let clients = parse_clients(clients_json)?;
    let active_window = match active_window_json {
        Some(json) => parse_active_window(json)?,
        None => None,
    };

    let active_address = active_window
        .as_ref()
        .map(|client| client.address.clone())
        .filter(|address| !address.is_empty());

    // Screens from monitors.
    let screens: Vec<Screen> = monitors
        .iter()
        .map(|monitor| Screen {
            name: monitor.name.clone(),
            description: if monitor.description.is_empty() {
                monitor.name.clone()
            } else {
                monitor.description.clone()
            },
            width: monitor.width,
            height: monitor.height,
            scale: if monitor.scale > 0.0 {
                monitor.scale
            } else {
                1.0
            },
            x: clamp_i32(monitor.x),
            y: clamp_i32(monitor.y),
            primary: false,
        })
        .collect();

    let focused_monitor = monitors.iter().find(|monitor| monitor.focused);
    let focused_workspace_key = focused_monitor
        .and_then(|monitor| monitor.active_workspace.as_ref())
        .map(|ws| workspace_key(ws.id, &ws.name));

    let active_keys: Vec<String> = monitors
        .iter()
        .filter_map(|monitor| monitor.active_workspace.as_ref())
        .map(|ws| workspace_key(ws.id, &ws.name))
        .collect();

    // Projections: one per monitor.
    let mut projections: Vec<WindowsetProjection> = monitors
        .iter()
        .filter(|monitor| !monitor.name.is_empty())
        .map(|monitor| {
            WindowsetProjection::new(
                format!("monitor:{}", monitor.name),
                vec![monitor.name.clone()],
            )
        })
        .collect();
    let mut ensure_projection = |projection_id: String, screen: String| {
        if !projections.iter().any(|p| p.id == projection_id) {
            projections.push(WindowsetProjection::new(projection_id, vec![screen]));
        }
    };

    // Workspaces.
    let mut windowsets: Vec<Windowset> = Vec::new();
    let mut workspace_lookup: Vec<(i64, String, String, String)> = Vec::new();
    for workspace in &workspaces {
        let key = workspace_key(workspace.id, &workspace.name);
        let name = if workspace.name.is_empty() {
            key.clone()
        } else {
            workspace.name.clone()
        };
        let projection = if workspace.monitor.is_empty() {
            None
        } else {
            let id = format!("monitor:{}", workspace.monitor);
            ensure_projection(id.clone(), workspace.monitor.clone());
            Some(id)
        };
        let active = active_keys.iter().any(|active| active == &key);
        let mut ws = Windowset::new(key.clone(), name.clone())
            .with_coordinates(vec![clamp_i32(workspace.id)])
            .with_active(active)
            .with_should_display(!name.starts_with("special:"))
            .with_capabilities(true, false, false, true);
        ws.projection = projection;
        windowsets.push(ws);
        workspace_lookup.push((
            workspace.id,
            workspace.name.clone(),
            key,
            workspace.monitor.clone(),
        ));
    }

    // Toplevels.
    let monitor_by_id: std::collections::BTreeMap<i64, String> = monitors
        .iter()
        .map(|monitor| (monitor.id, monitor.name.clone()))
        .collect();
    let mut windows: Vec<Toplevel> = Vec::new();
    for client in &clients {
        if client.address.is_empty() && client.title.is_empty() {
            continue;
        }
        let id = if client.address.is_empty() {
            format!("pid:{}", client.pid.unwrap_or_default())
        } else {
            client.address.clone()
        };

        let mut workspace_key_value = None;
        let mut workspace_monitor = None;
        if let Some(workspace) = &client.workspace {
            let key = workspace_key(workspace.id, &workspace.name);
            let entry = workspace_lookup
                .iter()
                .find(|(ws_id, ws_name, ws_key, _)| {
                    *ws_id == workspace.id || (!ws_name.is_empty() && ws_name == &workspace.name)
                        || ws_key == &key
                });
            if let Some((_, _, key, monitor)) = entry {
                workspace_key_value = Some(key.clone());
                if !monitor.is_empty() {
                    workspace_monitor = Some(monitor.clone());
                }
            } else {
                workspace_key_value = Some(key);
            }
        }

        let screen = client
            .monitor
            .and_then(|monitor_id| monitor_by_id.get(&monitor_id).cloned())
            .or(workspace_monitor);

        let focused = match &active_address {
            Some(address) => &id == address,
            None => client.focus_history_id == Some(0),
        };

        windows.push(Toplevel {
            id,
            title: client.title.clone(),
            app_id: if client.class.is_empty() {
                client.initial_class.clone()
            } else {
                client.class.clone()
            },
            pid: client.pid,
            workspace: workspace_key_value,
            screen,
            x: clamp_i32(client.at[0]),
            y: clamp_i32(client.at[1]),
            width: clamp_u32(client.size[0]),
            height: clamp_u32(client.size[1]),
            floating: client.floating,
            fullscreen: client.fullscreen != 0,
            focused,
            urgent: false,
            mapped: client.mapped && !client.hidden,
        });
    }

    let focused_window = active_address.or_else(|| {
        windows
            .iter()
            .find(|window| window.focused)
            .map(|window| window.id.clone())
    });

    let focus = FocusState {
        focused_screen: focused_monitor.map(|monitor| monitor.name.clone()),
        focused_workspace: focused_workspace_key,
        focused_window,
    };

    Ok(ProviderSnapshot {
        screens,
        projections,
        windowsets,
        windows,
        focus,
    })
}

/// Parsed Hyprland socket2 event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HyprlandEvent {
    Workspace { name: String },
    WorkspaceV2 { id: i64, name: String },
    FocusedMonitor { monitor: String, workspace: String },
    ActiveWindow { class: String, title: String },
    ActiveWindowV2 { address: String },
    MonitorAdded { monitor: String },
    MonitorAddedV2 { id: i64, monitor: String },
    MonitorRemoved { monitor: String },
    MonitorRemovedV2 { id: i64, monitor: String },
    CreateWorkspace { name: String },
    CreateWorkspaceV2 { id: i64, name: String },
    DestroyWorkspace { name: String },
    DestroyWorkspaceV2 { id: i64, name: String },
    MoveWindow { address: String, workspace: String },
    MoveWindowV2 { id: i64, address: String, workspace: String },
    OpenWindow {
        address: String,
        workspace: String,
        class: String,
        title: String,
    },
    CloseWindow { address: String },
    RenameWorkspace { id: i64, name: String },
    ActiveSpecial { workspace: String, monitor: String },
    Urgent { address: String },
    Fullscreen { state: bool },
    WindowTitle { title: String },
    WindowTitleV2 { address: String, title: String },
    ChangeFloatingMode { address: String, floating: bool },
    Unknown { name: String, data: String },
}

fn malformed(line: &str) -> WmError {
    WmError::Protocol(format!("malformed Hyprland event line: {line:?}"))
}

fn parse_i64_field(value: &str, line: &str) -> Result<i64> {
    value
        .trim()
        .parse::<i64>()
        .map_err(|_| WmError::Protocol(format!("invalid integer in Hyprland event: {line:?}")))
}

fn parse_bool_field(value: &str, line: &str) -> Result<bool> {
    match value.trim() {
        "1" | "true" | "on" => Ok(true),
        "0" | "false" | "off" => Ok(false),
        _ => Err(WmError::Protocol(format!(
            "invalid boolean in Hyprland event: {line:?}"
        ))),
    }
}

/// Parse one line from the Hyprland event socket (`EVENT>>DATA`).
pub fn parse_event_line(line: &str) -> Result<HyprlandEvent> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.is_empty() {
        return Err(malformed(line));
    }
    let Some((name, data)) = line.split_once(">>") else {
        return Err(malformed(line));
    };
    Ok(match name {
        "workspace" => HyprlandEvent::Workspace {
            name: data.to_string(),
        },
        "workspacev2" => {
            let (id, name) = data.split_once(',').ok_or_else(|| malformed(line))?;
            HyprlandEvent::WorkspaceV2 {
                id: parse_i64_field(id, line)?,
                name: name.to_string(),
            }
        }
        "focusedmon" => {
            let (monitor, workspace) = data.split_once(',').ok_or_else(|| malformed(line))?;
            HyprlandEvent::FocusedMonitor {
                monitor: monitor.to_string(),
                workspace: workspace.to_string(),
            }
        }
        "activewindow" => {
            let (class, title) = data.split_once(',').unwrap_or((data, ""));
            HyprlandEvent::ActiveWindow {
                class: class.to_string(),
                title: title.to_string(),
            }
        }
        "activewindowv2" => HyprlandEvent::ActiveWindowV2 {
            address: data.to_string(),
        },
        "monitoradded" => HyprlandEvent::MonitorAdded {
            monitor: data.to_string(),
        },
        "monitoraddedv2" => {
            let (id, monitor) = data.split_once(',').ok_or_else(|| malformed(line))?;
            HyprlandEvent::MonitorAddedV2 {
                id: parse_i64_field(id, line)?,
                monitor: monitor.to_string(),
            }
        }
        "monitorremoved" => HyprlandEvent::MonitorRemoved {
            monitor: data.to_string(),
        },
        "monitorremovedv2" => {
            let (id, monitor) = data.split_once(',').ok_or_else(|| malformed(line))?;
            HyprlandEvent::MonitorRemovedV2 {
                id: parse_i64_field(id, line)?,
                monitor: monitor.to_string(),
            }
        }
        "createworkspace" => HyprlandEvent::CreateWorkspace {
            name: data.to_string(),
        },
        "createworkspacev2" => {
            let (id, name) = data.split_once(',').ok_or_else(|| malformed(line))?;
            HyprlandEvent::CreateWorkspaceV2 {
                id: parse_i64_field(id, line)?,
                name: name.to_string(),
            }
        }
        "destroyworkspace" => HyprlandEvent::DestroyWorkspace {
            name: data.to_string(),
        },
        "destroyworkspacev2" => {
            let (id, name) = data.split_once(',').ok_or_else(|| malformed(line))?;
            HyprlandEvent::DestroyWorkspaceV2 {
                id: parse_i64_field(id, line)?,
                name: name.to_string(),
            }
        }
        "movewindow" => {
            let (address, workspace) = data.split_once(',').ok_or_else(|| malformed(line))?;
            HyprlandEvent::MoveWindow {
                address: address.to_string(),
                workspace: workspace.to_string(),
            }
        }
        "movewindowv2" => {
            let mut fields = data.splitn(3, ',');
            let id = fields.next().ok_or_else(|| malformed(line))?;
            let address = fields.next().ok_or_else(|| malformed(line))?;
            let workspace = fields.next().ok_or_else(|| malformed(line))?;
            HyprlandEvent::MoveWindowV2 {
                id: parse_i64_field(id, line)?,
                address: address.to_string(),
                workspace: workspace.to_string(),
            }
        }
        "openwindow" => {
            let mut fields = data.splitn(4, ',');
            let address = fields.next().ok_or_else(|| malformed(line))?;
            let workspace = fields.next().ok_or_else(|| malformed(line))?;
            let class = fields.next().unwrap_or("");
            let title = fields.next().unwrap_or("");
            HyprlandEvent::OpenWindow {
                address: address.to_string(),
                workspace: workspace.to_string(),
                class: class.to_string(),
                title: title.to_string(),
            }
        }
        "closewindow" => HyprlandEvent::CloseWindow {
            address: data.to_string(),
        },
        "renameworkspace" => {
            let (id, name) = data.split_once(',').ok_or_else(|| malformed(line))?;
            HyprlandEvent::RenameWorkspace {
                id: parse_i64_field(id, line)?,
                name: name.to_string(),
            }
        }
        "activespecial" => {
            let (workspace, monitor) = data.split_once(',').unwrap_or((data, ""));
            HyprlandEvent::ActiveSpecial {
                workspace: workspace.to_string(),
                monitor: monitor.to_string(),
            }
        }
        "urgent" => HyprlandEvent::Urgent {
            address: data.to_string(),
        },
        "fullscreen" => HyprlandEvent::Fullscreen {
            state: parse_bool_field(data, line)?,
        },
        "windowtitle" => HyprlandEvent::WindowTitle {
            title: data.to_string(),
        },
        "windowtitlev2" => {
            let (address, title) = data.split_once(',').ok_or_else(|| malformed(line))?;
            HyprlandEvent::WindowTitleV2 {
                address: address.to_string(),
                title: title.to_string(),
            }
        }
        "changefloatingmode" => {
            let (address, state) = data.split_once(',').ok_or_else(|| malformed(line))?;
            HyprlandEvent::ChangeFloatingMode {
                address: address.to_string(),
                floating: parse_bool_field(state, line)?,
            }
        }
        _ => HyprlandEvent::Unknown {
            name: name.to_string(),
            data: data.to_string(),
        },
    })
}

/// Encode an event back into its `EVENT>>DATA` socket line (useful for
/// fixtures and round-trip tests).
pub fn encode_event_line(event: &HyprlandEvent) -> String {
    match event {
        HyprlandEvent::Workspace { name } => format!("workspace>>{name}"),
        HyprlandEvent::WorkspaceV2 { id, name } => format!("workspacev2>>{id},{name}"),
        HyprlandEvent::FocusedMonitor { monitor, workspace } => {
            format!("focusedmon>>{monitor},{workspace}")
        }
        HyprlandEvent::ActiveWindow { class, title } => {
            format!("activewindow>>{class},{title}")
        }
        HyprlandEvent::ActiveWindowV2 { address } => format!("activewindowv2>>{address}"),
        HyprlandEvent::MonitorAdded { monitor } => format!("monitoradded>>{monitor}"),
        HyprlandEvent::MonitorAddedV2 { id, monitor } => format!("monitoraddedv2>>{id},{monitor}"),
        HyprlandEvent::MonitorRemoved { monitor } => format!("monitorremoved>>{monitor}"),
        HyprlandEvent::MonitorRemovedV2 { id, monitor } => {
            format!("monitorremovedv2>>{id},{monitor}")
        }
        HyprlandEvent::CreateWorkspace { name } => format!("createworkspace>>{name}"),
        HyprlandEvent::CreateWorkspaceV2 { id, name } => {
            format!("createworkspacev2>>{id},{name}")
        }
        HyprlandEvent::DestroyWorkspace { name } => format!("destroyworkspace>>{name}"),
        HyprlandEvent::DestroyWorkspaceV2 { id, name } => {
            format!("destroyworkspacev2>>{id},{name}")
        }
        HyprlandEvent::MoveWindow { address, workspace } => {
            format!("movewindow>>{address},{workspace}")
        }
        HyprlandEvent::MoveWindowV2 {
            id,
            address,
            workspace,
        } => format!("movewindowv2>>{id},{address},{workspace}"),
        HyprlandEvent::OpenWindow {
            address,
            workspace,
            class,
            title,
        } => format!("openwindow>>{address},{workspace},{class},{title}"),
        HyprlandEvent::CloseWindow { address } => format!("closewindow>>{address}"),
        HyprlandEvent::RenameWorkspace { id, name } => format!("renameworkspace>>{id},{name}"),
        HyprlandEvent::ActiveSpecial { workspace, monitor } => {
            format!("activespecial>>{workspace},{monitor}")
        }
        HyprlandEvent::Urgent { address } => format!("urgent>>{address}"),
        HyprlandEvent::Fullscreen { state } => {
            format!("fullscreen>>{}", if *state { 1 } else { 0 })
        }
        HyprlandEvent::WindowTitle { title } => format!("windowtitle>>{title}"),
        HyprlandEvent::WindowTitleV2 { address, title } => {
            format!("windowtitlev2>>{address},{title}")
        }
        HyprlandEvent::ChangeFloatingMode { address, floating } => {
            format!("changefloatingmode>>{address},{}", if *floating { 1 } else { 0 })
        }
        HyprlandEvent::Unknown { name, data } => format!("{name}>>{data}"),
    }
}

fn find_workspace_index(state: &ProviderSnapshot, key: &str) -> Option<usize> {
    state
        .windowsets
        .iter()
        .position(|ws| ws.id == key || ws.name == key)
}

fn workspace_screen(state: &ProviderSnapshot, workspace_id: &str) -> Option<String> {
    let ws = state
        .windowsets
        .iter()
        .find(|ws| ws.id == workspace_id || ws.name == workspace_id)?;
    let projection_id = ws.projection.as_ref()?;
    state
        .projections
        .iter()
        .find(|projection| &projection.id == projection_id)
        .and_then(|projection| projection.screens.first().cloned())
}

fn activate_workspace(
    state: &mut ProviderSnapshot,
    index: usize,
    focused_monitor: Option<&str>,
    events: &mut Vec<ProviderEvent>,
) {
    let target_projection = state.windowsets[index].projection.clone();
    let target_id = state.windowsets[index].id.clone();
    for (i, ws) in state.windowsets.iter_mut().enumerate() {
        if i == index {
            continue;
        }
        let same_projection = match (&target_projection, &ws.projection) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        };
        let same_monitor = focused_monitor
            .map(|monitor| {
                ws.projection
                    .as_deref()
                    .map(|p| p == format!("monitor:{monitor}"))
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        if (same_projection || same_monitor) && ws.active {
            ws.active = false;
            events.push(ProviderEvent::WorkspaceUpsert {
                workspace: ws.clone(),
            });
        }
    }
    let target = &mut state.windowsets[index];
    if !target.active {
        target.active = true;
        events.push(ProviderEvent::WorkspaceUpsert {
            workspace: target.clone(),
        });
    }

    let mut focus = state.focus.clone();
    focus.focused_workspace = Some(target_id.clone());
    if let Some(monitor) = focused_monitor {
        focus.focused_screen = Some(monitor.to_string());
    } else if let Some(projection_id) = &target_projection {
        if let Some(projection) = state
            .projections
            .iter()
            .find(|projection| &projection.id == projection_id)
        {
            if let Some(screen) = projection.screens.first() {
                focus.focused_screen = Some(screen.clone());
            }
        }
    }
    if focus != state.focus {
        state.focus = focus.clone();
        events.push(ProviderEvent::FocusChanged { focus });
    }
}

fn set_focused_window(
    state: &mut ProviderSnapshot,
    target: Option<String>,
    events: &mut Vec<ProviderEvent>,
) -> bool {
    if let Some(id) = &target {
        if !state.windows.iter().any(|window| &window.id == id) {
            return false;
        }
    }
    for window in state.windows.iter_mut() {
        let should_focus = target.as_deref() == Some(window.id.as_str());
        if window.focused != should_focus {
            window.focused = should_focus;
            events.push(ProviderEvent::WindowUpsert {
                window: window.clone(),
            });
        }
    }
    if state.focus.focused_window != target {
        state.focus.focused_window = target;
        let focus = state.focus.clone();
        events.push(ProviderEvent::FocusChanged { focus });
    }
    true
}

/// Apply a parsed Hyprland event to a cached provider snapshot and return the
/// normalized events to feed into the unified service.
pub fn map_hyprland_event(
    state: &mut ProviderSnapshot,
    event: &HyprlandEvent,
) -> Vec<ProviderEvent> {
    let mut events = Vec::new();
    match event {
        HyprlandEvent::Workspace { name } => {
            if let Some(index) = find_workspace_index(state, name) {
                activate_workspace(state, index, None, &mut events);
            } else {
                events.push(ProviderEvent::ResyncRequired);
            }
        }
        HyprlandEvent::WorkspaceV2 { id, name } => {
            let key = workspace_key(*id, name);
            if let Some(index) = find_workspace_index(state, &key) {
                activate_workspace(state, index, None, &mut events);
            } else {
                events.push(ProviderEvent::ResyncRequired);
            }
        }
        HyprlandEvent::FocusedMonitor { monitor, workspace } => {
            let Some(index) = find_workspace_index(state, workspace) else {
                events.push(ProviderEvent::ResyncRequired);
                return events;
            };
            // Deactivate workspaces on the focused monitor even if the target
            // workspace projection lives elsewhere (special/history cases).
            for (i, ws) in state.windowsets.iter_mut().enumerate() {
                if i != index
                    && ws.active
                    && ws
                        .projection
                        .as_deref()
                        .is_some_and(|p| p == format!("monitor:{monitor}"))
                {
                    ws.active = false;
                    events.push(ProviderEvent::WorkspaceUpsert {
                        workspace: ws.clone(),
                    });
                }
            }
            activate_workspace(state, index, Some(monitor), &mut events);
        }
        HyprlandEvent::ActiveWindow { class, title } => {
            let found = state
                .windows
                .iter()
                .find(|window| window.app_id == *class && window.title == *title)
                .map(|window| window.id.clone());
            match found {
                Some(id) => {
                    set_focused_window(state, Some(id), &mut events);
                }
                None => events.push(ProviderEvent::ResyncRequired),
            }
        }
        HyprlandEvent::ActiveWindowV2 { address } => {
            let target = if address.is_empty() {
                None
            } else {
                Some(address.clone())
            };
            if !set_focused_window(state, target, &mut events) {
                events.push(ProviderEvent::ResyncRequired);
            }
        }
        HyprlandEvent::MonitorAdded { .. }
        | HyprlandEvent::MonitorAddedV2 { .. }
        | HyprlandEvent::MonitorRemoved { .. }
        | HyprlandEvent::MonitorRemovedV2 { .. }
        | HyprlandEvent::CreateWorkspace { .. }
        | HyprlandEvent::CreateWorkspaceV2 { .. }
        | HyprlandEvent::ActiveSpecial { .. } => {
            events.push(ProviderEvent::ResyncRequired);
        }
        HyprlandEvent::DestroyWorkspace { name } => {
            remove_workspace(state, name, &mut events);
        }
        HyprlandEvent::DestroyWorkspaceV2 { id, name } => {
            let key = workspace_key(*id, name);
            remove_workspace(state, &key, &mut events);
        }
        HyprlandEvent::MoveWindow { address, workspace } => {
            move_window(state, address, workspace, &mut events);
        }
        HyprlandEvent::MoveWindowV2 {
            id,
            address,
            workspace,
        } => {
            let key = workspace_key(*id, workspace);
            move_window(state, address, &key, &mut events);
        }
        HyprlandEvent::OpenWindow {
            address,
            workspace,
            class,
            title,
        } => {
            let target = workspace_key_from_hint(workspace);
            let Some(ws_index) = find_workspace_index(state, &target) else {
                events.push(ProviderEvent::ResyncRequired);
                return events;
            };
            let workspace_id = state.windowsets[ws_index].id.clone();
            let screen = workspace_screen(state, &workspace_id);
            let mut window = state
                .windows
                .iter()
                .find(|window| window.id == *address)
                .cloned()
                .unwrap_or_else(|| Toplevel::new(address.clone(), title.clone()));
            window.title = title.clone();
            window.app_id = class.clone();
            window.workspace = Some(workspace_id);
            if window.screen.is_none() {
                window.screen = screen;
            }
            upsert_window(state, window, &mut events);
        }
        HyprlandEvent::CloseWindow { address } => {
            let found = state.windows.iter().position(|window| &window.id == address);
            if let Some(index) = found {
                let window = state.windows.remove(index);
                events.push(ProviderEvent::WindowRemove { id: window.id });
            } else {
                events.push(ProviderEvent::WindowRemove {
                    id: address.clone(),
                });
            }
            if state.focus.focused_window.as_deref() == Some(address.as_str()) {
                state.focus.focused_window = None;
                let focus = state.focus.clone();
                events.push(ProviderEvent::FocusChanged { focus });
            }
        }
        HyprlandEvent::RenameWorkspace { id, name } => {
            let old_key = id.to_string();
            let Some(index) = find_workspace_index(state, &old_key) else {
                events.push(ProviderEvent::ResyncRequired);
                return events;
            };
            let old_id = state.windowsets[index].id.clone();
            let mut updated = state.windowsets[index].clone();
            updated.id = name.clone();
            updated.name = name.clone();
            state.windowsets[index] = updated.clone();
            // Re-key windows belonging to the workspace.
            for window in state.windows.iter_mut() {
                if window.workspace.as_deref() == Some(old_id.as_str()) {
                    window.workspace = Some(updated.id.clone());
                    events.push(ProviderEvent::WindowUpsert {
                        window: window.clone(),
                    });
                }
            }
            events.push(ProviderEvent::WorkspaceRemove { id: old_id.clone() });
            events.push(ProviderEvent::WorkspaceUpsert {
                workspace: updated,
            });
            if state.focus.focused_workspace.as_deref() == Some(old_id.as_str()) {
                state.focus.focused_workspace = Some(name.clone());
                let focus = state.focus.clone();
                events.push(ProviderEvent::FocusChanged { focus });
            }
        }
        HyprlandEvent::Urgent { address } => {
            if let Some(window) = state.windows.iter_mut().find(|w| &w.id == address) {
                if !window.urgent {
                    window.urgent = true;
                    events.push(ProviderEvent::WindowUpsert {
                        window: window.clone(),
                    });
                }
                let workspace_id = window.workspace.clone();
                if let Some(workspace_id) = workspace_id {
                    if let Some(ws) = state
                        .windowsets
                        .iter_mut()
                        .find(|ws| ws.id == workspace_id)
                    {
                        if !ws.urgent {
                            ws.urgent = true;
                            events.push(ProviderEvent::WorkspaceUpsert {
                                workspace: ws.clone(),
                            });
                        }
                    }
                }
            } else {
                events.push(ProviderEvent::ResyncRequired);
            }
        }
        HyprlandEvent::Fullscreen { state: fullscreen } => {
            if let Some(focused) = state.focus.focused_window.clone() {
                if let Some(window) =
                    state.windows.iter_mut().find(|window| window.id == focused)
                {
                    if window.fullscreen != *fullscreen {
                        window.fullscreen = *fullscreen;
                        events.push(ProviderEvent::WindowUpsert {
                            window: window.clone(),
                        });
                    }
                }
            }
        }
        HyprlandEvent::WindowTitle { title } => {
            if let Some(focused) = state.focus.focused_window.clone() {
                if let Some(window) =
                    state.windows.iter_mut().find(|window| window.id == focused)
                {
                    if window.title != *title {
                        window.title = title.clone();
                        events.push(ProviderEvent::WindowUpsert {
                            window: window.clone(),
                        });
                    }
                }
            }
        }
        HyprlandEvent::WindowTitleV2 { address, title } => {
            if let Some(window) = state.windows.iter_mut().find(|w| &w.id == address) {
                if window.title != *title {
                    window.title = title.clone();
                    events.push(ProviderEvent::WindowUpsert {
                        window: window.clone(),
                    });
                }
            } else {
                events.push(ProviderEvent::ResyncRequired);
            }
        }
        HyprlandEvent::ChangeFloatingMode { address, floating } => {
            if let Some(window) = state.windows.iter_mut().find(|w| &w.id == address) {
                if window.floating != *floating {
                    window.floating = *floating;
                    events.push(ProviderEvent::WindowUpsert {
                        window: window.clone(),
                    });
                }
            } else {
                events.push(ProviderEvent::ResyncRequired);
            }
        }
        HyprlandEvent::Unknown { .. } => {}
    }
    events
}

fn workspace_key_from_hint(workspace: &str) -> String {
    workspace.to_string()
}

fn remove_workspace(
    state: &mut ProviderSnapshot,
    key: &str,
    events: &mut Vec<ProviderEvent>,
) {
    let Some(index) = find_workspace_index(state, key) else {
        events.push(ProviderEvent::ResyncRequired);
        return;
    };
    let workspace = state.windowsets.remove(index);
    if state.focus.focused_workspace.as_deref() == Some(workspace.id.as_str()) {
        state.focus.focused_workspace = None;
        let focus = state.focus.clone();
        events.push(ProviderEvent::FocusChanged { focus });
    }
    events.push(ProviderEvent::WorkspaceRemove { id: workspace.id });
}

fn move_window(
    state: &mut ProviderSnapshot,
    address: &str,
    workspace: &str,
    events: &mut Vec<ProviderEvent>,
) {
    let Some(target_index) = find_workspace_index(state, workspace) else {
        events.push(ProviderEvent::ResyncRequired);
        return;
    };
    let target_id = state.windowsets[target_index].id.clone();
    let target_screen = workspace_screen(state, &target_id);
    let Some(window) = state.windows.iter_mut().find(|window| window.id == address) else {
        events.push(ProviderEvent::ResyncRequired);
        return;
    };
    if window.workspace.as_deref() != Some(target_id.as_str()) || window.screen != target_screen {
        window.workspace = Some(target_id);
        window.screen = target_screen;
        events.push(ProviderEvent::WindowUpsert {
            window: window.clone(),
        });
    }
}

fn upsert_window(
    state: &mut ProviderSnapshot,
    window: Toplevel,
    events: &mut Vec<ProviderEvent>,
) {
    if let Some(existing) = state.windows.iter_mut().find(|w| w.id == window.id) {
        if *existing != window {
            *existing = window.clone();
            events.push(ProviderEvent::WindowUpsert { window });
        }
    } else {
        state.windows.push(window.clone());
        events.push(ProviderEvent::WindowUpsert { window });
    }
}

fn resolve_workspace_name(state: &ProviderSnapshot, id: &str) -> String {
    state
        .windowsets
        .iter()
        .find(|ws| ws.id == id || ws.name == id)
        .map(|ws| ws.name.clone())
        .unwrap_or_else(|| id.to_string())
}

fn monitor_from_projection(projection: &str) -> &str {
    projection.strip_prefix("monitor:").unwrap_or(projection)
}

/// Encode a normalized command into one or more Hyprland request-socket
/// payloads (`dispatch ...`).
pub fn encode_dispatch_commands(
    state: &ProviderSnapshot,
    command: &WmCommand,
) -> Result<Vec<String>> {
    match command {
        WmCommand::Activate { workspace } => {
            let name = resolve_workspace_name(state, workspace);
            Ok(vec![format!("dispatch workspace {name}")])
        }
        WmCommand::Deactivate { .. } => {
            Err(WmError::Unsupported("Hyprland cannot deactivate a workspace".into()))
        }
        WmCommand::Remove { .. } => {
            Err(WmError::Unsupported("Hyprland provider cannot remove workspaces".into()))
        }
        WmCommand::AssignProjection {
            workspace,
            projection,
        } => {
            let name = resolve_workspace_name(state, workspace);
            let monitor = monitor_from_projection(projection);
            if monitor.is_empty() {
                return Err(WmError::InvalidState("empty projection monitor".into()));
            }
            Ok(vec![format!("dispatch moveworkspace {name} {monitor}")])
        }
        WmCommand::Create { name, projection } => {
            if name.trim().is_empty() {
                return Err(WmError::InvalidState("empty workspace name".into()));
            }
            let mut commands = vec![format!("dispatch workspace {name}")];
            if let Some(projection) = projection {
                let monitor = monitor_from_projection(projection);
                if !monitor.is_empty() {
                    commands.push(format!("dispatch moveworkspace {name} {monitor}"));
                }
            }
            Ok(commands)
        }
        WmCommand::Rename { workspace, name } => {
            if name.trim().is_empty() {
                return Err(WmError::InvalidState("empty workspace name".into()));
            }
            let current = resolve_workspace_name(state, workspace);
            Ok(vec![format!("dispatch renameworkspace {current} {name}")])
        }
    }
}

/// Transport abstraction for Hyprland IPC. Implementations in tests never
/// touch real sockets.
pub trait HyprlandTransport {
    /// Send a request-socket command and return the response text.
    fn request(&mut self, command: &str) -> Result<String>;
    /// Return the next complete event line, or `None` when none is buffered.
    fn read_event_line(&mut self) -> Result<Option<String>>;
}

/// Live Hyprland Unix-socket transport. Created only through explicit
/// [`UnixHyprlandTransport::connect`] / [`HyprlandProvider::connect`].
pub struct UnixHyprlandTransport {
    paths: HyprlandPaths,
    event_stream: UnixStream,
    event_buf: Vec<u8>,
}

impl UnixHyprlandTransport {
    pub fn connect(paths: &HyprlandPaths) -> Result<Self> {
        let event_stream = UnixStream::connect(&paths.event_socket)?;
        event_stream.set_nonblocking(true)?;
        Ok(Self {
            paths: paths.clone(),
            event_stream,
            event_buf: Vec::new(),
        })
    }
}

impl HyprlandTransport for UnixHyprlandTransport {
    fn request(&mut self, command: &str) -> Result<String> {
        let mut stream = UnixStream::connect(&self.paths.request_socket)?;
        stream.write_all(command.as_bytes())?;
        stream.shutdown(Shutdown::Write)?;
        let mut response = String::new();
        stream.read_to_string(&mut response)?;
        Ok(response)
    }

    fn read_event_line(&mut self) -> Result<Option<String>> {
        loop {
            if let Some(position) = self.event_buf.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.event_buf.drain(..=position).collect();
                let text = String::from_utf8_lossy(&line);
                return Ok(Some(text.trim_end_matches(['\r', '\n']).to_string()));
            }
            let mut chunk = [0u8; 4096];
            match self.event_stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => self.event_buf.extend_from_slice(&chunk[..n]),
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err.into()),
            }
        }
        if self.event_buf.is_empty() {
            return Ok(None);
        }
        // Emit an unterminated trailing line if the peer closed/buffered it.
        let line = std::mem::take(&mut self.event_buf);
        let text = String::from_utf8_lossy(&line);
        let trimmed = text.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            Ok(None)
        } else {
            Ok(Some(trimmed.to_string()))
        }
    }
}

/// Hyprland provider backed by an injected transport.
pub struct HyprlandProvider {
    transport: Box<dyn HyprlandTransport>,
    state: ProviderSnapshot,
    capabilities: ProviderCapabilities,
}

impl HyprlandProvider {
    pub fn from_transport(transport: Box<dyn HyprlandTransport>) -> Self {
        Self {
            transport,
            state: ProviderSnapshot::default(),
            capabilities: ProviderCapabilities {
                activate: true,
                deactivate: false,
                remove: false,
                set_projection: true,
                create: true,
                rename: true,
                toplevels: true,
                events: true,
            },
        }
    }

    /// Alias for [`HyprlandProvider::from_transport`].
    pub fn new(transport: Box<dyn HyprlandTransport>) -> Self {
        Self::from_transport(transport)
    }

    /// Explicitly connect to the Hyprland request and event sockets.
    pub fn connect(env: &WmEnvironment) -> Result<Self> {
        let paths = HyprlandPaths::resolve(env).ok_or_else(|| {
            WmError::Unavailable("HYPRLAND_INSTANCE_SIGNATURE is not set".to_string())
        })?;
        let transport = UnixHyprlandTransport::connect(&paths)?;
        Ok(Self::from_transport(Box::new(transport)))
    }

    pub fn state(&self) -> &ProviderSnapshot {
        &self.state
    }

    /// Seed the cached state (used by embedders/tests before injecting events).
    pub fn set_state(&mut self, state: ProviderSnapshot) {
        self.state = state;
    }
}

impl WmProvider for HyprlandProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Hyprland
    }

    fn capabilities(&self) -> ProviderCapabilities {
        self.capabilities
    }

    fn snapshot(&mut self) -> Result<ProviderSnapshot> {
        let monitors = self.transport.request("j/monitors")?;
        let workspaces = self.transport.request("j/workspaces")?;
        let clients = self.transport.request("j/clients")?;
        let active = self.transport.request("j/activewindow")?;
        let snapshot = snapshot_from_json(&monitors, &workspaces, &clients, Some(&active))?;
        self.state = snapshot.clone();
        Ok(snapshot)
    }

    fn poll_events(&mut self) -> Result<Vec<ProviderEvent>> {
        let mut events = Vec::new();
        while let Some(line) = self.transport.read_event_line()? {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            match parse_event_line(trimmed) {
                Ok(event) => {
                    events.extend(map_hyprland_event(&mut self.state, &event));
                }
                Err(_) => continue,
            }
        }
        Ok(events)
    }

    fn dispatch(&mut self, command: &WmCommand) -> Result<()> {
        let requests = encode_dispatch_commands(&self.state, command)?;
        for request in requests {
            let response = self.transport.request(&request)?;
            let trimmed = response.trim();
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("ok") {
                return Err(WmError::CommandFailed(trimmed.to_string()));
            }
        }
        Ok(())
    }
}
