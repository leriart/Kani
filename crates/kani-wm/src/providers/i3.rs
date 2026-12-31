// SPDX-License-Identifier: AGPL-3.0-only
//! Sway/i3 `i3-ipc` provider: binary framing codec, JSON snapshot/event
//! parsing, command encoding and a transport-injected provider.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Result, WmError};
use crate::model::{FocusState, Screen, Toplevel, Windowset, WindowsetProjection};
use crate::provider::{
    ProviderCapabilities, ProviderEvent, ProviderKind, ProviderSnapshot, WmCommand, WmProvider,
};
use crate::registry::WmEnvironment;

/// Magic header prefix of every i3-ipc frame.
pub const I3_IPC_MAGIC: &[u8; 6] = b"i3-ipc";
/// Header size: 6-byte magic + u32 length + u32 type (native byte order).
pub const I3_IPC_HEADER_LEN: usize = 14;
/// Upper bound accepted for a single payload (guards against corrupt headers).
pub const I3_IPC_MAX_PAYLOAD: usize = 16 * 1024 * 1024;
/// Bit set on event message types.
pub const I3_EVENT_BIT: u32 = 0x8000_0000;

/// i3-ipc message types (requests/replies).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum I3MessageType {
    RunCommand = 0,
    GetWorkspaces = 1,
    Subscribe = 2,
    GetOutputs = 3,
    GetTree = 4,
    GetMarks = 5,
    GetBarConfig = 6,
    GetVersion = 7,
    GetBindingModes = 8,
    GetConfig = 9,
    SendTick = 10,
    Sync = 11,
    GetBindingState = 12,
    GetInputs = 100,
    GetSeats = 101,
}

impl I3MessageType {
    pub const fn wire(self) -> u32 {
        self as u32
    }

    pub fn from_wire(value: u32) -> Option<Self> {
        Some(match value {
            0 => Self::RunCommand,
            1 => Self::GetWorkspaces,
            2 => Self::Subscribe,
            3 => Self::GetOutputs,
            4 => Self::GetTree,
            5 => Self::GetMarks,
            6 => Self::GetBarConfig,
            7 => Self::GetVersion,
            8 => Self::GetBindingModes,
            9 => Self::GetConfig,
            10 => Self::SendTick,
            11 => Self::Sync,
            12 => Self::GetBindingState,
            100 => Self::GetInputs,
            101 => Self::GetSeats,
            _ => return None,
        })
    }
}

/// i3-ipc event types (message type with [`I3_EVENT_BIT`] set).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum I3EventType {
    Workspace = 0,
    Output = 1,
    Mode = 2,
    Window = 3,
    BarConfigUpdate = 4,
    Binding = 5,
    Shutdown = 6,
    Tick = 7,
}

impl I3EventType {
    pub const fn event_wire(self) -> u32 {
        I3_EVENT_BIT | self as u32
    }

    pub fn from_event_wire(value: u32) -> Option<Self> {
        if value & I3_EVENT_BIT == 0 {
            return None;
        }
        Some(match value & !I3_EVENT_BIT {
            0 => Self::Workspace,
            1 => Self::Output,
            2 => Self::Mode,
            3 => Self::Window,
            4 => Self::BarConfigUpdate,
            5 => Self::Binding,
            6 => Self::Shutdown,
            7 => Self::Tick,
            _ => return None,
        })
    }
}

/// One decoded i3-ipc frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct I3Message {
    /// Raw message type; compare with [`I3MessageType::wire`] or
    /// [`I3EventType::event_wire`].
    pub message_type: u32,
    pub payload: Vec<u8>,
}

impl I3Message {
    pub fn is_event(&self) -> bool {
        self.message_type & I3_EVENT_BIT != 0
    }

    pub fn event_type(&self) -> Option<I3EventType> {
        I3EventType::from_event_wire(self.message_type)
    }

    pub fn payload_str(&self) -> Result<&str> {
        std::str::from_utf8(&self.payload)
            .map_err(|err| WmError::Protocol(format!("invalid UTF-8 payload: {err}")))
    }

    pub fn payload_json(&self) -> Result<Value> {
        Ok(serde_json::from_str(self.payload_str()?)?)
    }
}

