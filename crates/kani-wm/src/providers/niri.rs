// SPDX-License-Identifier: AGPL-3.0-only
//! niri IPC provider: newline-delimited JSON request/reply/event codecs,
//! output/workspace/window mapping and transport-injected provider.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::{Result, WmError};
use crate::model::{FocusState, Screen, Toplevel, Windowset, WindowsetProjection};
use crate::provider::{
    ProviderCapabilities, ProviderEvent, ProviderKind, ProviderSnapshot, WmCommand, WmProvider,
};
use crate::registry::WmEnvironment;

/// Workspace reference accepted by niri's `FocusWorkspace` and related
/// actions. Serializes externally tagged (`{"Id":3}`, `{"Name":"web"}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NiriWorkspaceReference {
    Id(u64),
    Index(u8),
    Name(String),
}

/// Requests sent to niri over its socket (one JSON line per request).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NiriRequest {
    Version,
    Outputs,
    Workspaces,
    Windows,
    EventStream,
    ActionFocusWorkspace {
        reference: NiriWorkspaceReference,
        skip_animation: bool,
    },
    ActionSetWorkspaceName {
        reference: Option<NiriWorkspaceReference>,
        name: String,
    },
    ActionMoveWorkspaceToMonitor {
        reference: Option<NiriWorkspaceReference>,
        output: String,
    },
    ActionCloseWindow {
        id: Option<u64>,
    },
    ActionFocusWindow {
        id: u64,
    },
}

impl NiriRequest {
    /// Encode the request as a single-line JSON value (without newline).
    pub fn encode(&self) -> String {
        let value = match self {
            NiriRequest::Version => json!("Version"),
            NiriRequest::Outputs => json!("Outputs"),
            NiriRequest::Workspaces => json!("Workspaces"),
            NiriRequest::Windows => json!("Windows"),
            NiriRequest::EventStream => json!("EventStream"),
            NiriRequest::ActionFocusWorkspace {
                reference,
                skip_animation,
            } => json!({
                "Action": {
                    "FocusWorkspace": {
                        "reference": reference,
                        "skip_animation": skip_animation,
                    }
                }
            }),
            NiriRequest::ActionSetWorkspaceName { reference, name } => json!({
                "Action": {
                    "SetWorkspaceName": {
                        "name": name,
                        "workspace": reference,
                    }
                }
            }),
            NiriRequest::ActionMoveWorkspaceToMonitor { reference, output } => json!({
                "Action": {
                    "MoveWorkspaceToMonitor": {
                        "output": output,
                        "reference": reference,
                    }
                }
            }),
            NiriRequest::ActionCloseWindow { id } => json!({
                "Action": {
                    "CloseWindow": {
                        "id": id,
                    }
                }
            }),
            NiriRequest::ActionFocusWindow { id } => json!({
                "Action": {
                    "FocusWindow": {
                        "id": id,
                    }
                }
            }),
        };
        serde_json::to_string(&value).expect("JSON value serialization cannot fail")
    }

    /// Encode including the trailing newline.
    pub fn encode_line(&self) -> String {
        let mut line = self.encode();
        line.push('\n');
        line
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NiriLogicalOutput {
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default = "default_scale")]
    pub scale: f64,
}

