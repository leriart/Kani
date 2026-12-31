# kani-wayland

Pure-Rust Wayland client and windowing state model for the future Rust Kani
engine. It has **no Qt, no cxx-qt, no QRhi, no wgpu and no QML** dependencies.
The only Wayland crates it uses are `wayland-client`, `wayland-protocols`,
`wayland-protocols-wlr` and `raw-window-handle` 0.6.

The crate is split in two layers:

1. **Pure model** (`spec`, `scale`, `input`, `pool`, `state`, `event_loop`):
   deterministic, socket-free logic that can be driven headlessly with an
   injected event queue. Every test in the crate uses this layer.
2. **Real client** (`client`, `handle`): a `wayland-client` backend that
   translates protocol events into `CompositorEvent`s, feeds the same state
   machine and executes the emitted `Action`s against `wl_*` proxies.
   Connecting to the live session only happens through the explicit
   `WaylandClient::connect()` call; tests never call it.

## Public API summary

### Window configuration (`spec.rs`)

```rust
pub enum Layer { Background, Bottom, Top, Overlay }
pub struct Anchors(/* u8 bitflags: TOP, BOTTOM, LEFT, RIGHT, ALL */);
pub struct Margins { pub top: i32, pub right: i32, pub bottom: i32, pub left: i32 }
pub enum KeyboardInteractivity { None, Exclusive, OnDemand }

pub struct WindowSpec {
    pub layer: Layer,
    pub namespace: String,        // "panel", "dock", "wallpaper", "utility", "popup", ...
    pub anchors: Anchors,
    pub size: Option<(u32, u32)>,
    pub margins: Margins,
    pub exclusive_zone: Option<i32>,
    pub keyboard_interactivity: KeyboardInteractivity,
    pub output: Option<String>,   // wl_output v4 connector name, e.g. "DP-1"
    pub scale: f32,
}
```

- `WindowSpec::resolve()` validates anchors/size (`0` in an axis requires
  opposite anchors), exclusive-zone values (`>= -1`, positive zones collapse
  to `0` on corners/parallel/opposite anchors per protocol rules), margins
  (un-anchored edges zeroed) and scale (`finite && > 0`), producing a
  wire-ready `ResolvedSpec`.
- `NamespaceClass` maps KWin-style namespaces (`panel`/`bar`, `dock`/`taskbar`,
  `wallpaper`/`background`, `visualizer`, `corner`/`corners`, `notch`,
  `notification`/`osd`, `utility`/`dialog`, `popup`/`menu`/`tooltip`) to
  default layer, anchors, keyboard interactivity, exclusive-zone policy,
  click-through policy and protocol family (`SurfaceKind::Layer`, `Utility`,
  `Popup`). Wallpaper/visualizer/corner classes are click-through by default.

### Scale / DPR (`scale.rs`)

`ScaleState` combines the requested base scale, the output integer scale and
the compositor fractional preferred scale (`wp_fractional_scale_v1`, in
1/120 units) into effective scale, integer `wl_surface.set_buffer_scale`,
physical buffer size and `wp_viewport.set_destination` (when fractional or
non-integer scale needs a viewport). `configured_size` / `xdg_configured_size`
resolve configure sizes with requested-size fallback.

### Input regions / masks (`input.rs`)

`InputRegion::{Full, Empty, Rects(Vec<Rect>)}` models `wl_surface` input
regions. `InputRegion::rounded_rect(width, height, radius)` produces a
horizontal-strip mask that excludes transparent rounded corners;
`InputRegion::for_namespace()` yields an empty (click-through) region for
wallpapers and `Full` for panels/docks.

### Surface pool (`pool.rs`)

`SurfacePool` recycles idle `SurfaceId` slots keyed by
`(SurfaceKind, namespace, layer)`, bumping the generation on reuse and
bounded by `max_free`. `rekey()` supports in-place reloads that change
namespace/layer.

### Pure state machine (`state.rs`, `event_loop.rs`)

`CompositorState` consumes `CompositorEvent`s and emits `Action`s:

- layer-shell configure → `AckConfigure`, `UpdateScale`, `AttachBuffer`,
  `CommitSurface`, `RequestFrame`;
- xdg-toplevel configure sequence → `AckXdgConfigure` after
  `xdg_surface.configure` serial;
- close/reload: in-place double-buffered updates via `ApplySpec` or
  destroy/recreate on role/output changes; compositor `closed` auto-recreates
  when `StateConfig::recreate_on_close` is set (default `true`);
