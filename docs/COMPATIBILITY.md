# Compatibility

Kani implements the **Quickshell 0.3.2** shell API and the **QML/QtQuick core**
that real Quickshell shells rely on. The reference client is Kabuto Shell.
Compatibility is defined in three levels:

| Level | Scope | Commitment |
| --- | --- | --- |
| **0** | Quickshell 0.3.2 QML API, types, attached objects, CLI and IPC contracts | Required |
| **1** | QML/JavaScript language and QtQuick core used by standard shells | Required |
| **2** | Qt ecosystem modules used by shells (Controls, Dialogs, GraphicalEffects, Multimedia, Kirigami/Plasma) | Adapters for the documented subset; full Qt/WebEngine out of scope |

The core is headless-testable and pure Rust. The checked-in API matrix
(`crates/kani-conformance/tests/fixtures/quickshell-0.3.2-api.json`, schema v2)
is self-contained and generated from the Quickshell 0.3.2 `.qmltypes` plus
`qmldir`-exported QML files by
`crates/kani-conformance/tools/generate_quickshell_api.py`. It covers **30
modules, 157 exported types (149 C++ + 8 QML), 672 properties, 554 signals,
304 methods/overload entries, 35 enum declarations and 224 enum values**, with
property kinds/readonly/list flags, signal/method parameters, return types,
enums, prototypes/inheritance and export revisions. `api_parity` validates the
runtime contract against that matrix (not just member names) and classifies the
full runtime surface (157 matrix types + documented Quickshell extras + Qt
adapters). Spanish summary: [`es/COMPATIBILITY.md`](es/COMPATIBILITY.md).

Known metadata-mapping limitations are explicit in the conformance test: 113
C++ pointer properties map to runtime `Var`, a handful of untyped QML aliases
cannot infer a concrete kind, and `PowerProfiles.degradationReason` is the raw
D-Bus string kind rather than an enum. `.qmltypes` carries no numeric enum
values, so enum member sets/order are checked while numeric values are checked
against the runtime maps rather than re-derived from Qt headers.

## Quickshell 0.3.2 surface

### Core (`Quickshell`)

- `Quickshell` singleton: `screens`, `clipboardText`, `processId`, `instanceId`,
  `shellId`, `shellDir`, `configDir`, `shellRoot`, `workingDirectory`,
  `watchFiles`, `dataDir`, `stateDir`, `cacheDir`, configured properties;
  methods `env`, `hasVersion`, `hasQtVersion`, `execDetached`, `iconPath`,
  `hasThemeIcon`, path helpers, `reload`, `inhibitReloadPopup`, `_retire`/`GC`.
- Shell lifecycle and helpers: `ShellRoot` (including `source` reload),
  `ShellScreen` objects, `ShellModel`, `Scope`, `Singleton`, `LazyLoader`,
  `Loader`, `Region` (subtract/intersect/xor geometry and masks), `Variants`,
  `ProxyWindowBase`, `PanelAnchors`, `PanelMargins`, `PersistentProperties`,
  `BoundComponent`, `Retainable`/`RetainableLock`, `TransformWatcher`,
  `EasingCurve`, `ColorQuantizer`, `ObjectModel`, `ScriptModel`, `ElapsedTimer`,
  `SystemClock`, `DesktopEntries`/`QsMenu*`, `Clipboard`, `Greetd`.
- **Reload lifecycle**: `Quickshell.reload()` requests a real transactional
  reload in the host/SDK; `watchFiles` gates mtime watching (all QML/assets are
  watched when enabled); failures preserve the live root and emit
  `reloadFailed`; successful reloads emit `reloadCompleted`, preserve IPC
  generation listeners/services/persistent state and reconcile windows/popups.
  `inhibitReloadPopup` is a queryable/consumable flag; headless hosts do not
  render a reload popup. `_retire`/`GC` release QML/cache resources safely.
- `PersistentProperties` persists by `reloadableId`, retainables track
  lifecycle signals, `DesktopEntries` parses real `.desktop` entries and
  `QsMenu*` exposes real menu data. `ListView`/`GridView`/`Flickable` now render
  scrolled/clipped content with bridge-level delegate culling and input-driven
  scrolling in the host/engine (QML still instantiates delegates; no object
  recycling pool).

