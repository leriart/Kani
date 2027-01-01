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
(`crates/kani-conformance/tests/fixtures/quickshell-0.3.2-api.json`) covers
**145/145 exported Quickshell 0.3.2 types and 1373/1373 members**, and the
matrix/shape test (`api_parity`) fails on any regression. Spanish summary:
[`es/COMPATIBILITY.md`](es/COMPATIBILITY.md).

## Quickshell 0.3.2 surface

### Core (`Quickshell`)

- `Quickshell` singleton: `screens`, `clipboardText`, `processId`, `instanceId`,
  `shellId`, `shellDir`, `configDir`, `shellRoot`, `workingDirectory`,
  `watchFiles`, `dataDir`, `stateDir`, `cacheDir`, configured properties;
  methods `env`, `hasVersion`, `hasQtVersion`, `execDetached`, `iconPath`,
  `hasThemeIcon`, path helpers, `reload`, `inhibitReloadPopup`, `_retire`/`GC`.
- Shell lifecycle and helpers: `ShellRoot` (including `source` reload),
  `ShellScreen` objects, `ShellModel`, `Scope`, `Singleton`, `LazyLoader`,
  `Loader`, `Region` (including subtract/intersect/xor geometry and masks),
  `Variants`, `ProxyWindowBase`, `PanelAnchors`, `PanelMargins`,
  `PersistentProperties`, `BoundComponent`, `Retainable`/`RetainableLock`,
  `TransformWatcher`, `EasingCurve`, `ColorQuantizer`, `ObjectModel`,
  `ScriptModel`, `ElapsedTimer`, `SystemClock`, `DesktopEntries`/`QsMenu*`,
  `Clipboard`, `Greetd`.
- **Status**: full API matrix coverage with native state and headless
  semantics; `PersistentProperties` persists by `reloadableId`, retainables
  track lifecycle signals, `Variants`/views reuse delegates, `DesktopEntries`
  parses real `.desktop` entries and `QsMenu*` exposes real menu data. Desktop
  views are headless layout models (no rendering or virtualisation).
  `ListView`/`GridView` expose `cacheBuffer` but instantiate all delegates.

### Windows (`Quickshell` / `Quickshell._Window` / `Quickshell.X11`)

- `PanelWindow`, `FloatingWindow`, `PopupWindow`, `QsWindow`,
  `ProxyWindowBase`, `XPanelWindow`, `WlrLayershell` attached properties,
  `PopupAnchor`/`Edges`/`PopupAdjustment` and `Window` attached helpers.
- **Status**: window objects project to `kani_shell::window::WindowSpec` /
  `PopupSpec`; `kani-wayland`, `kani-session` and `kani-host` create/plan
  surfaces, layer-shell roles, popups with `xdg_positioner` slide/flip/resize
  and reposition tokens, output hotplug, fractional scale/viewporter, input
  regions and frame callbacks. `Quickshell.X11` has a pure-Rust core X11 wire
  client (auth/setup, core requests/events, EWMH subset) and a headless
  session adapter; RandR/XInput2/XRender/GLX and live compositor binding are
  not implemented.

### IO (`Quickshell.Io`)

- `FileView` (path/text/data, atomic/block rules, `reload`/`setText`/`write`,
  `JsonAdapter`/`JsonObject`) with a background watcher thread;
  `Process` with real async stdout/stderr streaming, stdin writes,
  kill/terminate/closeStdin, `StdioCollector`, `SplitParser`, `DataStream`;
  `Socket`/`SocketServer`; `IpcHandler`; `FileViewError`; `RawLevelSource`
  with real `cava`/command-backed levels and pure fallback.
- **Status**: `IpcHandler` is served over a versioned JSON-lines Unix socket
  (per-instance runtime dir, background listener/client threads, concurrent
  clients, reload generation sync, cleanup); `Kani ipc` supports
  `show/call/prop/wait/listen` for real. Headless tests still default to
  dry-run processes, virtual files and restricted writes; production shells
  opt into real processes via config. `Socket`/`SocketServer` live network
  transport remains model/contract level.

