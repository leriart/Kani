# Kani architecture

Kani is a pure-Rust desktop runtime for QML shells. The workspace exposes the
Quickshell-compatible CLI, the **Quickshell 0.3.2** QML API and a Wayland-native
multi-window host, without Qt, cxx-qt, QRhi or a Qt bundle.

Compatibility details and current limits are in
[`COMPATIBILITY.md`](COMPATIBILITY.md). Spanish summary:
[`es/ARCHITECTURE.md`](es/ARCHITECTURE.md).

## Workspace layout

The active workspace (`members = ["crates/*"]`) contains only pure-Rust
crates. Nothing in the repository links Qt or includes Qt code.

| Layer | Crates | Responsibility |
| --- | --- | --- |
| QML front end | `qml-syntax`, `qml-runtime` | Parser and AST; dynamic values, object arena, observable properties, reactive bindings, AST loader, imports, `MiniJs` and optional QuickJS (`rquickjs` feature), containers, headless layouts and animation harness |
| QML-to-scene core | `kani-engine` | Enum preprocessing, visual type registration and `QmlDocument`: projects the QML object tree into `kani-render::Scene`; offscreen `HeadlessShell` |
| QtQuick model | `kani-quick` | Pure item tree, anchors, positioners and `QtQuick.Layouts`, text metrics/layout, hit-testing and input handlers, animations, states/transitions and Flickable/ListView helpers |
| Rendering and media | `kani-render`, `kani-canvas`, `kani-media` | `wgpu 27` scene renderer (text via `swash`/`fontdb`, images, shapes, gradients, effects, WGSL shaders, video frames, caches/stats); Canvas 2D recording and `tiny-skia` rasterizer; FFmpeg CLI and in-memory image/GIF/APNG backends behind media traits |
| Shell API and IO | `kani-shell`, `kani-runtime` | Headless Quickshell window/IO/service models and type registry; native `Quickshell` singleton, `Variants`, windows, `Quickshell.Io`, service QML objects and Kabuto window manifest |
| Platform and session | `kani-wayland`, `kani-session`, `kani-host` | Pure Wayland client/state machine and surface pool (layer-shell, xdg-shell, popups, DPR, input masks, outputs); headless per-output window planner, reload/recycling and Kabuto profile; live multi-window host joining session plans, Wayland surfaces and one renderer per window |
| Desktop services | `kani-dbus-services`, `kani-dbus-extra`, `kani-wm`, `kani-system-services` | zbus MPRIS/UPower/notifications; tray/DBusMenu, NetworkManager, BlueZ and clipboard adapters; unified `Quickshell.WindowManager` providers (Hyprland, i3/Sway, Niri, ext-workspace, static); PAM helper protocol, polkit agent, brightness and clipboard bridge |
| Embedding and CLI | `kani-sdk`, `kani` | Library-mode app lifecycle, reload generations, native hooks, IPC, assets and shader hot reload; the `Kani` binary with CLI, instances, logs, IPC client and launch |
| Conformance | `kani-conformance` | QML corpus scanning, API inventory, headless smoke, differential JSON oracle, soak/leak tests, scene manifest model and `/proc` metric comparison |
| Benchmarks | `kani-bench` | Reproducible headless benchmarks: corpus parse, cold/warm AST cache startup, async Loader, wgpu render, cache bounds, footprint (`docs/BENCHMARKS.md`) |

## Data flow

```text
QML sources (.qml / .js / qmldir / .qml.json)
  │
  ▼
qml-syntax ── AST, pragmas, imports, line/column diagnostics
  │
  ▼
qml-runtime ── objects, bindings, JS (MiniJs or optional QuickJS),
  │            Loader/Repeater/Instantiator/ListModel, timers, animations
  ├── kani-runtime ── Quickshell API objects, Variants, Io, service models
  │
  ▼
kani-engine::QmlDocument ── QML tree snapshot -> kani-render::Scene
  │
  ├── kani-quick ── geometry, anchors, layouts, input, animation core
  │
  ▼
kani-render (wgpu 27) ── headless RGBA target or Wayland surface
  ├── kani-media ── frames from FFmpeg CLI / in-memory images
  ├── kani-canvas ── Canvas 2D commands and rasterized images
  │
  ▼
kani-wayland + kani-session + kani-host ── per-output plans, surfaces
  │                                          and render loops
  ▼
Wayland compositor (layer-shell / xdg-shell / popups)
```

The QML runtime is independent of rendering, Wayland and D-Bus. The renderer
is independent of QML and Wayland. Platform code receives resolved
`WindowSpec`/`PopupSpec` values and a `raw-window-handle 0.6` surface handle;
service adapters expose injectable backends and never connect implicitly.