### Windows (`Quickshell` / `Quickshell._Window` / `Quickshell.X11`)

- `PanelWindow`, `FloatingWindow`, `PopupWindow`, `QsWindow`,
  `ProxyWindowBase`, `XPanelWindow`, `WlrLayershell` attached properties,
  `PopupAnchor`/`Edges`/`PopupAdjustment` and `Window` attached helpers.
- **Status**: window objects project to `kani_shell::window::WindowSpec` /
  `PopupSpec`; `kani-wayland`, `kani-session` and `kani-host` create/plan
  surfaces, layer-shell roles, popups with `xdg_positioner` slide/flip/resize
  and reposition tokens, output hotplug, fractional scale/viewporter, input
  regions, frame callbacks and pointer/touch/wheel/key routing into QML.
- **X11**: pure-Rust wire client (auth/setup, core requests/events, EWMH) plus
  `QueryExtension`, basic RandR 1.2–1.4 resources/outputs/CRTCs/events and
  XInput2 raw key/button/motion selection. Production `Kani`/headless hosts
  auto-connect when `DISPLAY` is set (`KANI_X11`, `KANI_X11_DISPLAY`,
  `KANI_X11_DISABLE`, `KANI_HEADLESS` overrides), feed `X11Connection`/
  `X11Window`, screens and input into QML, and fall back safely when no display
  exists. Limits: no full XKB keymap loading (deterministic US fallback), no
  XRender/GLX/Composite/absolute XI2 valuators, basic primary-output handling.

### IO (`Quickshell.Io`)

- `FileView` (path/text/data, atomic/block rules, `reload`/`setText`/`write`,
  `JsonAdapter`/`JsonObject`) with a background watcher thread;
  `Process` with real async stdout/stderr streaming, stdin writes,
  kill/terminate/closeStdin; `StdioCollector`, `SplitParser`, `DataStream`,
  `DataStreamParser`; `Socket`/`SocketServer`; `IpcHandler`; `FileViewError`;
  `RawLevelSource` with real `cava`/command-backed levels and pure fallback.
- **Status**: `Socket` supports real Unix-domain (`path`) and TCP
  (`host`/`port`) transport with background reader/writer threads, partial
  reads, reconnect/error reporting and cleanup; `SocketServer` accepts
  concurrent Unix-domain clients and creates `Socket` objects from a
  `Component` handler (TCP listening is not exposed by Quickshell). Parsers
  receive real Process/Socket bytes with incremental split markers and
  wait-for-end collector semantics, and cleanup on destroy/reload. `IpcHandler`
  is served over a versioned JSON-lines Unix socket; `Kani ipc` supports
  `show/call/prop/wait/listen` including automatic re-subscribe after reload.
  Headless tests still default to dry-run processes, virtual files and
  restricted writes; production shells opt into real processes via config.

### Services

| Module | Surface | Status |
| --- | --- | --- |
| `Quickshell.Services.Mpris` | `Mpris`, `MprisPlayer`, playback/loop enums, metadata and transport commands | zbus client + live/injectable QML models, signal invalidation + bounded fallback polling |
| `Quickshell.Services.Notifications` | `NotificationServer`, `Notification`, actions, inline reply, urgency/close reasons | zbus daemon (`org.freedesktop.Notifications`) + live/injectable QML server |
| `Quickshell.Services.UPower` | `UPower`, `UPowerDevice`, `PowerProfiles`, states/profiles | zbus queries/holds/profile setters + live/injectable QML models |
| `Quickshell.Services.Pipewire` | `Pipewire`, `PwNode`, `PwNodeAudio`, `PwLink`, trackers, enums | `pw-dump` parser/client + `wpctl` setters with injectable runner |
| `Quickshell.Services.SystemTray` + `Quickshell.DBusMenu` | `SystemTray`, `SystemTrayItem`, `DBusMenu*`, `QsMenu*` | StatusNotifier/DBusMenu adapter + real QsMenu data bridge |
| `Quickshell.Bluetooth` | `Bluetooth`, adapter/device states | BlueZ adapter + live/injectable runtime models |
| `Quickshell.Networking` | `Networking`, devices, Wi-Fi/wired, `NMSettings` | NetworkManager adapter + live/injectable runtime models |
| `Quickshell.Services.Polkit` / `.Pam` | `PolkitAgent`, `AuthFlow`, `PamContext` | live PAM helper subprocess protocol + polkit D-Bus authentication agent, injectable fallback |
| `Quickshell.Services.Greetd` | `Greetd`, `GreetdState` | JSON-over-Unix-socket client/state machine + QML model |
| `Quickshell.Services.Clipboard` | Clipboard selection/history | Bounded history + selection bridge; live Wayland clipboard integration |