fn default_scale() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NiriOutput {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub make: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub logical: Option<NiriLogicalOutput>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NiriWorkspace {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub idx: u8,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub output: Option<String>,
    #[serde(default)]
    pub is_urgent: bool,
    #[serde(default)]
    pub is_active: bool,
    #[serde(default)]
    pub is_focused: bool,
    #[serde(default)]
    pub active_window_id: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct NiriWindowLayout {
    #[serde(default)]
    pub pos_in_scrolling_layout: Option<(usize, usize)>,
    #[serde(default)]
    pub tile_size: Option<(f64, f64)>,
    #[serde(default)]
    pub window_size: Option<(i32, i32)>,
    #[serde(default)]
    pub tile_pos_in_workspace_view: Option<(f64, f64)>,
    #[serde(default)]
    pub window_offset_in_tile: Option<(f64, f64)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NiriWindow {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub app_id: Option<String>,
    #[serde(default)]
    pub pid: Option<i32>,
    #[serde(default)]
    pub workspace_id: Option<u64>,
    #[serde(default)]
    pub is_focused: bool,
    #[serde(default)]
    pub is_floating: bool,
    #[serde(default)]
    pub is_urgent: bool,
    #[serde(default)]
    pub layout: Option<NiriWindowLayout>,
}

/// Successful niri reply variants relevant to window management.
#[derive(Debug, Clone, PartialEq)]
pub enum NiriResponse {
    Handled,
    Version(String),
    Outputs(BTreeMap<String, NiriOutput>),
    Workspaces(Vec<NiriWorkspace>),
    Windows(Vec<NiriWindow>),
    Other(Value),
}

/// Parsed niri reply (`Result<Response, String>` on the wire).
#[derive(Debug, Clone, PartialEq)]
pub struct NiriReply {
    pub result: std::result::Result<NiriResponse, String>,
}

fn parse_response(value: &Value) -> NiriResponse {
    match value {
        Value::String(text) if text == "Handled" => NiriResponse::Handled,
        Value::Object(map) => {
            let Some((key, payload)) = map.iter().next() else {
                return NiriResponse::Other(value.clone());
            };
            match key.as_str() {
                "Handled" => NiriResponse::Handled,
                "Version" => NiriResponse::Version(
                    payload.as_str().unwrap_or_default().to_string(),
                ),
                "Outputs" => match serde_json::from_value(payload.clone()) {
                    Ok(outputs) => NiriResponse::Outputs(outputs),
                    Err(_) => NiriResponse::Other(value.clone()),
                },
                "Workspaces" => match serde_json::from_value(payload.clone()) {
                    Ok(workspaces) => NiriResponse::Workspaces(workspaces),
                    Err(_) => NiriResponse::Other(value.clone()),
                },
                "Windows" => match serde_json::from_value(payload.clone()) {
                    Ok(windows) => NiriResponse::Windows(windows),
                    Err(_) => NiriResponse::Other(value.clone()),
                },
                _ => NiriResponse::Other(value.clone()),
            }
        }
        _ => NiriResponse::Other(value.clone()),
    }
}

/// Parse one reply line (`{"Ok": ...}` or `{"Err": "..."}`).
pub fn parse_reply(line: &str) -> Result<NiriReply> {
    let value: Value = serde_json::from_str(line)?;
    let object = value
        .as_object()
        .ok_or_else(|| WmError::Protocol("niri reply is not a JSON object".to_string()))?;
    if let Some(err) = object.get("Err") {
        let message = err
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| err.to_string());
        return Ok(NiriReply { result: Err(message) });
    }
    if let Some(ok) = object.get("Ok") {
        return Ok(NiriReply {
            result: Ok(parse_response(ok)),
        });
    }
    Err(WmError::Protocol(format!(
        "niri reply has neither Ok nor Err: {line}"
    )))
}

/// Parsed niri event stream line.
#[derive(Debug, Clone, PartialEq)]
pub enum NiriEvent {
    WorkspacesChanged {
        workspaces: Vec<NiriWorkspace>,
    },
    WorkspaceUrgencyChanged {
        id: u64,
        urgent: bool,
    },
    WorkspaceActivated {
        id: u64,
        focused: bool,
    },
    WorkspaceActiveWindowChanged {
        workspace_id: u64,
        active_window_id: Option<u64>,
    },
    WindowsChanged {
        windows: Vec<NiriWindow>,
    },
    WindowOpenedOrChanged {
        window: NiriWindow,
    },
    WindowClosed {
        id: u64,
    },
    WindowFocusChanged {
        id: Option<u64>,
    },
    WindowUrgencyChanged {
        id: u64,
        urgent: bool,
    },
    WindowLayoutsChanged {
        changes: Vec<(u64, NiriWindowLayout)>,
    },
    Other {
        variant: String,
    },
}

fn parse_u64_field(object: &serde_json::Map<String, Value>, key: &str) -> Result<u64> {
    object
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| WmError::Protocol(format!("niri event missing integer '{key}'")))
}

fn parse_bool_field(object: &serde_json::Map<String, Value>, key: &str) -> Result<bool> {
    object
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| WmError::Protocol(format!("niri event missing boolean '{key}'")))
}

