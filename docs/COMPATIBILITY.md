# Compatibility

Kani implements the **Quickshell 0.3.2** shell API and the **QML/QtQuick core**
that real Quickshell shells rely on. The reference client is Kabuto Shell.
Compatibility is defined in three levels:

| Level | Scope | Commitment |
| --- | --- | --- |
| **0** | Quickshell 0.3.2 QML API, types, attached objects, CLI and IPC contracts | Required |
| **1** | QML/JavaScript language and QtQuick core used by standard shells | Required |
| **2** | Optional Qt ecosystem modules (Controls, Dialogs, Platform, GraphicalEffects, Kirigami/Plasma, full QtMultimedia, WebEngine) | Out of scope; adapters only if documented |

The core is headless-testable and pure Rust. Some Level 0/1 surface is
implemented as native state/metadata with explicit adapters, and some remains
partial; both are marked below. Spanish summary:
[`es/COMPATIBILITY.md`](es/COMPATIBILITY.md).

## Quickshell 0.3.2 surface

### Core (`Quickshell`)

- `Quickshell` singleton: `screens`, `clipboardText`, `processId`, `instanceId`,
  `shellId`, `shellDir`, `configDir`, `shellRoot`, `workingDirectory`,
  `watchFiles`, `dataDir`, `stateDir`, `cacheDir`; methods `env`,
  `hasVersion`, `hasQtVersion`, `execDetached`, `iconPath`, `hasThemeIcon`,
  path helpers, `reload`, `inhibitReloadPopup`, `_retire`/`GC`. Headless
  defaults are deterministic and injectable (`screens`, environment, icons,
  clipboard, virtual files).
- Shell lifecycle and helpers: `ShellRoot`, `ShellScreen`, `ShellModel`,
  `Scope`, `Singleton`, `LazyLoader`, `Loader`, `Region`, `Variants` (one
  delegate per model item with `modelData`/`index`, width/availability
  selection), `ProxyWindowBase`, `PanelAnchors`, `PanelMargins`.
- **Status**: `PersistentProperties`, `BoundComponent`, `Retainable`/
  `RetainableLock`, `TransformWatcher`, `EasingCurve`, `ColorQuantizer`,
  `ObjectModel`, `ScriptModel`, `ListView` and `GridView` are implemented with
  headless semantics (persistent properties persist by `reloadableId`, bound
  components instantiate and propagate values, retainables track lifecycle
  signals, quantizer supports median-cut over PPM/PAM/PNG sources, and views
  reuse delegates across model changes). `QsMenu*` and `DesktopEntries` remain
  metadata models/stubs. Views are headless models without rendering or
  virtualisation (`cacheBuffer` is exposed; all delegates instantiate).

### Windows (`Quickshell` / `Quickshell._Window`)

- `PanelWindow` (anchors, margins, `exclusiveZone`, `exclusionMode`, layer,
  namespace, `aboveWindows`, `focusable`, `mask`, `screen`, `WlrLayershell.*`),
  `FloatingWindow`, `PopupWindow` (anchor, visible, focus/grab, parent and
  close semantics), `QsWindow`/`ProxyWindowBase` metadata.
- `WlrLayershell` attached group, layers (`Background`, `Bottom`, `Top`,
  `Overlay`) and keyboard focus modes; `PopupAnchor`/`Edges`/`PopupAdjustment`
  enums and properties.
- **Status**: window objects are native models projecting to
  `kani_shell::window::WindowSpec`/`PopupSpec`; actual Wayland surfaces are
  created by `kani-wayland`, `kani-session` and `kani-host`. Fine popup
  placement/reposition tokens and some `QsWindow` live properties remain
  partial.

### IO (`Quickshell.Io`)

- `FileView` with `path`, `text`, `data`, `preload`, `blockLoading`,
  `blockAllReads`, `blockWrites`, `atomicWrites`, `watchChanges`, `adapter`,
  `reload()`, `setText()`, `setData()`, `writeAdapter()`, `waitForJob()` and
  load/save/change signals; `JsonAdapter`/`JsonObject`; `Process` with command,
  cwd, environment, stdout/stderr, signals and detached execution;
  `StdioCollector`, `SplitParser`, base stream parser types; `Socket` and
  `SocketServer`; `IpcHandler`; `FileViewError`; `processContext`.
- **Status**: headless runtime defaults to dry-run processes, virtual files and
  injectable reads/writes; real process execution requires an allow-list and
  real writes require configured roots. `IpcHandler` has a typed in-process
  registry with leak-safe destroy/reload handling; the `Kani ipc` Unix-socket
  transport and background file-watch threads are not wired into the runtime
  path yet. `RawLevelSource` is a pure state machine; it does not spawn `cava`
  yet. QML AST disk caching and time-sliced async `Loader` are implemented in
  `qml-runtime` (see `docs/BENCHMARKS.md`).

### Services