Production `Kani` auto-detects session and system buses
(`KANI_SERVICE_BUS_SESSION/SYSTEM`, `KANI_DBUS_*`, standard `DBUS_*` variables
and socket fallbacks), runs split session/system live workers with D-Bus
signal subscriptions plus bounded fallback polling, reconnect/backoff and clean
shutdown; it starts the notification server and detects Greetd sockets
(`KANI_GREETD_SOCKET`, `GREETD_SOCK`, `/run/greetd.sock`) without failing
startup when absent. `RuntimeConfig::isolated()` stays strictly offline for
tests. PipeWire remains `pw-dump`/`wpctl` subprocess based (no libpipewire
client), and real PAM/polkit deployment requires a distro helper/agent.

### Wayland, input, Hyprland and workspace managers

- Wayland types/namespaces: `WlrLayershell`, `WlSessionLock`/surfaces,
  `ToplevelManager`/`Toplevel`, `ScreencopyView`, `IdleInhibitor`,
  `IdleMonitor`, `ShortcutInhibitor`, `BackgroundEffect`, `ScreenCorner`,
  `Hyprland`/`I3` models and `Quickshell.Widgets` (`ClippingRectangle`,
  `ClippingWrapperRectangleInternal`, `IconImage`, wrappers, layout managers).
- Pure-Rust `kani-wayland`: live bindings for `wl_compositor`/`surface`/`shm`/
  `seat`/`output`, layer-shell, xdg-shell/popups/positioner solver, fractional
  scale/viewporter, output hotplug, input regions, frame callbacks, XKB keymap
  translation, `wl_data_device` selection/primary selection/basic DnD,
  `zwp_text_input_v3`, ext-session-lock, `wlr-screencopy` and
  `ext-image-copy-capture` (output sources), idle inhibit/notify, shortcuts
  inhibit, background-effect and ext-workspace. Actions/events are routed
  between host/session contract and QML runtime hooks, with release/cleanup on
  reload/destroy.
- **Input**: Wayland pointer/touch/wheel/keyboard events are routed through
  host hit-testing (z-order, clipping, visibility/enabled inheritance,
  transforms, logical/fractional coordinates) into QML `MouseArea`, pointer
  handlers, `Flickable`/views, `Shortcut`, focus/`Keys`/`TextInput`,
  QtQuick Controls and X11/XInput2 input.
- **WM**: QML `Hyprland` and `I3` use live Unix-socket workers with reconnect,
  event streaming, snapshot refresh and dispatch commands; `WindowManager`,
  `Windowset`, projections and `ToplevelManager`/`Toplevel` are populated and
  actionable live. `kani-wm` also provides Niri/ext-workspace/static providers
  and tests; Niri is not wired into the QML live worker.
- **Limits**: `zwp_input_method_v2` and global-shortcuts protocols are not
  available in the workspace protocol crates and remain model/action state;
  ext-image-copy-capture covers output sources (toplevel/region capture is
  limited); popup focus routing, multi-touch secondary contacts and full
  TapHandler gesture policies are simplified; live locks use host-managed shm
  buffers rather than QML-rendered lock scenes.

## QML and QtQuick surface

- **Language**: QML object model, ids/scopes, properties (`readonly`,
  `required`, `alias`, `default`, `list<T>`), signals, handlers, attached
  handlers, functions, enums, inline components, pragmas, imports
  (`QtQuick`, `Quickshell.*`, files/directories, `.js` with `as`, `root:`),
  `qmldir`, singletons, `Component`, `Loader`/`LazyLoader`, `Repeater`,
  `Instantiator`, `ListModel`/`ListElement`, `Timer`, `Connections`,
  `Binding`, `Behavior on`, states/transitions and animation groups.