/// Parse one event stream line.
pub fn parse_event(line: &str) -> Result<NiriEvent> {
    let value: Value = serde_json::from_str(line)?;
    let object = value
        .as_object()
        .ok_or_else(|| WmError::Protocol("niri event is not a JSON object".to_string()))?;
    let Some((variant, payload)) = object.iter().next() else {
        return Err(WmError::Protocol("empty niri event object".to_string()));
    };
    let payload_object = payload.as_object();
    Ok(match variant.as_str() {
        "WorkspacesChanged" => {
            let workspaces = payload
                .get("workspaces")
                .cloned()
                .ok_or_else(|| WmError::Protocol("WorkspacesChanged missing workspaces".into()))?;
            NiriEvent::WorkspacesChanged {
                workspaces: serde_json::from_value(workspaces)?,
            }
        }
        "WorkspaceUrgencyChanged" => {
            let obj = payload_object.ok_or_else(|| {
                WmError::Protocol("WorkspaceUrgencyChanged payload is not an object".into())
            })?;
            NiriEvent::WorkspaceUrgencyChanged {
                id: parse_u64_field(obj, "id")?,
                urgent: parse_bool_field(obj, "urgent")?,
            }
        }
        "WorkspaceActivated" => {
            let obj = payload_object.ok_or_else(|| {
                WmError::Protocol("WorkspaceActivated payload is not an object".into())
            })?;
            NiriEvent::WorkspaceActivated {
                id: parse_u64_field(obj, "id")?,
                focused: parse_bool_field(obj, "focused")?,
            }
        }
        "WorkspaceActiveWindowChanged" => {
            let obj = payload_object.ok_or_else(|| {
                WmError::Protocol("WorkspaceActiveWindowChanged payload is not an object".into())
            })?;
            NiriEvent::WorkspaceActiveWindowChanged {
                workspace_id: parse_u64_field(obj, "workspace_id")?,
                active_window_id: obj.get("active_window_id").and_then(Value::as_u64),
            }
        }
        "WindowsChanged" => {
            let windows = payload
                .get("windows")
                .cloned()
                .ok_or_else(|| WmError::Protocol("WindowsChanged missing windows".into()))?;
            NiriEvent::WindowsChanged {
                windows: serde_json::from_value(windows)?,
            }
        }
        "WindowOpenedOrChanged" => {
            let window = payload
                .get("window")
                .cloned()
                .ok_or_else(|| WmError::Protocol("WindowOpenedOrChanged missing window".into()))?;
            NiriEvent::WindowOpenedOrChanged {
                window: serde_json::from_value(window)?,
            }
        }
        "WindowClosed" => {
            let obj = payload_object.ok_or_else(|| {
                WmError::Protocol("WindowClosed payload is not an object".into())
            })?;
            NiriEvent::WindowClosed {
                id: parse_u64_field(obj, "id")?,
            }
        }
        "WindowFocusChanged" => {
            let obj = payload_object.ok_or_else(|| {
                WmError::Protocol("WindowFocusChanged payload is not an object".into())
            })?;
            NiriEvent::WindowFocusChanged {
                id: obj.get("id").and_then(Value::as_u64),
            }
        }
        "WindowUrgencyChanged" => {
            let obj = payload_object.ok_or_else(|| {
                WmError::Protocol("WindowUrgencyChanged payload is not an object".into())
            })?;
            NiriEvent::WindowUrgencyChanged {
                id: parse_u64_field(obj, "id")?,
                urgent: parse_bool_field(obj, "urgent")?,
            }
        }
        "WindowLayoutsChanged" => {
            let changes = payload
                .get("changes")
                .and_then(Value::as_array)
                .ok_or_else(|| WmError::Protocol("WindowLayoutsChanged missing changes".into()))?;
            let mut parsed = Vec::with_capacity(changes.len());
            for change in changes {
                let pair = change.as_array().ok_or_else(|| {
                    WmError::Protocol("WindowLayoutsChanged entry is not a pair".into())
                })?;
                if pair.len() != 2 {
                    return Err(WmError::Protocol(
                        "WindowLayoutsChanged entry must have two elements".into(),
                    ));
                }
                let id = pair[0]
                    .as_u64()
                    .ok_or_else(|| WmError::Protocol("layout change id must be u64".into()))?;
                let layout: NiriWindowLayout = serde_json::from_value(pair[1].clone())?;
                parsed.push((id, layout));
            }
            NiriEvent::WindowLayoutsChanged { changes: parsed }
        }
        other => NiriEvent::Other {
            variant: other.to_string(),
        },
    })
}

