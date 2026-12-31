# kani-wm

Unified `Quickshell.WindowManager`-compatible backend abstraction for the
pure-Rust Kani engine. It models windowsets (workspaces/tags), windowset
projections, per-screen projections, toplevel windows, focus state and generic
workspace layout projections, and combines multiple compositor backends through
injectable providers.

The crate depends only on `std`, `serde` and `serde_json`. It has **no Qt,
cxx, QML, wgpu or live Wayland dependency** and its tests run headless without
display, audio, compositor, session bus or sockets.

## Modules

| Module | Contents |
| --- | --- |
| `model` | `Screen`, `Windowset`/`Workspace`, `WindowsetProjection`/`Workgroup`, `ScreenProjection`, `Toplevel`, `FocusState`, `WorkspaceLayout`/`LayoutAxis`/`WorkspaceLayoutCell`, `WmState`, `Degradation` |
| `diff` | `ChangeSet`, field-level diffs (`WindowsetField`, `ProjectionField`, `ToplevelField`), `diff_states()` |
| `provider` | `WmProvider` trait, `ProviderKind`, `ProviderCapabilities`, `ProviderSnapshot`, `ProviderEvent`, `WmCommand` |
| `service` | `WindowManagerService`, listener notifications (`ServiceEvent`), projection normalization, command validation, degradation handling |
| `registry` | `WmEnvironment` detection (env + injectable path probe), `ProviderRegistry` router with injectable factories |
| `providers::hyprland` | Hyprland `j/` JSON parsing, socket2 event parsing/encoding/mapping, request-socket dispatch encoding, explicit `connect()` |
| `providers::i3` | Sway/i3 `i3-ipc` binary framing codec, JSON workspace/output/tree/version parsers, event parsing/mapping, command encoding, explicit `connect()` |
| `providers::niri` | niri newline JSON request/reply/event codecs, output/workspace/window mapping, action encoding, explicit `connect()` |
| `providers::ext_workspace` | Pure `ext-workspace-v1` adapter with batched `done` commits and a provider that queues commands for Wayland protocol glue |
| `providers::static_provider` | Deterministic in-memory `StaticProvider` for tests and embedders |

## Quickshell model

The pure models mirror the public properties of `Quickshell.WindowManager`
0.3.2:

* `Windowset` (`Workspace` alias): `id`, `name`, `coordinates`, `active`,
  `projection`, `should_display`, `urgent`, `can_activate`, `can_deactivate`,
  `can_remove`, `can_set_projection`.