- **JavaScript (`MiniJs`)**: template literals and tagged templates with
  raw/cooked escapes, destructuring/spread/rest/defaults,
  getters/setters/computed keys, closures/arrows/`this`/`arguments`, classes
  and prototypes, exceptions (`try`/`catch`/`finally`), generators
  (`function*`, `yield`, `yield*`, `.next/.return/.throw` with lazy start),
  `async`/`await` with synchronous Promise semantics (`resolve/reject/all/
  race`, `.then/.catch/.finally`), regex literals/methods plus backreferences,
  named groups and lookarounds, local-time TZ-aware `Date` methods, `Map`/`Set`
  insertion order/identity/size/iterators, enforced `Object.freeze`/`seal`/
  `preventExtensions`, `JSON` and standard String/Number/Array/Object methods.
  Remaining gaps: `Proxy`/`Symbol`/dynamic `import` return explicit unsupported
  errors; generators do not resume with sent values/full suspension; Promises
  execute synchronously; comprehensive Unicode regex property escapes are
  partial; array keys in Map/Set remain structural. Optional `quickjs`
  (`rquickjs`) remains feature-gated.
- **Models and views**: `ListModel` dynamic roles/mutations, `ObjectModel` diff
  signals, `ScriptModel`, `Repeater`/`Instantiator` dynamic models,
  `ListView`/`GridView` selection/positioning/headers/sections and delegate
  reuse across `Variants` and model changes.
- **QtQuick core**: `Item`, `Rectangle`, `Text`, `TextInput` (editing,
  selection, echo modes, validators, input masks, `Keys` and focus chain),
  `State`/`PropertyChanges`/`Transition`, `Image`, `AnimatedImage`,
  `MouseArea`, `Flickable`, `FocusScope`, positioners/layouts, `ListView`,
  `GridView`, `Canvas` (live Context2D host), `Shape`/`ShapePath`/`Path*`/SVG,
  `MultiEffect` (tight bounds/padding/layer cache, masks/blur/shadow/color),
  `ShaderEffect`/`ShaderEffectSource` (live offscreen capture, `live:false`
  freeze/update, `textureSize`, sampler bindings), gradients, `TextMetrics`,
  `FontLoader`, `FontMetrics`, `IntValidator`, `Matrix4x4`, transforms,
  `Shortcut`, `IdleInhibitor`, `VideoOutput`, `MediaPlayer`,
  `VideoFrameRelay`.
- **Renderer**: `wgpu 27` rects/borders/radii/gradients, rounded clips/masks,
  opacity groups, `swash` shaping with bidi bracket-pair/isolate resolution,
  complex-script shaping, multi-font/emoji fallback, rich-text inline CSS
  spans/backgrounds/alignment/strike/underlines/colors, incremental dirty-rect
  glyph atlas uploads, images/SVG (gradients, transforms, CSS, clip paths,
  basic masks/text/preserveAspectRatio; filters and luminance masks remain
  unsupported with explicit diagnostics), icon theme, shapes/dashes/caps/joins,
  separable blur/shadow/color effects, Levels/GammaAdjust/Threshold/Blend/
  DisplacementMap/Magnifier/Perspective/InnerShadow/directional/zoom/radial/
  masked blur, WGSL shaders with hot reload and GLSL→WGSL fragment fallback,
  persistent vertex arena/reusable uniforms/bind groups, text layout cache,
  RGBA video frame uploads with dirty gating, shared GPU context and recycled
  offscreen layer pools.
- **Text/images limits**: bidi covers paired brackets and isolates but not all
  Unicode edge cases; rich text is an HTML/CSS subset (no tables/full CSS);
  SVG filters and luminance masks are unsupported; rotated/skewed SVG text and
  radial-gradient focal/elliptical transforms are approximate; the QML
  `TextMetrics` helper remains heuristic while layout/shaping uses real font
  metrics; Quickshell.Widgets and QtQuick Controls render deterministic
  headless approximations rather than a full Qt style engine; `HueSaturation`
  hue/lightness, `ConicalGradient`, `DropShadow.spread`, perspective matrix
  QML objects and some blurred-effect kernels are approximated/diagnostic.