fn f64_to_u32(value: f64) -> u32 {
    if !value.is_finite() || value <= 0.0 {
        0
    } else if value >= u32::MAX as f64 {
        u32::MAX
    } else {
        value.round() as u32
    }
}

fn f64_to_i32(value: f64) -> i32 {
    if !value.is_finite() {
        0
    } else {
        value.round().clamp(i32::MIN as f64, i32::MAX as f64) as i32
    }
}

fn window_geometry(layout: Option<&NiriWindowLayout>) -> (i32, i32, u32, u32) {
    let Some(layout) = layout else {
        return (0, 0, 0, 0);
    };
    let (x, y) = layout
        .tile_pos_in_workspace_view
        .map(|(x, y)| (f64_to_i32(x), f64_to_i32(y)))
        .unwrap_or((0, 0));
    let (width, height) = match (layout.tile_size, layout.window_size) {
        (Some((w, h)), _) => (f64_to_u32(w), f64_to_u32(h)),
        (None, Some((w, h))) => (w.max(0) as u32, h.max(0) as u32),
        (None, None) => (0, 0),
    };
    (x, y, width, height)
}

fn workspace_to_entry(raw: &NiriWorkspace) -> Windowset {
    let id = raw.id.to_string();
    let name = raw
        .name
        .clone()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| raw.idx.to_string());
    let projection = raw
        .output
        .as_ref()
        .filter(|output| !output.is_empty())
        .map(|output| format!("output:{output}"));
    let mut ws = Windowset::new(id, name)
        .with_coordinates(vec![raw.idx as i32])
        .with_active(raw.is_active || raw.is_focused)
        .with_urgent(raw.is_urgent)
        .with_capabilities(true, false, false, true);
    ws.projection = projection;
    ws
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

fn projection_screen(state: &ProviderSnapshot, projection_id: &str) -> Option<String> {
    state
        .projections
        .iter()
        .find(|projection| projection.id == projection_id)
        .and_then(|projection| projection.screens.first().cloned())
}

fn window_to_entry(raw: &NiriWindow, state: &ProviderSnapshot) -> Toplevel {
    let workspace = raw.workspace_id.map(|id| id.to_string());
    let screen = workspace
        .as_deref()
        .and_then(|workspace_id| workspace_screen(state, workspace_id));
    let (x, y, width, height) = window_geometry(raw.layout.as_ref());
    Toplevel {
        id: raw.id.to_string(),
        title: raw.title.clone().unwrap_or_default(),
        app_id: raw.app_id.clone().unwrap_or_default(),
        pid: raw.pid,
        workspace,
        screen,
        x,
        y,
        width,
        height,
        floating: raw.is_floating,
        fullscreen: false,
        focused: raw.is_focused,
        urgent: raw.is_urgent,
        mapped: true,
    }
}

