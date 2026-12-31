# kani-session

Headless Wayland session planner and multi-window manager for the pure-Rust
Kani engine. It depends only on `kani-wayland` and `kani-shell`: **no Qt, cxx,
QRhi, wgpu, QML runtime or live Wayland connection** is involved in the crate
or its tests.

## Modules

| Module | Contents |
| --- | --- |
| `model` | `WindowRole` (Bar, Dock, Wallpaper, Visualizer, ScreenCorner, Notch, Popup, Utility, Floating), `WindowConfig`, `WindowKey`, `ScreenInfo`, `VariantTemplate`, `SessionPlan`, mask/click-through rules |
| `convert` | conversions from `kani_shell::window::{PanelWindow, FloatingWindow, PopupWindow}` / plain specs to `kani_wayland::{WindowSpec, PopupSpec}` and session configs |
| `kabuto` | `KabutoConfig` + `kabuto_plan(screens, config)` minimal Kabuto profile |
| `backend` | `WindowBackend` trait implemented for `kani_wayland::EventLoop` (headless) and `kani_wayland::WaylandClient` (live) |
| `session` | `Session<B>`: plan reconciliation, reload/recycling, popups, fullscreen/Game Mode, hotplug/move, frame callbacks, shutdown/flush, `SessionDaemon` query trait |
| `adapter` | `WaylandAdapter` / `connect_wayland_session()` explicit live-client adapter; only `WaylandAdapter::connect()` opens the Wayland socket |

## Window model

- **Roles and namespaces**: Bar→`panel`, Dock→`dock`, Wallpaper→`wallpaper`,
  Visualizer→`visualizer` (embedded in the wallpaper by default), ScreenCorner→
  `corner`, Notch→`notch`, Popup→`popup`, Utility/Floating→`utility`.
- **Layer-shell properties**: layer (0..3 aligned with `kani-shell` and
  `kani-wayland`), anchors, margins, size, exclusive zone (values below `-1`
  such as Kabuto's `-2` are clamped to `-1` on conversion), keyboard
  interactivity and output connector name.
- **DPR/scale**: `WindowConfig.scale` overrides the screen scale; otherwise the
  screen DPR (`1.0`, `1.5`, ...) flows into `WindowSpec.scale` and the
  `kani-wayland` scale/fractional path.
- **Masks / click-through (KWin rules)**:
  - explicit `InputRegion` mask always wins; empty/zero-sized rects are
    click-through;
  - wallpaper, visualizer and screen-corner roles are click-through by default;
  - panels/docks/notches/utility windows accept input even on the Overlay layer;
  - popups always accept pointer input (menu/grab chain);
  - `layer_above_fullscreen(Overlay) == true`, and `is_shell_chrome_namespace()`
    classifies panel/dock/utility/corner/notch for KWin-like Overview/scope rules.

## Session planner / manager

`Session` keeps logical windows keyed by `(role, screen, instance)`:

- `add_window` / `add_spec` / `update_window` / `update_spec` / `remove_window`;
- `apply_plan(&SessionPlan)` reconciles desired windows against the current
  set: unchanged windows are a no-op, changed windows reload in place (or
  close+recreate on xdg↔layer/output changes), removed windows are closed;
- `VariantTemplate` + `expand_variant_plan` expand `kani_shell::Variants`
  presets per screen using the screen's available width;
- `set_screen_scale`, `update_screen`, `add_screen`, `move_window`,
  `remove_screen` (`RemoveWindows` / `MoveTo`) cover multi-monitor hotplug,
  scale changes and window moves; colliding role instances on `MoveTo` keep
  the destination window and close the duplicate;
- `open_popup` / `open_popup_window` / `close_popup` /
  `close_popups_for_parent` manage xdg popups with parent lifecycle: parent
  hiding/removal/closing destroys attached popups first; Escape (evdev key 1)
  and `popup_done` close them through the state machine;
- `set_fullscreen(output, bool)` / `set_game_mode(bool)` /
  `update_presentation` gate windows: wallpaper/visualizer pause (surface
  stays mapped) under fullscreen or Game Mode; shell chrome and utilities hide
  and unmap under Game Mode; `hide_on_fullscreen` is configurable per window;
  `visible: false` unmaps unless `keep_mapped_when_hidden` is set (hot-edge
  panels);
- `inject_event`, `drain_actions`, `request_frame`, `flush`, `shutdown` and
  `SessionDaemon` give frontends surface ids, frame counts and popup counts
  without pulling in a renderer.

## Kabuto minimal profile

`kabuto_plan(screens, &KabutoConfig::default())` builds, per screen:

- bar: top-anchored `panel` layer surface (Top), exclusive zone = height;
- dock: bottom-anchored `dock` layer surface (Overlay by default,
  configurable Top), exclusive zone = height;
- wallpaper: full-output `wallpaper` surface on Background (configurable
  Bottom), exclusive zone `-1`, click-through mask;
- visualizer: embedded in the wallpaper by default; a separate Bottom-layer
  click-through surface when `visualizer_embedded == false`;
- corners: two Overlay click-through strips (`corner-top`, `corner-bottom`) in
  namespace `corner`;
- notch: top Overlay surface with namespace `notch` and a centered hit mask so
  the rest of the bar area is click-through.

Screen scales are applied per output (`1.0`, `1.5`, ...), and plans can be
re-applied after hotplug/add/remove or reload cycles without leaking surface
slots.

## Live client adapter

```rust
use kani_session::WaylandAdapter;

let mut session = WaylandAdapter::connect()?; // explicit: touches live WAYLAND_DISPLAY
session.add_screen(kani_session::ScreenInfo::new("DP-1", 1920, 1080, 1.0));
session.apply_plan(&plan)?;
session.flush()?;
```

`WaylandAdapter` implements `WindowBackend` for `WaylandClient`; every planned
action (create/reload/close/input region/popup/frame request/flush) is applied
through the explicit adapter API. Tests never construct or connect it.

## Tests

```sh
cargo test -p kani-session
```

All tests are headless and use `Session<EventLoop>` or a counting mock backend:
Kabuto plan mapping for one and two monitors with scales 1.0/1.5, `Variants`
expansion, reload cycles/slot recycling, popups and parent close, fullscreen
pause / Game Mode hide / hidden unmap, multi-monitor hotplug/move/remove, frame
callback scheduling and graceful close/flush. Conversions and click-through
rules are unit-tested; the live adapter is compile-checked without connecting.

## Known limitations

- The live adapter is compile-checked only; no live compositor tests are run
  by design.
- `PopupRequest`/`kani_shell::PopupSpec` gravity is approximated into the
  platform `PopupSpec.position` offset because `kani-wayland`'s positioner
  uses a fixed anchor/gravity pair; anchor width/height and focusable/visible
  are retained in the session record.
- `ScreenInfo` logical size is not inferred from `wl_output` mode/transform;
  frontends feed it explicitly. Output scale hotplug is driven by the session
  API and/or `kani-wayland` `OutputScale`/fractional events.
- `MoveTo` deduplicates colliding per-screen shell roles; use `move_window`
  for non-colliding windows.
- No input/keymap translation or wgpu surface work is done here; the frontend
  consumes `WindowRecord.surface` / `SessionDaemon` and frame actions.