- **Media**: FFmpeg CLI probing and persistent streaming video decoder,
  software YUV420P/NV12→RGBA, real `MediaPlayer` play/pause/stop/seek/loop/
  pacing, `VideoOutput`/`VideoFrameRelay` frame delivery, GIF/APNG animated
  images. `kani-media::audio` decodes WAV/raw/FFmpeg PCM, mixes/plays software
  audio with volume/mute/loops/position, deterministic memory/null sinks and an
  optional CLI process sink; runtime `SoundEffect`/`AudioOutput`/`MediaPlayer`
  expose deterministic PCM state, while `AudioInput` reports unsupported and
  the isolated runtime does not auto-spawn audio playback processes. Hardware
  DMA-BUF/zero-copy decode is not implemented.
- **Canvas**: QML `Canvas`/Context2D host records and translates drawing into
  renderer scene primitives and the `kani-canvas` tiny-skia raster supports
  true partial `clearRect`, path clipping, Porter-Duff/blend composite modes,
  gradients/patterns for fills/strokes/text, and anti-aliased edges; blend
  modes outside the supported set return explicit diagnostics.
- **Desktop adapters (documented subset)**: `QtQuick.Controls` (scene rendering
  for buttons/checks/radios/switches/sliders/progress/busy/scrollbars/text
  fields/combos/delegates/tabs/popups/menus/pages/toolbars/layouts, with
  pointer/key interaction), Qt Quick Dialogs/`Qt.labs.platform`,
  `Qt5Compat.GraphicalEffects`/`QtGraphicalEffects`, `QtMultimedia`,
  `org.kde.kirigami` and `org.kde.plasma.*` used by Kabuto/Plasma/Neon shells
  load and behave headlessly; unsupported advanced effects/dialogs emit
  explicit diagnostics rather than silent stubs.

## Explicitly unsupported optional Qt modules

- Qt WebEngine (`QtWebEngine` / `QtWebEngineQuick`).
- Full Qt Quick Controls style engine, native platform dialogs/UI, camera,
  hardware/persistent real audio input/output routing, hardware video decoding,
  full SVG/CSS/filters.
- Qt-only presentation/CLI behavior: Qt platform plugins, QV4 cache format,
  QRhi/GL/Vulkan backend switches, `QT_*`/`QSG_*` variables, `qt.conf`, Qt
  debug logging, jemalloc auto-reclaim and Qt crash handler. Legacy `//@ pragma`
  lines and `KANI_*`/`QS_*` variables are parsed for compatibility and ignored
  when they only affect Qt.

## CLI and IPC compatibility

The Quickshell-compatible `Kani` binary implements `--version`, `--help`,
`-p/--path`, `-c/--config`, `-m/--manifest`, `-n/--no-duplicate`,
`-d/--daemonize`, logging flags, `check`/`--check`, `launch`, `list`, `kill`,
`ipc`, `log`, `errors`, `memory`, `frames` and `ui`. IPC uses the real
Unix-socket transport with `show/call/prop/wait/listen`; `list/memory/frames/ui`
report live instance/runtime data. `frames start FILE` writes real per-frame
JSONL logs (truncate on start, flush per frame, stop/status and reload
preservation); `listen` automatically re-subscribes/reconnects across reload
generations without duplicate subscriptions. `memory reclaim` performs a real
deterministic reclaim pass (pending destroys, QML disk cache, transient logs,
stale object maps, renderer caches) and reports before/after stats rather than
an allocator arena purge. `--debug`/`--waitfordebug` do not open a full QML
debugger. `KANI_ENGINE=qt` warns and falls back to the Rust engine.

## Verification

Compatibility is checked by `cargo test --workspace` (including the enriched
API parity matrix, parser/cache fuzz, reload/leak and soak tests), the headless
smoke fixtures via `scripts/test.sh`, the benchmark harness via
`scripts/bench.sh`, and the no-Qt check (`scripts/check-no-qt.sh`). Tests never
require a display, audio server, compositor or live session bus; GPU/bus/video/
X11/audio tests use private temp sockets or skip cleanly when their optional
tool is absent. Live Wayland/compositor E2E and fresh CPU/RSS comparisons
require a running compositor/display not present in this environment.