/// Build a provider snapshot from niri `Outputs`, `Workspaces` and `Windows`
/// data.
pub fn snapshot_from_state(
    outputs: &BTreeMap<String, NiriOutput>,
    workspaces: &[NiriWorkspace],
    windows: &[NiriWindow],
) -> ProviderSnapshot {
    let mut screens = Vec::new();
    let mut projections: Vec<WindowsetProjection> = Vec::new();
    for (key, output) in outputs {
        let name = if output.name.is_empty() {
            key.clone()
        } else {
            output.name.clone()
        };
        projections.push(WindowsetProjection::new(
            format!("output:{name}"),
            vec![name.clone()],
        ));
        let Some(logical) = &output.logical else {
            continue;
        };
        let description = match (output.make.is_empty(), output.model.is_empty()) {
            (true, true) => name.clone(),
            (false, true) => output.make.clone(),
            (true, false) => output.model.clone(),
            (false, false) => format!("{} {}", output.make, output.model),
        };
        screens.push(Screen {
            name,
            description,
            width: logical.width,
            height: logical.height,
            scale: if logical.scale > 0.0 {
                logical.scale as f32
            } else {
                1.0
            },
            x: logical.x,
            y: logical.y,
            primary: false,
        });
    }

    let windowsets: Vec<Windowset> = workspaces.iter().map(workspace_to_entry).collect();
    for ws in &windowsets {
        if let Some(output) = ws
            .projection
            .as_deref()
            .and_then(|projection| projection.strip_prefix("output:"))
        {
            let id = format!("output:{output}");
            if !projections.iter().any(|projection| projection.id == id) {
                projections.push(WindowsetProjection::new(id, vec![output.to_string()]));
            }
        }
    }

    let mut snapshot = ProviderSnapshot {
        screens,
        projections,
        windowsets,
        windows: Vec::new(),
        focus: FocusState::default(),
    };
    snapshot.windows = windows
        .iter()
        .map(|window| window_to_entry(window, &snapshot))
        .collect();

    let focused_workspace = workspaces
        .iter()
        .find(|workspace| workspace.is_focused)
        .map(|workspace| workspace.id.to_string());
    let focused_window = windows
        .iter()
        .find(|window| window.is_focused)
        .map(|window| window.id.to_string());
    let focused_screen = focused_workspace
        .as_deref()
        .and_then(|id| workspace_screen(&snapshot, id));
    snapshot.focus = FocusState {
        focused_screen,
        focused_workspace,
        focused_window,
    };
    snapshot
}