| Module | Surface | Status |
| --- | --- | --- |
| `Quickshell.Services.Mpris` | `Mpris`, `MprisPlayer`, playback/loop enums, metadata and transport commands | Pure model + zbus client in `kani-dbus-services`; QML runtime exposes safe models |
| `Quickshell.Services.Notifications` | `NotificationServer`, `Notification`, `NotificationAction`, urgency/close reason | Pure store + zbus `org.freedesktop.Notifications` daemon in `kani-dbus-services`; QML runtime uses in-memory server |
| `Quickshell.Services.UPower` | `UPower`, `UPowerDevice`, `PowerProfiles`, states/profiles | Pure model + zbus queries/profile setter in `kani-dbus-services` |
| `Quickshell.Services.Pipewire` | `Pipewire`, `PwNode`, `PwNodeAudio`, `PwLink`, `PwLinkGroup`, trackers, enums | Pure model in `kani-shell`; real PipeWire client is not wired yet |
| `Quickshell.Services.SystemTray` + `Quickshell.DBusMenu` | `SystemTray`, `SystemTrayItem`, `DBusMenu*`, `QsMenu*` | Model + `kani-dbus-extra` StatusNotifier/DBusMenu adapter; QML menu data is a stub |
| `Quickshell.Bluetooth` | `Bluetooth`, `BluetoothAdapter`, `BluetoothDevice`, states | Pure model + BlueZ adapter in `kani-dbus-extra` |
| `Quickshell.Networking` | `Networking`, `Network`, devices, Wi-Fi/wired, `NMSettings`, enums | Pure model + NetworkManager adapter in `kani-dbus-extra` |
| `Quickshell.Services.Polkit` / `.Pam` | `PolkitAgent`, `AuthFlow`, `PamContext`, result/error enums | Injectable contracts + polkit zbus agent and external PAM helper in `kani-system-services` |
| `Quickshell.Services.Greetd` | `Greetd`, `GreetdState` | Not implemented in the active runtime |
| `Quickshell.Services.Clipboard` | Clipboard and history models | Model + selection bridge contract; QML runtime uses in-memory state |

### Wayland, Hyprland and workspace managers

- Wayland types/namespaces: `WlrLayershell`, `WlrLayer`, `WlrKeyboardFocus`,
  `WlSessionLock`/`WlSessionLockSurface`, `ToplevelManager`/`Toplevel`,
  `ScreencopyView`, `IdleInhibitor`, `IdleMonitor`, `ShortcutInhibitor`,
  `BackgroundEffect`, `ScreenCorner` and widget types (`ClippingRectangle`,
  `IconImage`, `WrapperItem`).
- Platform protocols implemented in `kani-wayland`: `wl_compositor`,
  `wl_surface`, `wl_shm`, `wl_seat`, `wl_output`, `wl_registry`,
  `xdg_wm_base` (xdg-shell/popups/positioner), `zwlr_layer_shell_v1`,
  `wp_fractional_scale_v1`/`wp_viewporter`, output hotplug, input regions,
  surface pool and frame callbacks. Input is currently raw evdev keycodes;
  XKB keymap translation, IME/text-input composition and touch are not
  implemented yet. Popup positioning is fixed anchor/gravity with slide/flip
  constraints.
- `Quickshell.Hyprland` (`Hyprland`, monitors/workspaces/toplevels/events,
  `GlobalShortcut`, `HyprlandFocusGrab`, `HyprlandWindow` surface metadata)
  and `Quickshell.I3` are metadata/degraded stubs in the headless runtime;
  workspace state is provided by `kani-wm`, whose Hyprland, Sway/i3, Niri,
  ext-workspace and static providers are pure models/encoders with explicit
  `connect()` entry points.
- **Status**: `Quickshell.WindowManager` (windowsets, projections,
  `screenProjection`) is implemented in `kani-wm`; QML runtime binding of
  live workspace providers is still partial. `Quickshell.X11` and real
  ext-session-lock / screencopy / background-effect protocols are not
  implemented yet.
- `Quickshell.Widgets`: `IconImage`, `ClippingRectangle` and wrapper metadata
  are registered; wrapper layout managers are not complete.

## QML and QtQuick surface

- **Language**: QML object model, ids/scopes, properties (`readonly`,
  `required`, `alias`, `default`, `list<T>`), signals, handlers, attached
  handlers, functions, enums, inline components, pragmas, imports
  (`QtQuick`, `Quickshell.*`, files/directories, `.js` with `as`, `root:`),
  `qmldir`, singletons, `Component`, `Loader`/`LazyLoader`, `Repeater`,
  `Instantiator`, `ListModel`/`ListElement`, `Timer`, `Connections`,
  `Binding`, `Behavior on`, states/transitions and animation groups.