/// Encode a typed i3-ipc message.
pub fn encode_message(kind: I3MessageType, payload: &[u8]) -> Vec<u8> {
    encode_raw(kind.wire(), payload)
}

/// Encode an i3-ipc message with a raw message type (for events/tests).
pub fn encode_raw(message_type: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(I3_IPC_HEADER_LEN + payload.len());
    out.extend_from_slice(I3_IPC_MAGIC);
    out.extend_from_slice(&(payload.len() as u32).to_ne_bytes());
    out.extend_from_slice(&message_type.to_ne_bytes());
    out.extend_from_slice(payload);
    out
}

/// Decode a complete frame from the start of `input`.
///
/// Returns `Ok(None)` when more bytes are needed, `Ok(Some((message,
/// consumed)))` on success.
pub fn decode_frame(input: &[u8]) -> Result<Option<(I3Message, usize)>> {
    if input.len() < I3_IPC_HEADER_LEN {
        return Ok(None);
    }
    if &input[..6] != I3_IPC_MAGIC {
        return Err(WmError::Protocol("invalid i3-ipc magic".to_string()));
    }
    let length = u32::from_ne_bytes([input[6], input[7], input[8], input[9]]) as usize;
    if length > I3_IPC_MAX_PAYLOAD {
        return Err(WmError::Protocol(format!(
            "i3-ipc payload too large: {length} bytes"
        )));
    }
    let message_type = u32::from_ne_bytes([input[10], input[11], input[12], input[13]]);
    let total = I3_IPC_HEADER_LEN + length;
    if input.len() < total {
        return Ok(None);
    }
    let payload = input[I3_IPC_HEADER_LEN..total].to_vec();
    Ok(Some((
        I3Message {
            message_type,
            payload,
        },
        total,
    )))
}

/// Incremental i3-ipc frame decoder for partial socket reads.
#[derive(Debug, Default)]
pub struct I3MessageDecoder {
    buffer: Vec<u8>,
}