fn upsert_window(state: &mut ProviderSnapshot, window: Toplevel) {
    if let Some(existing) = state.windows.iter_mut().find(|w| w.id == window.id) {
        *existing = window;
    } else {
        state.windows.push(window);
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

/// Apply a parsed niri event to cached provider state and return normalized
/// provider events.
pub fn map_niri_event(state: &mut ProviderSnapshot, event: &NiriEvent) -> Vec<ProviderEvent> {
    let mut events = Vec::new();
    match event {
        NiriEvent::WorkspacesChanged { workspaces } => {
            let entries: Vec<Windowset> = workspaces.iter().map(workspace_to_entry).collect();
            state.windowsets = entries.clone();
            events.push(ProviderEvent::WorkspacesReplaced { workspaces: entries });
            if let Some(focused) = workspaces.iter().find(|workspace| workspace.is_focused) {
                let mut focus = state.focus.clone();
                let id = focused.id.to_string();
                focus.focused_workspace = Some(id);
                if let Some(output) = focused.output.as_ref().filter(|o| !o.is_empty()) {
                    focus.focused_screen = Some(output.clone());
                }
                if focus != state.focus {
                    state.focus = focus.clone();
                    events.push(ProviderEvent::FocusChanged { focus });
                }
            }
        }
        NiriEvent::WorkspaceUrgencyChanged { id, urgent } => {
            let id = id.to_string();
            if let Some(ws) = state.windowsets.iter_mut().find(|ws| ws.id == id) {
                if ws.urgent != *urgent {
                    ws.urgent = *urgent;
                    events.push(ProviderEvent::WorkspaceUpsert {
                        workspace: ws.clone(),
                    });
                }
            } else {
                events.push(ProviderEvent::ResyncRequired);
            }
        }
        NiriEvent::WorkspaceActivated { id, focused } => {
            let id = id.to_string();
            let Some(index) = state.windowsets.iter().position(|ws| ws.id == id) else {
                events.push(ProviderEvent::ResyncRequired);
                return events;
            };
            let projection = state.windowsets[index].projection.clone();
            for (i, ws) in state.windowsets.iter_mut().enumerate() {
                if i == index {
                    continue;
                }
                if projection.is_some() && ws.projection == projection && ws.active {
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
            if *focused {
                let mut focus = state.focus.clone();
                focus.focused_workspace = Some(id);
                if let Some(projection_id) = &state.windowsets[index].projection {
                    if let Some(screen) = projection_screen(state, projection_id) {
                        focus.focused_screen = Some(screen);
                    }
                }
                if focus != state.focus {
                    state.focus = focus.clone();
                    events.push(ProviderEvent::FocusChanged { focus });
                }
            }
        }
        NiriEvent::WorkspaceActiveWindowChanged { .. } => {}
        NiriEvent::WindowsChanged { windows } => {
            let entries: Vec<Toplevel> = windows
                .iter()
                .map(|window| window_to_entry(window, state))
                .collect();
            state.windows = entries.clone();
            events.push(ProviderEvent::WindowsReplaced { windows: entries });
            let focused = windows
                .iter()
                .find(|window| window.is_focused)
                .map(|window| window.id.to_string());
            if state.focus.focused_window != focused {
                state.focus.focused_window = focused;
                let focus = state.focus.clone();
                events.push(ProviderEvent::FocusChanged { focus });
            }
        }
        NiriEvent::WindowOpenedOrChanged { window } => {
            let entry = window_to_entry(window, state);
            let id = entry.id.clone();
            upsert_window(state, entry.clone());
            events.push(ProviderEvent::WindowUpsert { window: entry });
            if window.is_focused {
                for other in state.windows.iter_mut() {
                    if other.id != id && other.focused {
                        other.focused = false;
                        events.push(ProviderEvent::WindowUpsert {
                            window: other.clone(),
                        });
                    }
                }
                if state.focus.focused_window.as_deref() != Some(id.as_str()) {
                    state.focus.focused_window = Some(id);
                    let focus = state.focus.clone();
                    events.push(ProviderEvent::FocusChanged { focus });
                }
            }
        }
        NiriEvent::WindowClosed { id } => {
            let id = id.to_string();
            state.windows.retain(|window| window.id != id);
            events.push(ProviderEvent::WindowRemove { id: id.clone() });
            if state.focus.focused_window.as_deref() == Some(id.as_str()) {
                state.focus.focused_window = None;
                let focus = state.focus.clone();
                events.push(ProviderEvent::FocusChanged { focus });
            }
        }
        NiriEvent::WindowFocusChanged { id } => {
            let target = id.map(|id| id.to_string());
            if !set_focused_window(state, target, &mut events) {
                events.push(ProviderEvent::ResyncRequired);
            }
        }
        NiriEvent::WindowUrgencyChanged { id, urgent } => {
            let id = id.to_string();
            if let Some(window) = state.windows.iter_mut().find(|window| window.id == id) {
                if window.urgent != *urgent {
                    window.urgent = *urgent;
                    events.push(ProviderEvent::WindowUpsert {
                        window: window.clone(),
                    });
                }
            } else {
                events.push(ProviderEvent::ResyncRequired);
            }
        }
        NiriEvent::WindowLayoutsChanged { changes } => {
            for (id, layout) in changes {
                let id = id.to_string();
                if let Some(window) = state.windows.iter_mut().find(|window| window.id == id) {
                    let (x, y, width, height) = window_geometry(Some(layout));
                    if (window.x, window.y, window.width, window.height) != (x, y, width, height) {
                        window.x = x;
                        window.y = y;
                        window.width = width;
                        window.height = height;
                        events.push(ProviderEvent::WindowUpsert {
                            window: window.clone(),
                        });
                    }
                }
            }
        }
        NiriEvent::Other { .. } => {}
    }
    events
}

fn workspace_reference(state: &ProviderSnapshot, id: &str) -> NiriWorkspaceReference {
    if let Ok(numeric) = id.parse::<u64>() {
        return NiriWorkspaceReference::Id(numeric);
    }
    if let Some(ws) = state.windowsets.iter().find(|ws| ws.id == id) {
        if let Ok(numeric) = ws.name.parse::<u64>() {
            return NiriWorkspaceReference::Id(numeric);
        }
        return NiriWorkspaceReference::Name(ws.name.clone());
    }
    NiriWorkspaceReference::Name(id.to_string())
}

fn projection_output(projection: &str) -> &str {
    projection.strip_prefix("output:").unwrap_or(projection)
}

/// Encode a normalized command into niri IPC requests.
pub fn encode_requests(
    state: &ProviderSnapshot,
    command: &WmCommand,
) -> Result<Vec<NiriRequest>> {
    match command {
        WmCommand::Activate { workspace } => Ok(vec![NiriRequest::ActionFocusWorkspace {
            reference: workspace_reference(state, workspace),
            skip_animation: false,
        }]),
        WmCommand::Deactivate { .. } => {
            Err(WmError::Unsupported("niri cannot deactivate workspaces".into()))
        }
        WmCommand::Remove { .. } => {
            Err(WmError::Unsupported("niri provider cannot remove workspaces".into()))
        }
        WmCommand::AssignProjection {
            workspace,
            projection,
        } => {
            let output = projection_output(projection);
            if output.is_empty() {
                return Err(WmError::InvalidState("empty projection output".into()));
            }
            Ok(vec![NiriRequest::ActionMoveWorkspaceToMonitor {
                reference: Some(workspace_reference(state, workspace)),
                output: output.to_string(),
            }])
        }
        WmCommand::Create { .. } => {
            Err(WmError::Unsupported("niri cannot create empty workspaces".into()))
        }
        WmCommand::Rename { workspace, name } => {
            if name.trim().is_empty() {
                return Err(WmError::InvalidState("empty workspace name".into()));
            }
            Ok(vec![NiriRequest::ActionSetWorkspaceName {
                reference: Some(workspace_reference(state, workspace)),
                name: name.clone(),
            }])
        }
    }
}

/// Transport abstraction for niri IPC. Tests inject mocks; no sockets are
/// opened unless [`UnixNiriTransport::connect`] is called explicitly.
pub trait NiriTransport {
    /// Send one request JSON value and return the reply line.
    fn request(&mut self, request: &str) -> Result<String>;
    /// Return the next event line, or `None` when none is buffered.
    fn poll_event(&mut self) -> Result<Option<String>>;
}

fn take_line(buffer: &mut Vec<u8>) -> Option<String> {
    let position = buffer.iter().position(|byte| *byte == b'\n')?;
    let line: Vec<u8> = buffer.drain(..=position).collect();
    let text = String::from_utf8_lossy(&line);
    Some(text.trim_end_matches(['\r', '\n']).to_string())
}

fn read_line_blocking(stream: &mut UnixStream, buffer: &mut Vec<u8>) -> Result<String> {
    loop {
        if let Some(line) = take_line(buffer) {
            return Ok(line);
        }
        let mut chunk = [0u8; 4096];
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            if buffer.is_empty() {
                return Err(WmError::Io("niri socket closed".to_string()));
            }
            let line = String::from_utf8_lossy(buffer).trim_end().to_string();
            buffer.clear();
            return Ok(line);
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
}

/// Live niri Unix-socket transport: one request socket and one event stream
/// socket as required by niri's IPC documentation.
pub struct UnixNiriTransport {
    request_stream: UnixStream,
    event_stream: UnixStream,
    request_buf: Vec<u8>,
    event_buf: Vec<u8>,
}

impl UnixNiriTransport {
    pub fn connect(socket_path: &Path) -> Result<Self> {
        let request_stream = UnixStream::connect(socket_path)?;
        let mut event_stream = UnixStream::connect(socket_path)?;
        let request_buf = Vec::new();
        let mut event_buf = Vec::new();

        event_stream.write_all(NiriRequest::EventStream.encode_line().as_bytes())?;
        event_stream.flush()?;
        let handshake = read_line_blocking(&mut event_stream, &mut event_buf)?;
        let reply = parse_reply(&handshake)?;
        if let Err(message) = reply.result {
            return Err(WmError::CommandFailed(message));
        }
        event_stream.set_nonblocking(true)?;
        Ok(Self {
            request_stream,
            event_stream,
            request_buf,
            event_buf,
        })
    }
}

impl NiriTransport for UnixNiriTransport {
    fn request(&mut self, request: &str) -> Result<String> {
        self.request_stream.write_all(request.as_bytes())?;
        self.request_stream.write_all(b"\n")?;
        self.request_stream.flush()?;
        read_line_blocking(&mut self.request_stream, &mut self.request_buf)
    }

    fn poll_event(&mut self) -> Result<Option<String>> {
        loop {
            if let Some(line) = take_line(&mut self.event_buf) {
                return Ok(Some(line));
            }
            let mut chunk = [0u8; 4096];
            match self.event_stream.read(&mut chunk) {
                Ok(0) => return Ok(None),
                Ok(read) => self.event_buf.extend_from_slice(&chunk[..read]),
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => return Ok(None),
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err.into()),
            }
        }
    }
}

/// niri provider backed by an injected transport.
pub struct NiriProvider {
    transport: Box<dyn NiriTransport>,
    state: ProviderSnapshot,
    capabilities: ProviderCapabilities,
}

impl NiriProvider {
    pub fn from_transport(transport: Box<dyn NiriTransport>) -> Self {
        Self {
            transport,
            state: ProviderSnapshot::default(),
            capabilities: ProviderCapabilities {
                activate: true,
                deactivate: false,
                remove: false,
                set_projection: true,
                create: false,
                rename: true,
                toplevels: true,
                events: true,
            },
        }
    }

    pub fn new(transport: Box<dyn NiriTransport>) -> Self {
        Self::from_transport(transport)
    }

    /// Explicitly connect to `$NIRI_SOCKET`.
    pub fn connect(env: &WmEnvironment) -> Result<Self> {
        let path = env
            .niri_socket_path()
            .ok_or_else(|| WmError::Unavailable("NIRI_SOCKET is not set".to_string()))?;
        let transport = UnixNiriTransport::connect(&path)?;
        Ok(Self::from_transport(Box::new(transport)))
    }

    pub fn state(&self) -> &ProviderSnapshot {
        &self.state
    }

    pub fn set_state(&mut self, state: ProviderSnapshot) {
        self.state = state;
    }

    fn request_response(&mut self, request: &NiriRequest) -> Result<NiriResponse> {
        let line = self.transport.request(&request.encode())?;
        let reply = parse_reply(&line)?;
        reply.result.map_err(WmError::CommandFailed)
    }
}

impl WmProvider for NiriProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Niri
    }

    fn capabilities(&self) -> ProviderCapabilities {
        self.capabilities
    }

    fn snapshot(&mut self) -> Result<ProviderSnapshot> {
        let workspaces = match self.request_response(&NiriRequest::Workspaces)? {
            NiriResponse::Workspaces(workspaces) => workspaces,
            other => {
                return Err(WmError::Protocol(format!(
                    "unexpected niri Workspaces reply: {other:?}"
                )));
            }
        };
        let windows = match self.request_response(&NiriRequest::Windows)? {
            NiriResponse::Windows(windows) => windows,
            other => {
                return Err(WmError::Protocol(format!(
                    "unexpected niri Windows reply: {other:?}"
                )));
            }
        };
        let outputs = match self.request_response(&NiriRequest::Outputs)? {
            NiriResponse::Outputs(outputs) => outputs,
            other => {
                return Err(WmError::Protocol(format!(
                    "unexpected niri Outputs reply: {other:?}"
                )));
            }
        };
        let snapshot = snapshot_from_state(&outputs, &workspaces, &windows);
        self.state = snapshot.clone();
        Ok(snapshot)
    }

    fn poll_events(&mut self) -> Result<Vec<ProviderEvent>> {
        let mut events = Vec::new();
        while let Some(line) = self.transport.poll_event()? {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let event = parse_event(trimmed)?;
            events.extend(map_niri_event(&mut self.state, &event));
        }
        Ok(events)
    }

    fn dispatch(&mut self, command: &WmCommand) -> Result<()> {
        let requests = encode_requests(&self.state, command)?;
        for request in requests {
            match self.request_response(&request)? {
                NiriResponse::Handled => {}
                other => {
                    return Err(WmError::CommandFailed(format!(
                        "unexpected niri action reply: {other:?}"
                    )));
                }
            }
        }
        Ok(())
    }
}
