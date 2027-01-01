# Changelog

## v0.1.1 — Quickshell 0.3.2 semantic completion pass

- **Live input and interaction**: Wayland pointer/touch/wheel/keyboard and X11
  input now route through host hit-testing (z-order, clipping, transforms,
  visibility/enabled) into QML `MouseArea`, pointer handlers, `Shortcut`,
  focus/`TextInput`, `Flickable`/views and QtQuick Controls.
- **Live services and auth**: production `Kani` auto-detects session/system
  D-Bus and Greetd, runs split session/system workers with signal
  subscriptions plus bounded fallback polling, notification daemon, live PAM
  helper and polkit agent; `RuntimeConfig::isolated()` stays offline.
- **Live Wayland and WM**: bound `wl_data_device`/primary/DnD,
  `zwp_text_input_v3`, session-lock, screencopy/ext-image-copy, idle
  inhibit/notify, shortcut inhibit, background-effect and ext-workspace with
  runtime action/event hooks and reload cleanup. QML `Hyprland`/`I3` use live
  Unix-socket workers and `WindowManager`/`ToplevelManager` are updated live.
  Live X11 adds RandR 1.2–1.4 and XInput2 with EWMH/core events.
- **Reload lifecycle**: `Quickshell.reload()`/`watchFiles` drive transactional
  host/SDK reloads with `reloadCompleted`/`reloadFailed`, preserved
  IPC/services/state, and header-less initial loads keep protocol actions.
- **IO/CLI**: real `Socket`/`SocketServer`/`DataStream`/parsers over
  Process/Socket bytes, automatic `Kani ipc listen` re-subscribe across reload
  generations, per-frame JSONL `Kani frames start FILE`, and a deterministic
  `memory reclaim` pass.
- **Rendering and audio**: visual Widgets/Controls/ListView/GridView/Flickable
  mapping with culling and input scrolling; `ShaderEffectSource` captures and
  shader texture bindings, tight `MultiEffect` layers/padding, advanced
  graphical effects, software PCM audio in `kani-media`; SVG gradients/
  transforms/CSS/clip/text; bidi brackets/isolates, rich inline CSS, dirty-rect
  glyph atlas uploads and FontLoader→renderer propagation.
- **JS/Canvas**: Canvas true clipping, partial `clearRect`, composite modes and
  gradients/patterns verified; MiniJs adds generators, synchronous async/await
  Promises, tagged templates, regex backreferences/groups/lookarounds, local
  TZ-aware Date, ordered Map/Set and enforced freeze/seal; `Proxy`/`Symbol`/
  dynamic import return explicit unsupported errors.
- **Conformance**: schema v2 self-contained API matrix (30 modules, 157 types,
  672 properties, 554 signals, 304 methods, 35 enums, 224 values, QML/qmldir
  exports incl. `ClippingWrapperRectangleInternal`), generator tool and
  runtime contract validation of types/readonly/list/params/enums/prototypes.

## Pre-release history — 0.2.0 completion pass

- **Quickshell 0.3.2 parity**: checked-in API matrix now covers 145/145 types
  and 1373/1373 members; `ShellRoot`/`ShellScreen`/models, windows, `QsMenu`/
  `DesktopEntries`, Clipboard/Greetd, Widgets, Hyprland/I3/WindowManager and
  X11 core client implemented with headless tests.
- **QML/JS and QtQuick core**: MiniJs expanded (templates, destructuring, classes,
  exceptions, regex, builtins) with start-up performance restored (full Kabuto
  cold load ~418 ms release); models/views, states/transitions, TextInput/Keys,
  complex text/bidi/rich/emoji, real Canvas 2D, shapes/SVG, MultiEffect masks,
  WGSL/GLSL fallback, and graphics/media pipeline (persistent FFmpeg decoder,
  play/pause/seek/loop, YUV→RGBA, AnimatedImage) implemented.
- **Platform/services/IO**: XKB/pointer/touch/IME/clipboard Wayland models,
  popup positioner/outputs/DPR/session protocol models, X11 wire client,
  real Unix-socket `IpcHandler`/`Kani ipc`, background `FileView` watches,
  async `Process` streaming, PipeWire/MPRIS/UPower/NetworkManager/BlueZ/
  notifications/tray/QsMenu/greetd/clipboard service bridges, and shell-facing
  Qt adapters (Controls/Dialogs/GraphicalEffects/Multimedia/Kirigami/Plasma).
- **Hardening/perf**: parser/cache fuzz, transactional reload and leak fixes,
  multi-monitor/DPI/locale tests, full-stack soak, shared GPU layer pool,
  batched renderer arena and bounded caches with zero-growth soak.