impl I3MessageDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    pub fn buffered_len(&self) -> usize {
        self.buffer.len()
    }

    /// Pop the next complete frame, if any.
    pub fn next_message(&mut self) -> Result<Option<I3Message>> {
        match decode_frame(&self.buffer)? {
            Some((message, consumed)) => {
                self.buffer.drain(..consumed);
                Ok(Some(message))
            }
            None => Ok(None),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct RawI3Rect {
    #[serde(default)]
    x: i64,
    #[serde(default)]
    y: i64,
    #[serde(default)]
    width: i64,
    #[serde(default)]
    height: i64,
}

#[derive(Debug, Clone, Deserialize)]
struct RawI3Workspace {
    #[serde(default)]
    num: Option<i32>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    visible: bool,
    #[serde(default)]
    focused: bool,
    #[serde(default)]
    urgent: bool,
    #[serde(default)]
    output: Option<String>,
    #[serde(default)]
    id: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawI3Output {
    #[serde(default)]
    name: String,
    #[serde(default = "default_true")]
    active: bool,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    rect: Option<RawI3Rect>,
    #[serde(default)]
    scale: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct RawWindowProperties {
    #[serde(default)]
    class: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct RawI3Node {
    #[serde(rename = "type", default)]
    node_type: String,
    #[serde(default)]
    id: Option<u64>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    nodes: Vec<RawI3Node>,
    #[serde(default)]
    floating_nodes: Vec<RawI3Node>,
    #[serde(default)]
    focused: bool,
    #[serde(default)]
    urgent: bool,
    #[serde(default)]
    output: Option<String>,
    #[serde(default)]
    app_id: Option<String>,
    #[serde(default)]
    window: Option<u64>,
    #[serde(default)]
    window_properties: Option<RawWindowProperties>,
    #[serde(default)]
    rect: Option<RawI3Rect>,
    #[serde(default)]
    geometry: Option<RawI3Rect>,
    #[serde(default)]
    fullscreen_mode: Option<i32>,
    #[serde(default)]
    pid: Option<i32>,
    #[serde(default)]
    visible: Option<bool>,
}

fn default_true() -> bool {
    true
}

fn clamp_i32(value: i64) -> i32 {
    value.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

fn clamp_u32(value: i64) -> u32 {
    value.clamp(0, u32::MAX as i64) as u32
}

fn workspace_from_raw(raw: &RawI3Workspace, index: usize) -> Option<Windowset> {
    if raw.name.starts_with("__i3") {
        return None;
    }
    let id = raw
        .id
        .map(|id| id.to_string())
        .unwrap_or_else(|| raw.name.clone());
    let name = if raw.name.is_empty() {
        id.clone()
    } else {
        raw.name.clone()
    };
    let coordinate = match raw.num {
        Some(num) if num >= 0 => num,
        _ => index as i32,
    };
    let mut ws = Windowset::new(id, name)
        .with_coordinates(vec![coordinate])
        .with_active(raw.focused || raw.visible)
        .with_urgent(raw.urgent)
        .with_capabilities(true, false, false, true);
    ws.projection = raw
        .output
        .as_ref()
        .filter(|output| !output.is_empty())
        .map(|output| format!("output:{output}"));
    Some(ws)
}

fn parse_workspaces_detail(
    json: &str,
) -> Result<(Vec<Windowset>, Option<String>, Option<String>)> {
    let raw: Vec<RawI3Workspace> = serde_json::from_str(json)?;
    let mut workspaces = Vec::new();
    let mut focused_workspace = None;
    let mut focused_screen = None;
    for (index, item) in raw.iter().enumerate() {
        let Some(ws) = workspace_from_raw(item, index) else {
            continue;
        };
        if item.focused {
            focused_workspace = Some(ws.id.clone());
            if let Some(output) = &item.output {
                if !output.is_empty() {
                    focused_screen = Some(output.clone());
                }
            }
        }
        workspaces.push(ws);
    }
    if focused_workspace.is_none() {
        if let Some(ws) = workspaces.iter().find(|ws| ws.active) {
            focused_workspace = Some(ws.id.clone());
            focused_screen = ws
                .projection
                .as_deref()
                .and_then(|p| p.strip_prefix("output:"))
                .map(str::to_string);
        }
    }
    Ok((workspaces, focused_workspace, focused_screen))
}

/// Parse `GET_WORKSPACES` JSON into windowset models.
pub fn parse_workspaces(json: &str) -> Result<Vec<Windowset>> {
    Ok(parse_workspaces_detail(json)?.0)
}

/// Parse `GET_OUTPUTS` JSON into screen models.
pub fn parse_outputs(json: &str) -> Result<Vec<Screen>> {
    let raw: Vec<RawI3Output> = serde_json::from_str(json)?;
    Ok(raw
        .into_iter()
        .filter(|output| output.active && !output.name.is_empty())
        .map(|output| {
            let rect = output.rect.unwrap_or(RawI3Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            });
            let scale = output
                .scale
                .filter(|scale| *scale > 0.0)
                .unwrap_or(1.0) as f32;
            Screen {
                description: output.name.clone(),
                name: output.name,
                width: clamp_u32(rect.width),
                height: clamp_u32(rect.height),
                scale,
                x: clamp_i32(rect.x),
                y: clamp_i32(rect.y),
                primary: output.primary,
            }
        })
        .collect())
}

#[derive(Debug, Clone, Default)]
struct TreeContext {
    workspace: Option<String>,
    output: Option<String>,
    floating: bool,
}

fn walk_tree(node: &RawI3Node, context: &TreeContext, out: &mut Vec<Toplevel>) {
    let mut context = context.clone();
    let node_type = node.node_type.as_str();

    if node_type == "workspace" {
        context.workspace = node
            .id
            .map(|id| id.to_string())
            .or_else(|| node.name.clone());
        if let Some(output) = &node.output {
            if !output.is_empty() {
                context.output = Some(output.clone());
            }
        }
    } else if node_type == "output" {
        if let Some(output) = node
            .output
            .as_ref()
            .filter(|s| !s.is_empty())
            .or_else(|| node.name.as_ref())
        {
            context.output = Some(output.clone());
        }
    } else if node_type == "floating_con" {
        context.floating = true;
    }
    if node_type != "workspace" && node_type != "output" {
        if let Some(output) = &node.output {
            if !output.is_empty() {
                context.output = Some(output.clone());
            }
        }
    }

    let has_window_identity = node.window.is_some()
        || node
            .app_id
            .as_deref()
            .is_some_and(|app_id| !app_id.is_empty())
        || node.window_properties.is_some();
    let is_window = (node_type == "con" || node_type == "floating_con") && has_window_identity;
    if is_window {
        let props = node.window_properties.clone().unwrap_or_default();
        let id = node
            .id
            .map(|id| id.to_string())
            .or_else(|| node.window.map(|window| format!("x11:{window}")))
            .unwrap_or_default();
        let title = node
            .name
            .clone()
            .or_else(|| props.title.clone())
            .unwrap_or_default();
        let app_id = node
            .app_id
            .clone()
            .filter(|app| !app.is_empty())
            .or_else(|| props.class.clone())
            .unwrap_or_default();
        let rect = node.rect.as_ref().or(node.geometry.as_ref());
        let (x, y, width, height) = match rect {
            Some(rect) => (
                clamp_i32(rect.x),
                clamp_i32(rect.y),
                clamp_u32(rect.width),
                clamp_u32(rect.height),
            ),
            None => (0, 0, 0, 0),
        };
        out.push(Toplevel {
            id,
            title,
            app_id,
            pid: node.pid,
            workspace: context.workspace.clone(),
            screen: context.output.clone(),
            x,
            y,
            width,
            height,
            floating: context.floating || node_type == "floating_con",
            fullscreen: node.fullscreen_mode.unwrap_or(0) != 0,
            focused: node.focused,
            urgent: node.urgent,
            mapped: node.visible.unwrap_or(true),
        });
    }

    for child in &node.nodes {
        walk_tree(child, &context, out);
    }
    for child in &node.floating_nodes {
        let mut floating_context = context.clone();
        floating_context.floating = true;
        walk_tree(child, &floating_context, out);
    }
}

/// Parse `GET_TREE` JSON into toplevel windows.
pub fn parse_tree(json: &str) -> Result<Vec<Toplevel>> {
    let root: RawI3Node = serde_json::from_str(json)?;
    let mut windows = Vec::new();
    walk_tree(&root, &TreeContext::default(), &mut windows);
    Ok(windows)
}

/// `GET_VERSION` reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct I3Version {
    #[serde(default)]
    pub major: u32,
    #[serde(default)]
    pub minor: u32,
    #[serde(default)]
    pub patch: u32,
    #[serde(default)]
    pub human_readable: String,
    #[serde(default)]
    pub loaded_config_file_name: Option<String>,
}

/// Parse `GET_VERSION` JSON.
pub fn parse_version(json: &str) -> Result<I3Version> {
    Ok(serde_json::from_str(json)?)
}

/// Build a provider snapshot from GET_WORKSPACES, GET_OUTPUTS and GET_TREE
/// payloads.
pub fn snapshot_from_json(
    workspaces_json: &str,
    outputs_json: &str,
    tree_json: &str,
) -> Result<ProviderSnapshot> {
    let (windowsets, focused_workspace, focused_screen) =
        parse_workspaces_detail(workspaces_json)?;
    let screens = parse_outputs(outputs_json)?;
    let windows = parse_tree(tree_json)?;

    let mut projections: Vec<WindowsetProjection> = screens
        .iter()
        .map(|screen| {
            WindowsetProjection::new(
                format!("output:{}", screen.name),
                vec![screen.name.clone()],
            )
        })
        .collect();
    for ws in &windowsets {
        if let Some(output) = ws
            .projection
            .as_deref()
            .and_then(|p| p.strip_prefix("output:"))
        {
            let id = format!("output:{output}");
            if !projections.iter().any(|projection| projection.id == id) {
                projections.push(WindowsetProjection::new(
                    id,
                    if output.is_empty() {
                        Vec::new()
                    } else {
                        vec![output.to_string()]
                    },
                ));
            }
        }
    }

    let focused_window = windows
        .iter()
        .find(|window| window.focused)
        .map(|window| window.id.clone());

    let focus = FocusState {
        focused_screen,
        focused_workspace,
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

/// Workspace change reported by an i3 workspace event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum I3WorkspaceChange {
    Focus,
    Init,
    Empty,
    Urgent,
    Rename,
    Restored,
    Unknown(String),
}

impl I3WorkspaceChange {
    fn parse(value: &str) -> Self {
        match value {
            "focus" => Self::Focus,
            "init" => Self::Init,
            "empty" => Self::Empty,
            "urgent" => Self::Urgent,
            "rename" => Self::Rename,
            "restored" => Self::Restored,
            other => Self::Unknown(other.to_string()),
        }
    }
}

/// Parsed i3-ipc event.
#[derive(Debug, Clone, PartialEq)]
pub enum I3Event {
    Workspace {
        change: I3WorkspaceChange,
        current: Option<Windowset>,
        old: Option<Windowset>,
        focused: bool,
    },
    Output {
        change: String,
    },
    Window {
        change: String,
        container: Option<Toplevel>,
    },
    Mode {
        change: String,
    },
    BarConfigUpdate {
        id: String,
    },
    Binding {
        change: String,
    },
    Shutdown {
        change: String,
    },
    Tick {
        first: bool,
        payload: String,
    },
    Unknown {
        event_type: u32,
    },
}

fn parse_optional_workspace(value: Option<&Value>) -> Result<Option<Windowset>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => {
            let raw: RawI3Workspace = serde_json::from_value(value.clone())?;
            Ok(workspace_from_raw(&raw, 0))
        }
    }
}

fn parse_container(value: Option<&Value>) -> Result<Option<Toplevel>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let node: RawI3Node = serde_json::from_value(value.clone())?;
    let mut windows = Vec::new();
    walk_tree(&node, &TreeContext::default(), &mut windows);
    Ok(windows.into_iter().next())
}

/// Parse an i3-ipc event message.
pub fn parse_event(message: &I3Message) -> Result<I3Event> {
    if !message.is_event() {
        return Err(WmError::Protocol(format!(
            "i3-ipc message type {} is not an event",
            message.message_type
        )));
    }
    let event_type = message.event_type();
    let payload = message.payload_json().unwrap_or(Value::Null);
    match event_type {
        Some(I3EventType::Workspace) => {
            let change_text = payload
                .get("change")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let current_raw = payload.get("current").and_then(Value::as_object);
            let focused = current_raw
                .and_then(|obj| obj.get("focused"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Ok(I3Event::Workspace {
                change: I3WorkspaceChange::parse(change_text),
                current: parse_optional_workspace(payload.get("current"))?,
                old: parse_optional_workspace(payload.get("old"))?,
                focused,
            })
        }
        Some(I3EventType::Output) => Ok(I3Event::Output {
            change: payload
                .get("change")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        }),
        Some(I3EventType::Window) => Ok(I3Event::Window {
            change: payload
                .get("change")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            container: parse_container(payload.get("container"))?,
        }),
        Some(I3EventType::Mode) => Ok(I3Event::Mode {
            change: payload
                .get("change")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        }),
        Some(I3EventType::BarConfigUpdate) => Ok(I3Event::BarConfigUpdate {
            id: payload
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        }),
        Some(I3EventType::Binding) => Ok(I3Event::Binding {
            change: payload
                .get("change")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        }),
        Some(I3EventType::Shutdown) => Ok(I3Event::Shutdown {
            change: payload
                .get("change")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        }),
        Some(I3EventType::Tick) => {
            let (first, tick_payload) = match &payload {
                Value::String(text) => (false, text.clone()),
                Value::Object(map) => (
                    map.get("first").and_then(Value::as_bool).unwrap_or(false),
                    map.get("payload")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                ),
                _ => (false, String::new()),
            };
            Ok(I3Event::Tick {
                first,
                payload: tick_payload,
            })
        }
        None => Ok(I3Event::Unknown {
            event_type: message.message_type,
        }),
    }
}

fn upsert_workspace(state: &mut ProviderSnapshot, workspace: Windowset) {
    if let Some(existing) = state
        .windowsets
        .iter_mut()
        .find(|ws| ws.id == workspace.id)
    {
        *existing = workspace;
    } else {
        state.windowsets.push(workspace);
    }
}

fn output_screen_of(workspace: &Windowset) -> Option<String> {
    workspace
        .projection
        .as_deref()
        .and_then(|projection| projection.strip_prefix("output:"))
        .map(str::to_string)
}

/// Apply a parsed i3 event to cached provider state and return normalized
/// provider events.
pub fn map_i3_event(state: &mut ProviderSnapshot, event: &I3Event) -> Vec<ProviderEvent> {
    let mut events = Vec::new();
    match event {
        I3Event::Workspace {
            change,
            current,
            old,
            focused,
        } => {
            if matches!(change, I3WorkspaceChange::Empty) {
                if let Some(old) = old {
                    state.windowsets.retain(|ws| ws.id != old.id);
                    events.push(ProviderEvent::WorkspaceRemove { id: old.id.clone() });
                    if state.focus.focused_workspace.as_deref() == Some(old.id.as_str()) {
                        state.focus.focused_workspace = None;
                        let focus = state.focus.clone();
                        events.push(ProviderEvent::FocusChanged { focus });
                    }
                }
                if let Some(current) = current {
                    upsert_workspace(state, current.clone());
                    events.push(ProviderEvent::WorkspaceUpsert {
                        workspace: current.clone(),
                    });
                }
                return events;
            }

            if let Some(current) = current {
                if matches!(change, I3WorkspaceChange::Rename) && old.is_some() {
                    if let Some(old) = old {
                        state.windowsets.retain(|ws| ws.id != old.id);
                        events.push(ProviderEvent::WorkspaceRemove { id: old.id.clone() });
                    }
                }
                upsert_workspace(state, current.clone());
                events.push(ProviderEvent::WorkspaceUpsert {
                    workspace: current.clone(),
                });
            }

            if let Some(old) = old {
                let same_as_current = current
                    .as_ref()
                    .is_some_and(|current| current.id == old.id);
                if !same_as_current && !matches!(change, I3WorkspaceChange::Rename) {
                    let mut updated = old.clone();
                    if current.as_ref().is_some_and(|current| current.active) {
                        updated.active = false;
                    }
                    upsert_workspace(state, updated.clone());
                    events.push(ProviderEvent::WorkspaceUpsert { workspace: updated });
                }
            }

            if *focused {
                if let Some(current) = current {
                    let mut focus = state.focus.clone();
                    focus.focused_workspace = Some(current.id.clone());
                    if let Some(screen) = output_screen_of(current) {
                        focus.focused_screen = Some(screen);
                    }
                    if focus != state.focus {
                        state.focus = focus.clone();
                        events.push(ProviderEvent::FocusChanged { focus });
                    }
                }
            }
        }
        I3Event::Output { .. } | I3Event::Window { .. } | I3Event::Shutdown { .. } => {
            events.push(ProviderEvent::ResyncRequired);
        }
        I3Event::Mode { .. }
        | I3Event::BarConfigUpdate { .. }
        | I3Event::Binding { .. }
        | I3Event::Tick { .. }
        | I3Event::Unknown { .. } => {}
    }
    events
}

fn quote_i3(value: &str) -> String {
    if !value.is_empty()
        && value.chars().all(|ch| {
            ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | ':' | '/' | '@' | '+')
        })
    {
        value.to_string()
    } else {
        format!(
            "\"{}\"",
            value.replace('\\', "\\\\").replace('"', "\\\"")
        )
    }
}

fn resolve_name(state: &ProviderSnapshot, id: &str) -> String {
    state
        .windowsets
        .iter()
        .find(|ws| ws.id == id || ws.name == id)
        .map(|ws| ws.name.clone())
        .unwrap_or_else(|| id.to_string())
}

fn projection_output(projection: &str) -> &str {
    projection.strip_prefix("output:").unwrap_or(projection)
}

/// Encode a normalized command into an i3/sway command string.
pub fn encode_commands(state: &ProviderSnapshot, command: &WmCommand) -> Result<Vec<String>> {
    match command {
        WmCommand::Activate { workspace } => {
            let name = resolve_name(state, workspace);
            Ok(vec![format!("workspace {}", quote_i3(&name))])
        }
        WmCommand::Deactivate { .. } => {
            Err(WmError::Unsupported("i3/sway cannot deactivate workspaces".into()))
        }
        WmCommand::Remove { .. } => {
            Err(WmError::Unsupported("i3/sway provider cannot remove workspaces".into()))
        }
        WmCommand::AssignProjection {
            workspace,
            projection,
        } => {
            let name = resolve_name(state, workspace);
            let output = projection_output(projection);
            if output.is_empty() {
                return Err(WmError::InvalidState("empty projection output".into()));
            }
            Ok(vec![format!(
                "workspace {}; move workspace to output {}",
                quote_i3(&name),
                quote_i3(output)
            )])
        }
        WmCommand::Create { name, projection } => {
            if name.trim().is_empty() {
                return Err(WmError::InvalidState("empty workspace name".into()));
            }
            let mut command = format!("workspace {}", quote_i3(name));
            if let Some(projection) = projection {
                let output = projection_output(projection);
                if !output.is_empty() {
                    command.push_str(&format!(
                        "; move workspace to output {}",
                        quote_i3(output)
                    ));
                }
            }
            Ok(vec![command])
        }
        WmCommand::Rename { workspace, name } => {
            if name.trim().is_empty() {
                return Err(WmError::InvalidState("empty workspace name".into()));
            }
            let old = resolve_name(state, workspace);
            Ok(vec![format!(
                "rename workspace {} to {}",
                quote_i3(&old),
                quote_i3(name)
            )])
        }
    }
}

/// Transport abstraction for i3-ipc. Tests inject pure/mock transports and
/// never open sockets.
pub trait I3Transport {
    /// Send a request and return the reply payload bytes.
    fn request(&mut self, kind: I3MessageType, payload: &[u8]) -> Result<Vec<u8>>;
    /// Poll the next event message without blocking.
    fn poll_event(&mut self) -> Result<Option<I3Message>>;
    /// Subscribe to event names (`workspace`, `output`, `window`, ...).
    fn subscribe(&mut self, events: &[&str]) -> Result<()>;
}

fn read_message_blocking(
    stream: &mut UnixStream,
    decoder: &mut I3MessageDecoder,
) -> Result<I3Message> {
    loop {
        if let Some(message) = decoder.next_message()? {
            return Ok(message);
        }
        let mut chunk = [0u8; 4096];
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            return Err(WmError::Io("i3-ipc socket closed".to_string()));
        }
        decoder.feed(&chunk[..read]);
    }
}

/// Live i3/sway Unix-socket transport. Uses two connections: one for
/// blocking requests/replies and one subscribed event stream.
pub struct UnixI3Transport {
    request_stream: UnixStream,
    event_stream: UnixStream,
    request_decoder: I3MessageDecoder,
    event_decoder: I3MessageDecoder,
}

impl UnixI3Transport {
    pub fn connect(socket_path: &Path) -> Result<Self> {
        let request_stream = UnixStream::connect(socket_path)?;
        let event_stream = UnixStream::connect(socket_path)?;
        Ok(Self {
            request_stream,
            event_stream,
            request_decoder: I3MessageDecoder::new(),
            event_decoder: I3MessageDecoder::new(),
        })
    }
}

impl I3Transport for UnixI3Transport {
    fn request(&mut self, kind: I3MessageType, payload: &[u8]) -> Result<Vec<u8>> {
        let frame = encode_message(kind, payload);
        self.request_stream.write_all(&frame)?;
        self.request_stream.flush()?;
        let message = read_message_blocking(&mut self.request_stream, &mut self.request_decoder)?;
        if message.message_type != kind.wire() {
            return Err(WmError::Protocol(format!(
                "unexpected i3-ipc reply type {} for request {}",
                message.message_type,
                kind.wire()
            )));
        }
        Ok(message.payload)
    }

    fn poll_event(&mut self) -> Result<Option<I3Message>> {
        loop {
            if let Some(message) = self.event_decoder.next_message()? {
                return Ok(Some(message));
            }
            let mut chunk = [0u8; 4096];
            match self.event_stream.read(&mut chunk) {
                Ok(0) => return Ok(None),
                Ok(read) => self.event_decoder.feed(&chunk[..read]),
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => return Ok(None),
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err.into()),
            }
        }
    }

    fn subscribe(&mut self, events: &[&str]) -> Result<()> {
        let payload = serde_json::to_vec(events)?;
        let frame = encode_message(I3MessageType::Subscribe, &payload);
        self.event_stream.write_all(&frame)?;
        self.event_stream.flush()?;
        let reply = read_message_blocking(&mut self.event_stream, &mut self.event_decoder)?;
        if reply.message_type != I3MessageType::Subscribe.wire() {
            return Err(WmError::Protocol(
                "unexpected i3-ipc subscribe reply".to_string(),
            ));
        }
        let value: Value = serde_json::from_slice(&reply.payload)?;
        if value.get("success").and_then(Value::as_bool) == Some(true) {
            self.event_stream.set_nonblocking(true)?;
            Ok(())
        } else {
            Err(WmError::CommandFailed(
                "i3-ipc subscribe rejected".to_string(),
            ))
        }
    }
}

/// Sway/i3 provider backed by an injected transport.
pub struct I3Provider {
    transport: Box<dyn I3Transport>,
    state: ProviderSnapshot,
    capabilities: ProviderCapabilities,
    version: Option<I3Version>,
}

impl I3Provider {
    pub fn from_transport(transport: Box<dyn I3Transport>) -> Self {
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
            version: None,
        }
    }

    pub fn new(transport: Box<dyn I3Transport>) -> Self {
        Self::from_transport(transport)
    }

    /// Explicitly connect to the i3/sway socket from `SWAYSOCK`/`I3SOCK`.
    pub fn connect(env: &WmEnvironment) -> Result<Self> {
        let socket = env.i3_socket_path().ok_or_else(|| {
            WmError::Unavailable("SWAYSOCK/I3SOCK is not set".to_string())
        })?;
        let mut transport = UnixI3Transport::connect(&socket)?;
        transport.subscribe(&["workspace", "output", "window", "shutdown"])?;
        Ok(Self::from_transport(Box::new(transport)))
    }

    pub fn state(&self) -> &ProviderSnapshot {
        &self.state
    }

    pub fn version(&self) -> Option<&I3Version> {
        self.version.as_ref()
    }

    pub fn set_state(&mut self, state: ProviderSnapshot) {
        self.state = state;
    }

    fn request_text(&mut self, kind: I3MessageType) -> Result<String> {
        let payload = self.transport.request(kind, &[])?;
        String::from_utf8(payload)
            .map_err(|err| WmError::Protocol(format!("invalid UTF-8 reply: {err}")))
    }
}