- **JavaScript**: `MiniJs` implements modern core language features used by
  shells: template literals with interpolation, destructuring/rest/spread,
  getters/setters/computed keys, closures/arrows/`this`, classes and
  prototypes, exceptions with `try`/`catch`/`finally`, regex literals and
  methods, `Set`/`Map`, `JSON` edge cases, standard String/Number/Array/Object
  methods and JS coercions (`String({}) === "[object Object]"`). Remaining
  gaps are generators/async, Proxy/Symbol, tagged templates, dynamic import
  and JS-only regex features such as lookbehind/backreferences; optional
  `quickjs` (`rquickjs`) remains feature-gated.
- **Models and views**: `ListModel` dynamic roles and mutations,
  `ObjectModel` diff signals, `ScriptModel`, `Repeater`/`Instantiator` dynamic
  models, `ListView`/`GridView` selection, positioning, headers and sections,
  and delegate reuse across `Variants`/view model changes.
- **QtQuick core**: `Item`, `Rectangle`, `Text`, `TextInput` (editing,
  selection, echo modes, validators, input masks, `Keys` and focus chain),
  `State`/`PropertyChanges`/`Transition` (property animations and state
  restoration), `Image`,
  `AnimatedImage`, `MouseArea`, `Flickable`, `FocusScope`, `Row`, `Column`,
  `Grid`, `Flow`, layouts (`RowLayout`, `ColumnLayout`, `GridLayout`),
  `ListView`, `GridView`, `Canvas`, `Shape`/`ShapePath` and `Path*`,
  `MultiEffect`, `ShaderEffect`/`ShaderEffectSource`, `Gradient`/
  `LinearGradient`/`RadialGradient`, `TextMetrics`, `FontLoader`,
  `FontMetrics`, `IntValidator`, `Matrix4x4`, transforms, animations,
  `Shortcut`, `IdleInhibitor`, `VideoOutput`, `MediaPlayer`, `VideoFrameRelay`.
- **Renderer**: `wgpu 27` rects, borders, rounded corners, linear/radial
  gradients, `swash` shaped text, images/SVG sources via `image`, shapes,
  separable blur/shadow/color effects, WGSL user shaders with hot reload,
  RGBA video frame upload and recycled offscreen layers. Text uses one
  resolved font per node (no complex-script/bidi fallback yet); rich text is
  treated as plain text; `MultiEffect` masking and tight node-bound effect
  layers are not implemented; GLSL/QSB shaders are rejected with a diagnostic.
- **Media**: FFmpeg CLI probing/frame extraction and in-memory
  PNG/JPEG/WebP/BMP/GIF/APNG decoding; no native hardware decoder/DMA-BUF
  path yet. `MediaPlayer`/`VideoOutput` in the QML runtime are metadata and
  frame placeholders, not a live playback pipeline.
- **Canvas**: recording and software rasterization exist in `kani-canvas`;
  the QML runtime currently registers `Canvas` as a metadata placeholder.

## Explicitly unsupported optional Qt modules

These are Level 2 and are not provided by the core runtime:

- `QtQuick.Controls` and Qt Quick Dialogs (`QtQuick.Dialogs`)
- `Qt.labs.platform`
- `Qt5Compat.GraphicalEffects`
- Kirigami (`org.kde.kirigami`) and Plasma (`org.kde.plasma.*`)
- Full `QtMultimedia` (camera, audio output, hardware video pipeline)
- Qt WebEngine (`QtWebEngine` / `QtWebEngineQuick`)
- Qt-only presentation/CLI behavior: Qt platform plugins, Qt QV4 QML cache
  format, QRhi/GL/Vulkan backend switches, `QT_*`/`QSG_*` variables,
  `qt.conf`, Qt debug logging, jemalloc auto-reclaim and Qt crash handler.
  Legacy `//@ pragma` lines and `KANI_*`/`QS_*` variables are parsed for
  compatibility and ignored when they only affect Qt (for example
  `UseQApplication` and `EnableQtWebEngineQuick`).

## CLI and IPC compatibility

The Quickshell-compatible `Kani` binary implements `--version`, `--help`, `-p/--path`,
`-c/--config`, `-m/--manifest`, `-n/--no-duplicate`, `-d/--daemonize`,
logging flags, `check`/`--check`, `launch`, `list`, `kill`, `ipc` client
parsing, `log` and `errors`. `memory`, `frames` and `ui` are explanatory
stubs without live diagnostics; `ipc show` reports no targets and
`call`/`prop`/`wait`/`listen` return an explicit unsupported error until the
QML `IpcHandler` transport is connected. `KANI_ENGINE=qt` warns and falls
back to the Rust engine.

## Verification

Compatibility claims in this document are checked by the workspace tests
(`cargo test --workspace`), the headless QML smoke fixtures in
`tests/pure/*.qml` via `scripts/test.sh`, and the no-Qt check
(`scripts/check-no-qt.sh`). Tests never require a display, audio server,
compositor or live session bus; GPU tests skip when no adapter is present.