## Pre-release history — Pure-Rust engine rewrite

Kani is now a pure-Rust desktop runtime for QML shells implementing the
Quickshell 0.3.2 API, CLI and IPC contract without Qt, cxx-qt, QRhi or a Qt
bundle.

### Runtime and QML

- `qml-syntax`: pure-Rust QML parser, versioned binary AST codec.
- `qml-runtime`: object arena, reactive bindings, MiniJs plus optional QuickJS
  (`rquickjs`), imports/`qmldir`/scripts/singletons, containers, layouts,
  animations, persistent AST disk cache (`KQMC`, content-hash keyed, atomic,
  bounded, corrupt-entry recovery), time-sliced async `Loader`/`LazyLoader`,
  leak-safe lifecycle and native hooks.
- `kani-runtime`: native `Quickshell` singleton, `Variants`, `PanelWindow`/
  `FloatingWindow`/`PopupWindow`, `Region`, `Quickshell.Io` and service QML
  types, typed leak-safe `IpcRegistry`.
- `FileView` preloads by default, exposes its child `JsonAdapter` before
  emitting `loaded`, and honors explicit `text()`/`data()`/`reload()` reads even
  with `blockAllReads`; live `Process` spawning is available through
  `RuntimeConfig::with_real_processes` while tests stay deterministic dry-run.
- `kani-quick`: item tree, anchors, layouts, text measurement, input handlers,
  animations, states/transitions and view calculators.

### Rendering and media

- `kani-render`: wgpu 27 scene renderer with text, images, shapes/gradients,
  `MultiEffect` blur/shadow, WGSL shaders, RGBA video, bounded LRU caches,
  glyph atlas budgets/reclaim, shader hot reload and shared multi-window GPU
  state (`GpuShared`) for device, pipelines and fonts.
- `kani-canvas`: Canvas 2D recording and tiny-skia rasterizer.
- `kani-media`: FFmpeg CLI + pure-Rust image/GIF/APNG backends and media hub.
- `kani-engine`: QML scene bridge, enum preprocessing, per-window scenes and
  live window geometry sync; qml-runtime adds full anchor lines, positioners,
  text implicit sizing, synchronous JS property handlers during handlers,
  regex/parse caches and dirty-frame tracking.

### Platform and services

- `kani-wayland`: pure Wayland client and state machine (layer-shell,
  xdg-shell/popups, DPR/fractional scale, outputs, masks, popups, pool),
  explicit xdg utility role for floating windows and GPU-renderer surface
  mode without app-side shm fallback commits.
- `kani-session` and `kani-host`: multi-window session planner, Kabuto profile
  and headless/live host with safe GPU renderer teardown and fractional-scale
  viewport validation.
- `kani-shell`, `kani-dbus-services`, `kani-dbus-extra`: models and real zbus
  adapters for MPRIS, UPower/PowerProfiles, notifications, tray/DBusMenu,
  NetworkManager and BlueZ; pure Quickshell.Io primitives.
- `kani-wm`: unified `Quickshell.WindowManager` providers for Hyprland,
  Sway/i3, Niri and ext-workspace.
- `kani-system-services`: safe subprocess PAM protocol, polkit agent flow,
  sysfs/DDC brightness and clipboard bridge.

### CLI, SDK and tooling

- `kani`: pure-Rust Quickshell-compatible `Kani` binary with headless and live multi-window
  launch, multi-screen session reporting, persistent QML cache and no Qt
  linkage.
- `kani-sdk`: library-mode `KaniApp` lifecycle, reload generations, native
  hooks, IPC, assets and shader hot reload.
- `kani-conformance`: corpus/inventory, headless smoke, soak/leak checks,
  audit and `/proc` comparison.
- `kani-bench`: reproducible headless benchmark harness, exact float JSON
  round-trips and `docs/BENCHMARKS.md` including the isolated live Kabuto Shell
  comparison against original Quickshell.
- `scripts/install.sh`: curl-friendly installer/uninstaller with checksum
  verification and CLI management (`Kani doctor`, `Kani paths`, `Kani self`,
  `Kani uninstall`) besides existing shell/IPC/log commands.
- Documentation rewritten: English primary, Spanish secondary; single
  AGPL-3.0-only license with third-party notices in `NOTICE`.

## v0.1.29 — Previous Qt-based Kani line

Historical release of the Qt 6 / QRhi Kani runtime, superseded by the
pure-Rust engine rewrite.