### Services

| Module | Surface | Status |
| --- | --- | --- |
| `Quickshell.Services.Mpris` | `Mpris`, `MprisPlayer`, playback/loop enums, metadata and transport commands | zbus client + injectable/live QML models |
| `Quickshell.Services.Notifications` | `NotificationServer`, `Notification`, actions, inline reply, urgency/close reasons | zbus daemon + live/injectable QML server |
| `Quickshell.Services.UPower` | `UPower`, `UPowerDevice`, `PowerProfiles`, states/profiles | zbus queries/profile setters + live/injectable QML models |
| `Quickshell.Services.Pipewire` | `Pipewire`, `PwNode`, `PwNodeAudio`, `PwLink`, trackers, enums | `pw-dump` parser/client + `wpctl` setters with injectable runner |
| `Quickshell.Services.SystemTray` + `Quickshell.DBusMenu` | `SystemTray`, `SystemTrayItem`, `DBusMenu*`, `QsMenu*` | StatusNotifier/DBusMenu adapter + real QsMenu data bridge |
| `Quickshell.Bluetooth` | `Bluetooth`, adapter/device states | BlueZ adapter + runtime models |
| `Quickshell.Networking` | `Networking`, devices, Wi-Fi/wired, `NMSettings` | NetworkManager adapter + runtime models |
| `Quickshell.Services.Polkit` / `.Pam` | `PolkitAgent`, `AuthFlow`, `PamContext` | Injectable runtime contracts + polkit zbus/PAM helper crates |
| `Quickshell.Services.Greetd` | `Greetd`, `GreetdState` | JSON-over-Unix-socket client/state machine + QML model |
| `Quickshell.Services.Clipboard` | Clipboard selection/history | Bounded history + selection bridge; Wayland clipboard state machine |

Live D-Bus service synchronization uses background polling; private-bus tests
skip cleanly when `dbus-daemon` is unavailable. Runtime Polkit/PAM actions
remain injectable/local rather than dispatching to system helpers.

### Wayland, input, Hyprland and workspace managers

- Wayland types/namespaces: `WlrLayershell`, `WlSessionLock`/surfaces,
  `ToplevelManager`/`Toplevel`, `ScreencopyView`, `IdleInhibitor`,
  `IdleMonitor`, `ShortcutInhibitor`, `BackgroundEffect`, `ScreenCorner`,
  `Hyprland`/`I3` models and `Quickshell.Widgets` (`ClippingRectangle`,
  `IconImage`, wrappers, layout managers).
- Pure-Rust `kani-wayland`: `wl_compositor`/`surface`/`shm`/`seat`/`output`,
  layer-shell, xdg-shell/popups/positioner solver, fractional scale/viewporter,
  output hotplug, input regions, frame callbacks, XKB keymap translation
  (US fallback, modifiers, dead keys/compose subset), pointer/touch/gestures,
  `zwp_text_input_v3`/`zwp_input_method_v2` state, `wl_data_device` clipboard/
  DnD state, popup reposition tokens, and contract state models for
  ext-session-lock, wlr-screencopy/ext-image-copy, idle inhibit/notify,
  shortcut inhibit, background-effect, screen-corner and global shortcuts.
- `kani-wm` providers for Hyprland, Sway/i3, Niri, ext-workspace and static
  state include real temporary-Unix-socket tests and Quickshell WindowManager/
  ToplevelManager models.
- **Limits**: live `wayland-client` proxy binding for text-input/IME/data-device
  and several extension protocols is not wired; those subsystems expose
  testable state/action contracts. X11 is core-protocol only.

## QML and QtQuick surface

- **Language**: QML object model, ids/scopes, properties (`readonly`,
  `required`, `alias`, `default`, `list<T>`), signals, handlers, attached
  handlers, functions, enums, inline components, pragmas, imports
  (`QtQuick`, `Quickshell.*`, files/directories, `.js` with `as`, `root:`),
  `qmldir`, singletons, `Component`, `Loader`/`LazyLoader`, `Repeater`,
  `Instantiator`, `ListModel`/`ListElement`, `Timer`, `Connections`,
  `Binding`, `Behavior on`, states/transitions and animation groups.