* `WindowsetProjection` (`Workgroup` alias): `screens`, `windowsets`.
* `ScreenProjection`: `screen`, `windowsets` — aggregates every windowset on
  all provider projections that cover a screen (the same semantics as
  Quickshell's `WindowManager.screenProjection()`).
* `WindowManagerService` methods: `activate`, `deactivate`, `remove`,
  `set_projection`, `set_projection_for_screen`, `create_workspace`,
  `rename_workspace`, plus raw `dispatch_command`.

Normalization is deterministic:

1. Screens are sorted by connector name.
2. Windowsets are sorted by `(coordinates, id)`.
3. Projections are sorted by id; their `windowsets` list is recomputed from
   the windowsets that reference them. A workspace referencing an unknown
   projection gets an implicit projection so unresolved ids never leak to QML.
4. `screen_projections` is derived for every screen.
5. Toplevels are sorted by id; a missing `screen` is inferred from the
   workspace's projection.
6. `layouts` contains both horizontal and vertical generic grid projections
   (`WorkspaceLayout::project`), with row/column counts and normalized cells
   derived from each windowset's `coordinates`.
7. `focused_screen` is derived from `focused_workspace` when the provider does
   not report it explicitly.

## Providers and routing

`WmProvider` is the backend boundary:

```rust
pub trait WmProvider {
    fn kind(&self) -> ProviderKind;
    fn capabilities(&self) -> ProviderCapabilities;
    fn snapshot(&mut self) -> Result<ProviderSnapshot>;
    fn poll_events(&mut self) -> Result<Vec<ProviderEvent>>;
    fn dispatch(&mut self, command: &WmCommand) -> Result<()>;
}
```

`WindowManagerService` consumes snapshots and normalized events, recomputes the
unified model, diffs it and notifies subscribers (`ServiceEvent::ProviderChanged`,
`ServiceEvent::StateChanged`, `ServiceEvent::Error`). `pump()` drains provider
events and emits one combined diff per batch; `ProviderEvent::ResyncRequired`
fetches a fresh snapshot. With no provider the state carries a
`DegradationCode::NoProvider` degradation; initial snapshot or poll/refresh
failures produce `ProviderUnavailable`/`ProtocolError` degradations that clear
on the next successful query.

`ProviderRegistry` selects a provider via `WmEnvironment`:

* Hyprland: `HYPRLAND_INSTANCE_SIGNATURE` + `XDG_RUNTIME_DIR` (or `/tmp/hypr`)
  with request/event sockets present under `hypr/<sig>/`.
* niri: `NIRI_SOCKET` exists.
* Sway/i3: `SWAYSOCK` (preferred) or `I3SOCK` exists.
* ext-workspace: `ext_workspace` flag (set by the Wayland registry glue, or
  `KANI_WM_EXT_WORKSPACE=1`).
* `KANI_WM_PROVIDER=hyprland|i3|niri|ext-workspace|static` forces a kind and
  `none` disables detection.

Detection uses an injectable path probe (`detect_with_probe`,
`route_with_probe`, `service_with_probe`) so tests never inspect or touch live
sockets. Providers never connect from a constructor: live entry points are the
explicit `HyprlandProvider::connect`, `I3Provider::connect` and
`NiriProvider::connect`; injected transports
(`HyprlandProvider::from_transport`, `I3Provider::from_transport`,
`NiriProvider::from_transport`) allow pure tests. `ProviderRegistry::with_defaults()`
registers the live providers but only connects when `route()` selects one.

### Hyprland

* Snapshots query `j/monitors`, `j/workspaces`, `j/clients`, `j/activewindow`
  over the request socket and map monitors to screens/projections
  (`monitor:<name>`), workspaces to windowsets (id = workspace name, special
  workspaces marked `should_display = false`) and clients to toplevels.
* Event lines are parsed/encoded for `workspace(v2)`, `focusedmon`,
  `activewindow(v2)`, `monitoradded(v2)`, `monitorremoved(v2)`,
  `createworkspace(v2)`, `destroyworkspace(v2)`, `movewindow(v2)`,
  `openwindow`, `closewindow`, `renameworkspace`, `activespecial`, `urgent`,
  `fullscreen`, `windowtitle(v2)` and `changefloatingmode`; unknown events are
  preserved as `Unknown`. Pure mapping applies deltas to a cached snapshot and
  emits `ResyncRequired` for monitor/workspace creation or stale references.
* Commands map to `dispatch workspace`, `dispatch moveworkspace`,
  `dispatch renameworkspace`. Deactivate/remove are unsupported by Hyprland.

### Sway/i3

* `i3-ipc` framing uses the 6-byte `i3-ipc` magic, native-endian length and
  type; `I3MessageDecoder` supports arbitrary fragmentation and coalescing.
* Snapshot parsing covers `GET_WORKSPACES`, `GET_OUTPUTS`, `GET_TREE` and
  `GET_VERSION`. Tree walking maps nested containers, floating containers,
  Wayland app ids and X11 `window_properties` to toplevels; projections are
  `output:<name>` groups.
* Events cover workspace/output/window/mode/barconfig/binding/shutdown/tick;
  workspace focus/init/urgent/rename/empty are mapped to provider events while
  output/window/shutdown request a resync.
* Commands map to `workspace`, `move workspace to output`,
  `rename workspace` (quoted when needed). Deactivate/remove are unsupported.

### niri

* Newline-delimited JSON: requests (`Workspaces`, `Windows`, `Outputs`,
  `Version`, `EventStream`, actions), replies (`{"Ok":...}`/`{"Err":...}`) and
  events (`WorkspacesChanged`, `WorkspaceActivated`,
  `WorkspaceUrgencyChanged`, `WorkspaceActiveWindowChanged`,
  `WindowsChanged`, `WindowOpenedOrChanged`, `WindowClosed`,
  `WindowFocusChanged`, `WindowUrgencyChanged`, `WindowLayoutsChanged`).
* Actions encode `FocusWorkspace`, `SetWorkspaceName` and
  `MoveWorkspaceToMonitor` with `Id`/`Index`/`Name` references. Create,
  deactivate and remove are unsupported by niri's IPC.

### ext-workspace adapter

`ExtWorkspaceAdapter` mirrors the protocol's handle events
(workspace/group creation, id/name/coordinates/state/capabilities, outputs,
membership, removal, `done`, `finished`) and defers committed changes until
`ext_workspace_manager_v1.done`, matching Quickshell's group/workspace commit
behaviour. `ExtWorkspaceProvider` emits a snapshot on each `done` commit and
queues validated `WmCommand`s in `take_commands()` for the Wayland glue to
translate into `ext_workspace_handle_v1`/group requests. Rename is not part of
the protocol, so it is unsupported; toplevels are not exposed.

For session integration, `Screen::from_session_fields(name, width, height,
scale, primary)` maps the scalar fields of `kani_session::ScreenInfo` without
adding a dependency on `kani-session`; `ExtWorkspaceProvider::sync_screens()`
replaces the output list and queues a snapshot update.

## Limitations / future work

* No live Wayland connection is implemented inside this crate. `kani-wayland`
  (future integration) must own the `ext_workspace_manager_v1` global,
  forward protocol events into `ExtWorkspaceAdapter` and drain
  `ExtWorkspaceProvider::take_commands()`; the adapter itself is complete and
  tested headlessly.
* `connect()` entry points open real Unix sockets and are not exercised by the
  headless test suite (only mock transports are used).
* Provider coverage is intentionally asymmetric where the underlying IPC cannot
  express an operation (for example Hyprland/i3/niri have no workspace removal
  or explicit deactivate; niri has no create; ext-workspace has no rename).
* niri fullscreen state is not exposed by the IPC window model and therefore
  stays `false`; Hyprland `primary` is not reported by the JSON so screens are
  marked non-primary.
* Workspace/toplevel-id conventions differ per provider (Hyprland uses
  workspace names, i3/Sway and niri use their numeric workspace ids), which is
  reflected in `Windowset.id` and documented above.

## Tests

```sh
cargo test -p kani-wm
```

The suite has no display/audio/compositor/session-bus requirements and no live
socket connections: it covers layout projection math, state normalization,
diffs, listener notifications, command validation, provider registry
detection/routing, Hyprland JSON/event parsing and mock transport,
i3-ipc framing/parsing/mock transport, niri JSON codecs/events/mock transport
and the ext-workspace adapter.

## License

AGPL-3.0-only.