## Lifecycle

`kani-sdk::KaniApp` is the reference lifecycle for embedded shells:

1. `Created`: builder configuration only; no display, bus or file access.
2. `load()` -> `Loaded`: the root QML document is parsed/loaded with
   `kani-engine`, shell and visual types are registered, pragmas are merged
   and diagnostics are collected.
3. `start()` -> `Running`: a `SessionPlan` is applied to the headless session
   (`kani-session`), shell files enter the watcher, native services attach;
   in explicit Wayland mode `kani-host::ShellHost` connects to the compositor.
4. `step(dt_ms)` / `pump()`: timers and animations advance, services tick,
   watchers and shader files are polled, and per-window frames/scenes are
   produced. `run()` drives the same loop until stop/shutdown policy.
5. Reload: a changed shell file starts a new generation
   (`Reloading` -> `Running`). The new document is compiled first; on failure
   the previous generation stays active. Persistent state hooks and native
   service `on_reload` transfer state; window plans are reconciled so
   unchanged windows keep their identity and removed windows are closed.
6. `stop()` / `Drop` -> `Stopped` (or `Failed`): surfaces, services and
   resources are released in order.

The `Kani` binary follows the same parser/runtime pipeline for `check`
and `launch`. Without `WAYLAND_DISPLAY`, or with `KANI_HEADLESS=1`, launch
runs a deterministic headless load and tick smoke. With a display it opens a
layer-shell window through `kani-wayland` and `kani-render`.

## Runtime, rendering and platform model

- **QML execution**: bindings record dependencies and re-evaluate to a fixed
  point with cycle detection; assigning a property breaks its binding.
  `MiniJs` is the deterministic default evaluator; the `quickjs` feature of
  `qml-runtime` enables QuickJS via `rquickjs` for broader ECMAScript support.
- **Scene bridge**: `QmlDocument::sync()` rebuilds a backend-independent scene
  per frame (transforms, opacity, clip, z, shapes, gradients, effects, video
  frames). `kani-render` batches rectangles, shapes and text, caches glyphs,
  images, shaders and offscreen layers under explicit byte/entry budgets, and
  exposes `RenderStats` plus `/proc` RSS.
- **Wayland platform**: `kani-wayland` resolves layer-shell/utility/popup
  specs, namespaces, DPR/fractional scale, input regions, surface pools and a
  configure/ack/close/reload state machine. `kani-session` reconciles desired
  window plans per role/screen, expands `Variants`, handles hotplug, popups,
  fullscreen/Game Mode hiding and click-through rules. `kani-host` owns one
  `wgpu` renderer per mapped window.
- **Services**: pure models and contracts live in `kani-shell`; real
  transports live in `kani-dbus-services`, `kani-dbus-extra`,
  `kani-wm` and `kani-system-services`, with explicit connection points and
  injectable backends for tests. QML-facing service types in `kani-runtime`
  default to safe in-memory/headless behavior.

## Compatibility model

Kani targets three levels, detailed in [`COMPATIBILITY.md`](COMPATIBILITY.md):

- **Level 0**: the Quickshell 0.3.2 QML API, CLI and IPC contracts.
- **Level 1**: QML/JavaScript language and the QtQuick core required by real
  shells (items, layouts, text, input, animations, shapes, effects, Canvas,
  views and video frames).
- **Level 2**: Qt ecosystem modules used by shells (Controls, Dialogs/Platform,
  GraphicalEffects, Multimedia, Kirigami/Plasma) implemented for the documented
  adapter subset; WebEngine, native platform UI and full Qt pipelines are out
  of scope.

## Build, tests and isolation

```sh
cargo build --release -p kani
cargo test --workspace
sh scripts/test.sh
sh scripts/bundle.sh dist
sh scripts/check-no-qt.sh [BINARY]
```

- Tests are headless and isolated: no display, audio, compositor, real session
  bus or writes outside temporary directories. GPU tests skip cleanly when no
  adapter is available.
- `scripts/test.sh` runs the workspace tests, the no-Qt manifest/lock/binary
  check and isolated pure-QML smoke fixtures (exit 77 means a tool is missing).
- `scripts/check-no-qt.sh` verifies active manifests, `Cargo.lock` and the
  built binary carry no `cxx*`, old Qt crates, `libQt6*` or `libQRhi`.
- `scripts/bundle.sh` produces a reproducible `dist/kani-<version>-x86_64`
  directory and tarball with `bin/Kani`, licenses, `NOTICE`, assets and SHA-256
  checksums; system libraries (glibc, Mesa, Wayland, D-Bus, fonts) remain
  system-provided.