impl WmProvider for I3Provider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::I3
    }

    fn capabilities(&self) -> ProviderCapabilities {
        self.capabilities
    }

    fn snapshot(&mut self) -> Result<ProviderSnapshot> {
        let workspaces = self.request_text(I3MessageType::GetWorkspaces)?;
        let outputs = self.request_text(I3MessageType::GetOutputs)?;
        let tree = self.request_text(I3MessageType::GetTree)?;
        let version_text = self.request_text(I3MessageType::GetVersion)?;
        self.version = Some(parse_version(&version_text)?);
        let snapshot = snapshot_from_json(&workspaces, &outputs, &tree)?;
        self.state = snapshot.clone();
        Ok(snapshot)
    }

    fn poll_events(&mut self) -> Result<Vec<ProviderEvent>> {
        let mut events = Vec::new();
        while let Some(message) = self.transport.poll_event()? {
            let event = parse_event(&message)?;
            events.extend(map_i3_event(&mut self.state, &event));
        }
        Ok(events)
    }

    fn dispatch(&mut self, command: &WmCommand) -> Result<()> {
        let commands = encode_commands(&self.state, command)?;
        for command in commands {
            let payload = serde_json::to_vec(&vec![command])?;
            let reply = self.transport.request(I3MessageType::RunCommand, &payload)?;
            let value: Value = serde_json::from_slice(&reply).map_err(|err| {
                WmError::Protocol(format!("invalid RUN_COMMAND reply: {err}"))
            })?;
            let entries = value.as_array().ok_or_else(|| {
                WmError::Protocol("RUN_COMMAND reply is not an array".to_string())
            })?;
            for entry in entries {
                if entry.get("success").and_then(Value::as_bool) != Some(true) {
                    let error = entry
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("command rejected");
                    return Err(WmError::CommandFailed(error.to_string()));
                }
            }
        }
        Ok(())
    }
}