- multi-output registry, `wl_output` name/scale/mode events, late output-name
  binding, scale propagation to bound surfaces and relocation on output
  removal;
- fractional-scale preferred updates;
- keyboard/pointer focus, key events, Escape dismissing a focused popup,
  popup configure/grab/done lifecycle and child cleanup on parent close;
- globals tracking for capability inspection.

`EventLoop` wraps the state machine with a `VecDeque<CompositorEvent>` queue
(`push_event`, `step`, `process_pending`) and never opens a socket. Both expose
`request_frame(surface)` for explicit frame-callback scheduling and
`discard_surface(id)` for dropping closed/destroyed pool slots; `WaylandClient`
exposes the same helpers after applying actions.

### Real client (`client.rs`, `handle.rs`)

`WaylandClient::connect()` performs the `wl_registry` roundtrip and binds:

- `wl_compositor` (v4 max), `wl_shm`, `wl_output` (v4 max), `wl_seat` (v4 max);
- optional `xdg_wm_base`, `zwlr_layer_shell_v1` (v4 max),
  `wp_fractional_scale_manager_v1`, `wp_viewporter`.

It creates layer-shell surfaces with the resolved `WindowSpec`, xdg-toplevel
utility windows with initial configure/ack handling, and xdg popups attached
to layer-shell or xdg parents (positioner, ack, commit, grab, popup_done).
A minimal ARGB8888 `memfd`-backed `wl_shm` buffer is allocated as a fallback
so surfaces can map/configure without a renderer; buffers are attached on
configure and on scale changes. `Action::FrameReady` notifications are exposed
through `WaylandClient::take_frame_ready()`.

`SurfaceHandle` implements `raw_window_handle::HasWindowHandle` and
`HasDisplayHandle` 0.6, exposing the live `wl_surface*`/`wl_display*` pointers
as `RawWindowHandle::Wayland`/`RawDisplayHandle::Wayland` for `wgpu::Surface`
creation by `kani-render`. The libwayland system backend is loaded dynamically
(`dlopen`), so headless builds/tests do not require `pkg-config` or link
libwayland-client; the library is only loaded when `connect()` is called.

## Example (headless)

```rust
use kani_wayland::{Anchors, CompositorEvent, EventLoop, WindowSpec};

let mut loop_ = EventLoop::new();
let spec = WindowSpec::for_namespace("panel")
    .with_anchors(Anchors::TOP | Anchors::LEFT | Anchors::RIGHT)
    .with_size(1920, 32)
    .with_exclusive_zone(32);
let panel = loop_.create_surface(spec).unwrap();
let _ = loop_.take_actions();

loop_.push_event(CompositorEvent::LayerConfigure {
    surface: panel,
    serial: 1,
    width: 1920,
    height: 32,
});
let actions = loop_.process_pending();
assert!(actions.iter().any(|a| matches!(
    a,
    kani_wayland::Action::AckConfigure { serial: 1, .. }
)));
```

## Tests

```sh
cargo test -p kani-wayland
```

All tests are headless and never read `WAYLAND_DISPLAY`, connect to a
compositor, touch audio or modify the user's session. They cover spec
validation, anchors/margins/exclusive-zone normalization, namespace/layer
rules, scale/fractional DPR, input masks, surface pool recycling, the
configure/ack/close/reload state machine, multi-output binding/hotplug,
keyboard/popup focus, and the raw-window-handle conversion helpers.

## Known limitations

- Input is raw evdev keycodes; no xkbcommon keymap translation, text input,
  or touch handling yet.
- `wl_surface.preferred_buffer_scale` is not consumed; integer scale comes
  from `wl_output.scale` and fractional scale from
  `wp_fractional_scale_v1` (requires `wp_viewporter` for the logical
  destination).
- Output connector names require `wl_output` v4 (`name` event); no
  `xdg-output` fallback.
- Popup positioning uses a fixed bottom-left anchor/bottom-right gravity
  with slide/flip constraints; no reposition tokens or reactive repositioning.
- The shm fallback buffer is a transparent placeholder; real rendered buffers
  are expected to be attached by `kani-render` through the exposed surface
  handle/scale metadata.
- Dynamic `wl_registry` global additions bind new `wl_output`/`wl_seat`
  instances, but core singletons discovered after startup are not rebound.
- `reload_surface()` with a different output or protocol role recreates the
  surface (layer-shell cannot migrate an existing surface between outputs);
  in-place reload only updates double-buffered properties.
- No live compositor integration tests are run in this crate by design.
