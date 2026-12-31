// SPDX-License-Identifier: AGPL-3.0-only
//! Window manager provider implementations.

pub mod ext_workspace;
pub mod hyprland;
pub mod i3;
pub mod niri;
pub mod static_provider;

pub use ext_workspace::{
    ExtWorkspaceAdapter, ExtWorkspaceCaps, ExtWorkspaceEvent, ExtWorkspaceFlags,
    ExtWorkspaceGroup, ExtWorkspaceProvider, ExtWorkspaceRecord,
};
pub use hyprland::{
    encode_dispatch_commands, encode_event_line, map_hyprland_event, parse_active_window,
    parse_clients, parse_event_line, parse_monitors, parse_workspaces, snapshot_from_json,
    HyprlandClientRaw, HyprlandEvent, HyprlandMonitor, HyprlandPaths, HyprlandProvider,
    HyprlandTransport, HyprlandWorkspaceRaw, UnixHyprlandTransport,
};
pub use i3::{
    decode_frame, encode_commands as encode_i3_commands, encode_message,
    parse_event as parse_i3_event, parse_outputs, parse_tree, parse_version,
    parse_workspaces as parse_i3_workspaces,
    snapshot_from_json as i3_snapshot_from_json, I3Event, I3EventType, I3Message,
    I3MessageDecoder, I3MessageType, I3Provider, I3Transport, I3Version, I3WorkspaceChange,
    UnixI3Transport,
};
pub use niri::{
    encode_requests as encode_niri_requests, map_niri_event, parse_event as parse_niri_event,
    parse_reply as parse_niri_reply, snapshot_from_state as niri_snapshot_from_state, NiriEvent,
    NiriLogicalOutput, NiriOutput, NiriProvider, NiriReply, NiriRequest, NiriResponse,
    NiriTransport, NiriWindow, NiriWindowLayout, NiriWorkspace, NiriWorkspaceReference,
    UnixNiriTransport,
};
pub use static_provider::StaticProvider;