- **JavaScript (`MiniJs`)**: template literals with interpolation,
  destructuring/spread/rest/defaults, getters/setters/computed keys,
  closures/arrows/`this`/`arguments`, classes and prototypes, exceptions
  (`try`/`catch`/`finally`), regex literals and methods, `Set`/`Map`, `JSON`
  edge cases, standard String/Number/Array/Object methods and JS coercions.
  Remaining gaps: generators/async, Proxy/Symbol, tagged templates, dynamic
  import and JS-only regex lookbehind/backreferences; optional `quickjs`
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
  `MultiEffect` (masks/layers/blur/shadow/color), `ShaderEffect`/
  `ShaderEffectSource`, gradients, `TextMetrics`, `FontLoader`, `FontMetrics`,
  `IntValidator`, `Matrix4x4`, transforms, `Shortcut`, `IdleInhibitor`,
  `VideoOutput`, `MediaPlayer`, `VideoFrameRelay`.
- **Renderer**: `wgpu 27` rects/borders/radii, gradients, rounded clips and
  masks, opacity groups, `swash` shaping with bidi, complex-script shaping,
  multi-font/emoji fallback, rich-text spans/underlines/colors and color-glyph
  atlas, images/SVG/icon theme, shapes/dashes/caps/joins, separable
  blur/shadow/color effects, WGSL shaders with hot reload and a GLSL→WGSL
  fragment fallback for common shaders, persistent vertex arena/reusable
  uniforms/bind groups, text layout cache, RGBA video frame uploads with
  dirty gating, shared GPU context (`GpuShared`) and recycled offscreen layer
  pools.
- **Text/images limits**: bidi is a practical UAX#9 subset (no full bracket
  table); rich text is a basic HTML subset; SVG covers common primitives/
  paths (no gradients/transforms beyond viewBox scaling/CSS/text); glyph
  atlas updates upload full pages; advanced GraphicalEffects emit explicit
  diagnostics or approximations.
- **Media**: FFmpeg CLI probing and persistent streaming frame decoder,
  software YUV420P/NV12→RGBA, real `MediaPlayer` play/pause/stop/seek/loop/
  pacing, `VideoOutput`/`VideoFrameRelay` frame delivery, GIF/APNG animated
  images. Audio is not decoded/output; hardware DMA-BUF/zero-copy decode is
  not implemented.
- **Canvas**: QML `Canvas`/Context2D host records and translates drawing into
  renderer scene primitives; arbitrary path clipping is AABB-approximated and
  partial `clearRect` only drops fully contained commands.
- **Desktop adapters (documented subset)**: `QtQuick.Controls`, Qt Quick
  Dialogs/`Qt.labs.platform`, `Qt5Compat.GraphicalEffects`/
  `QtGraphicalEffects`, `QtMultimedia`, `org.kde.kirigami` and
  `org.kde.plasma.*` used by Kabuto/Plasma/Neon shells load and behave
  headlessly; unsupported advanced effects/dialogs emit explicit diagnostics
  rather than silent stubs.

## Explicitly unsupported optional Qt modules

- Qt WebEngine (`QtWebEngine` / `QtWebEngineQuick`).
- Full Qt Quick Controls style engine, native platform dialogs/UI, camera and
  audio input/output pipelines, hardware video decoding, full SVG/CSS.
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
report live instance/runtime data. `frames start FILE` does not yet write
per-frame log files and `listen` detaches on reload. `KANI_ENGINE=qt` warns and
falls back to the Rust engine.

## Verification

Compatibility is checked by `cargo test --workspace` (including the API parity
matrix, parser/cache fuzz, reload/leak and soak tests), the headless smoke
fixtures via `scripts/test.sh`, the benchmark harness via `scripts/bench.sh`,
and the no-Qt check (`scripts/check-no-qt.sh`). Tests never require a display,
audio server, compositor or live session bus; GPU/bus/video tests skip cleanly
when their optional tool is absent.
