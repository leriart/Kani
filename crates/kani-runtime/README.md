# kani-runtime

Headless Quickshell/Kabuto runtime layer for Kani's pure-Rust QML engine.

The crate depends on `qml-runtime`, `qml-syntax`, `kani-shell` and `serde_json`.
It contains **no Qt, cxx-qt, QRhi, Wayland, D-Bus, audio or network client**;
loading QML never opens a display, a session bus, a compositor socket or an
audio device. Native objects are created through the generic hooks added to
`qml-runtime` (`create_object`, `add_native_property`,
`register_native_method`, `register_native_property_listener`,
`register_native_factory`, `install_singleton`, `install_global_value` and
`install_native_function`).

## Quick start

```rust
use kani_runtime::{Runtime, RuntimeConfig, Screen};

let mut config = RuntimeConfig::isolated()
    .with_screens(vec![
        Screen::new("DP-1", 1920, 1080, 1.0, true),
        Screen::new("HDMI-A-1", 2560, 1440, 1.5, false),
    ])
    .with_env("HOME", "/home/tester")
    .with_file("/virtual/settings.json", r#"{"enabled": true}"#)
    .with_allowed_process("echo");
let mut runtime = Runtime::with_config(config);
let root = runtime.load_file("shell.qml")?;
runtime.engine_mut().flush();
println!("objects={} diagnostics={}", runtime.engine().object_ids().len(), runtime.diagnostics().len());

// Kabuto minimum layout manifest (bar/dock/wallpaper/corners/notch).
let manifest = runtime.manifest();
for window in manifest.kabuto_minimum() {
    println!("{} {:?}", window.role, window.spec);
}
# Ok::<(), qml_runtime::LoadError>(())
```

### `RuntimeConfig`

| Field | Default | Meaning |
| --- | --- | --- |
| `screens` | `None` -> 1 headless screen (`KANI-1`, 1920x1080@1, primary) | Screens exposed by `Quickshell.screens`. `KANI_SCREENS` is read when `None`: JSON array or `name:WxH[@scale]` comma separated. |
| `env` / `read_process_env` | empty / `true` | `Quickshell.env(name)` lookup; `RuntimeConfig::isolated()` turns process env off. Missing variables return `""`. |
| `version` / `features` | `(0,3,2)` / `raw-levels-stream`, `video-frame-relay` | `Quickshell.hasVersion(major, minor, features)`. |
| `files` | empty | Virtual `FileView` files; writes stay in memory. |
| `allow_real_reads` | `true` (`false` in `isolated()`) | Whether `FileView` may read paths that are not virtual. |
| `write_roots` | empty | Only real filesystem writes below these roots are permitted. |
| `allowed_processes` | empty | Programs that `Process` may spawn synchronously for real; everything else is a dry-run. |
| `icons` | empty | Theme icon map for `Quickshell.iconPath`/`hasThemeIcon`. |
| `clipboard_text` | `""` | Initial clipboard text. |
| `strict` | `false` | Strict QML loading. |

`Runtime` exposes `engine()`/`engine_mut()`, `load_str`/`load_file`,
`screens`/`set_screens`, `exec_log()`, `process_log()`,
`clipboard_text()`/`set_clipboard_text`, `manifest()`,
`kabuto_minimum()` and `file_contents(path)` for test inspection.

## Quickshell core types

- **`Quickshell` singleton**: `screens` (injectable array of
  `{name,width,height,scale,primary,x,y,virtualX,virtualY,devicePixelRatio}`),
  `clipboardText` (writable, shared with the clipboard model), `env(name)`,
  `hasVersion(major, minor, features)`, `hasQtVersion`, `execDetached(command)`
  (records in `Runtime::exec_log()`, never spawns), `iconPath(name, extra)` and
  `hasThemeIcon(name)` (driven by `RuntimeConfig::icons`), path helpers,
  `_retire`/`GC`/`reload`/`inhibitReloadPopup` safe no-ops. The degraded
  `Hyprland` singleton/type exists as an empty stub (`dispatch`/`refresh` are
  no-ops).
- **`ShellRoot`**, **`Region`**, **`IpcHandler`** (QML functions are callable
  with `Engine::invoke`; no socket is opened), **`Singleton`**, **`Scope`**,
  **`ShellScreen`**, **`PanelAnchors`**, **`PanelMargins`**,
  **`ProxyWindowBase`**.
- **`PanelWindow` / `FloatingWindow` / `PopupWindow`**: full property metadata
  (including `screen` as a `var` screen object, `anchors`/`margins` grouped
  properties, `mask`, `WlrLayershell.*`, `anchor.*`, `aboveWindows`,
  `updatesEnabled`, etc.). They exist as native objects only; no surface is
  created. `build_manifest` projects them to `kani_shell::window::WindowSpec`.
- **`Variants`**: implemented on top of the generic delegate container
  machinery. It instantiates one delegate per model item with `modelData` and
  `index`, supports `Quickshell.screens`, arrays, object models and lists, and
  exposes `count`, `itemAt(index)`, `currentIndex` and `availableWidth`.
  `currentIndex` is recomputed for model items carrying `available`,
  `minWidth`/`maxWidth` when `availableWidth`/`model` changes (first available
  fallback, preferring the last matching range). No per-delegate destruction
  optimisation: changing the model rebuilds the delegates.
- `WlrLayer`, `WlrKeyboardFocus`, `Edges`, `PopupAdjustment`, `Intersection`,
  `ExclusionMode` and QtQuick enums used by Kabuto (`Text`, `Image`, `Font`,
  `Grid`, `Shape`, `PathArc`, `SystemClock`, `Gradient`, `PointerDevice`,
  `Item`, `Animation`, `MediaPlayer`, `VideoOutput`, ...) are installed as
  global enum maps.
- Common QtQuick/Kabuto base types are registered as metadata-only headless
  objects (with `Item` geometry, layouts, animations, effects, shapes,
  handlers, `Canvas`, `MediaPlayer`/`VideoOutput`/`VideoFrameRelay`, etc.) plus
  harmless `mapToItem`/`mapFromItem`/`forceActiveFocus`/`requestPaint` methods.
  Nothing is rasterized here.

## Quickshell.Io

- **`FileView`**: backed by `kani_shell::io::FileView` with an injectable
  `FileSystem`. Reads virtual files from `RuntimeConfig::files`; real reads
  only when `allow_real_reads` is true. Writes update virtual files in memory,
  or write real files only below a configured `write_roots` entry; otherwise
  `saveFailed`/`FileViewError::PermissionDenied` is reported. Exposes `path`,
  `text`, `data`, `loaded`, `preload`, `watchChanges`, `blockWrites`,
  `atomicWrites`, `blockAllReads`, `printErrors`, methods `reload()`,
  `text()`, `data()`, `setText()`, `setData()`, `writeAdapter()`,
  `waitForJob()`, and signals `loaded`, `loadFailed`, `saved`, `saveFailed`,
  `fileChanged`, `adapterUpdated` and property change signals. A child
  `JsonAdapter` is populated from the loaded JSON object and `writeAdapter()`
  serializes its declared properties back to JSON. Polling is not driven by a
  timer; call `reload()` (headless tests can call `Runtime`/QML directly).
- **`JsonAdapter`**: metadata plus automatic parent `FileView` synchronization.
- **`Process`**: dry-run by default: the command is appended to
  `Runtime::process_log()`, no OS process is spawned, `started`/`exited(0,0)`
  are emitted and empty output is delivered to attached collectors/parsers.
  Only programs listed in `RuntimeConfig::allowed_processes` run for real, and
  they run synchronously through `kani_shell::io::Process` (intended for safe
  commands such as `echo`/`printf` in tests). Methods `write`, `signal`,
  `exec`, `startDetached` are safe/recorded; `stdin` writing is a no-op.
- **`StdioCollector`** (`text`, `data`, `streamFinished`) and **`SplitParser`**
  (`data`, `read(line)`, `streamFinished`) are fed from `Process` output.
- **`RawLevelSource`**: pure `kani_shell::io::RawLevelSource` state per object;
  `running` drives start/stop/restart state transitions and exposes
  `levels`, `peak`, `frameCount`, `errorString`; no `cava` process or FIFO is
  spawned. `feed` is not wired from a subprocess.

## Quickshell.Services.*, Networking, Bluetooth, Wayland, DBusMenu

All types and enum namespaces used by Kabuto are registered with metadata and
safe defaults:

- `Quickshell.Services.Mpris`: `Mpris` (`players` ObjectModel-like `{values:
  []}`), `MprisPlayer`, `MprisPlaybackState`, `MprisLoopState`. Player control
  methods (`play`/`pause`/`stop`/`togglePlaying`/...) update local properties
  only; no D-Bus.
- `Quickshell.Services.Notifications`: `NotificationServer`, `Notification`,
  `NotificationAction`, `NotificationUrgency`, `NotificationCloseReason`,
  `NotificationServerCore`, `NotificationUpdates`, `NotificationChanged`,
  `NotificationBase`. `NotificationServer.notify(summary, body)` creates an
  in-memory `Notification` and emits `notification`; `dismiss()`/`expire()`
  emit `closed`. No `org.freedesktop.Notifications` service is registered.
- `Quickshell.Services.UPower`: `UPower` (with a placeholder `displayDevice`
  object and empty `devices`), `UPowerDevice`, `UPowerDeviceState`,
  `UPowerDeviceType`, `UPowerCore`, `PowerProfile`,
  `PerformanceDegradationReason`; no UPower bus traffic.
- `Quickshell.Services.Pipewire`: `Pipewire` with empty `nodes`/`links`/
  `linkGroups`, null default/preferred devices; `PwNode`, `PwNodeAudio`,
  `PwLink`, `PwLinkGroup`, `PwObject`, `PwObjectTracker`, `PwNodeType`,
  `PwLinkState`, `PwCore`, `PwAudioChannel` enum values match Quickshell's QML
  layer. No PipeWire connection.
- `Quickshell.Services.SystemTray`: `SystemTray`, `SystemTrayItem`,
  `SystemTrayCore`, `Status`, `Category` with empty items model.
- `Quickshell.Bluetooth`: `Bluetooth` (empty adapters/devices, null default
  adapter), `BluetoothAdapter`, `BluetoothDevice`, `BluetoothAdapterState`,
  `BluetoothDeviceState`, `BluetoothScan`, `BluetoothGeneric`; device
  `connect`/`disconnect`/`pair`/`forget` are safe no-ops.
- `Quickshell.Networking`: `Networking`/`NetworkManager` (empty devices,
  `wifiEnabled` writable local flag), `Network`, `NetworkDevice`,
  `WifiDevice`, `WiredDevice`, `WifiNetwork`, `NMSettings`, `Networks`,
  `NetworkKey`, `NetworkAction`, `NetworkConnection`, `DeviceType`,
  `WifiSecurityType`, `NetworkBackendType`, `NetworkConnectivity`,
  `ConnectionState`, `ConnectionFailReason`, `WifiDeviceMode`; methods are
  safe no-ops.
- `Quickshell.Services.Polkit`/`Pam`: `PolkitAgentBase`, `PolkitAgent`,
  `Polkit`, `AuthFlow`, `PamContextBase`, `PamContext`, `Pam`, `PamResult`,
  `PamError`; authentication methods are safe no-ops.
- `Quickshell.Services.Clipboard` / `ClipboardHistory`: `Clipboard` and
  `ClipboardHistory` singletons with in-memory text/items; `Clipboard.copy`/
  `paste`/`clear` share `RuntimeConfig::clipboard_text` and
  `Quickshell.clipboardText`.
- `Quickshell.DBusMenu`: `DBusMenu`, `DBusMenuHandle`, `DBusMenuItem`,
  `QsMenuOpener`, `QsMenuHandle`, `QsMenuEntry`, `QsMenuAction`,
  `QsMenuButtonType`; menu data models are empty and opener methods no-op.
- `Quickshell.Wayland`: `WlrLayer`, `WlrKeyboardFocus`, `WlrLayershell`
  attached group metadata, `ScreenCorner`, `Toplevel`, `ToplevelManager`,
  `BackgroundEffect`, `IdleInhibitor`, `Screencopy*` stubs.
- `Quickshell.Widgets`: `IconImage`, `ClippingRectangle`, `WrapperItem`
  metadata (visual behavior belongs to the renderer).
- `DesktopEntries`/`DesktopEntry`/`DesktopAction` singleton stub with an empty
  application model and null lookups.

No service opens a bus, socket, network connection or reads the user's session
state. Models are intentionally empty unless driven through the in-memory
properties above.


## IPC registry and lifecycle (`ipc.rs`)

`IpcHandler` objects are mirrored into a thread-safe `IpcRegistry` exposed as
`Arc<Mutex<IpcRegistry>>` via `Runtime::ipc_handle()`. The mirroring is
automatic: a native factory marks created handlers and property changes to
`target`/`enabled` as pending, and a `flush()` hook registers/updates their
typed schema (QML functions with return types, properties with
`PropertyKind`, signals). Changing `target` renames the entry and detaches old
subscriptions; `enabled: false` rejects calls/subscriptions. Destroying the
object (directly, via `Runtime::unload_root`, `reload_str`/`reload_file`, or
engine drop) unregisters it and detaches every listener.

Public `Runtime` API (all headless, deterministic):

- `ipc_handle()` -> shared `Arc<Mutex<IpcRegistry>>` for a future socket
  transport; `ipc_sync()` flushes bindings/pending handler updates.
- `ipc_call(target, function, &[serde_json::Value])` ->
  `Result<Value, IpcError>`, with argument-count/type validation and return-type
  conversion. The registry lock is released before `Engine::flush`, so signal
  dispatch can safely route events to subscribers.
- `ipc_prop_get(target, property)` -> `Result<Value, IpcError>`; validates the
  property exists in the handler schema.
- `ipc_subscribe(client, target, signal)` (continuous),
  `ipc_subscribe_wait(...)` (one-shot), `ipc_unsubscribe(sub_id)`,
  `ipc_connect_client(client)`, `ipc_disconnect_client(client)` (detaches all
  client subscriptions and drops queued events), `ipc_take_events(Option<client>)`.
- `ipc_stats()` -> `IpcStats` (`generation`, handlers/functions/properties/
  signals, clients, subscriptions, pending_events and cumulative counters),
  `ipc_handlers()` -> schema snapshots sorted by target.
- `reload_str`/`reload_file`/`unload_root` bump the IPC generation, clear old
  handlers/subscriptions and destroy the previous root before loading.
- Direct `IpcRegistry` APIs: `register_target`, `register_function`,
  `register_property`, `register_signal` with explicit `IpcFunctionSpec`/
  `IpcPropertySpec`/`IpcSignalSpec` and `IpcType::{String, Int, Real, Bool,
  Color, Void, Any}`; `sync_handler(el, object)`, `unregister_handler`,
  `unregister_object`, `set_enabled`, `call`, `prop_get`, `subscribe`,
  `subscribe_wait`, `unsubscribe`, `disconnect_client`, `take_events`,
  `dispatch_signal`, `next_generation`, `clear`, `stats`, `handlers`.

`Quickshell.Io` QML signal deliveries are forwarded by a native signal hook
into `dispatch_signal`, converting values to JSON (integral doubles become JSON
integers). A global destroy hook also clears every engine-keyed map in
`RuntimeState` (`raw_levels`, `variants`) and detaches the object from IPC, so
create/destroy/reload cycles return to baseline object and registry sizes.

## Kabuto-minimum manifest helper

`Runtime::manifest()` (or `kani_runtime::build_manifest(&engine)`) scans the
engine arena for `PanelWindow`, `FloatingWindow` and `PopupWindow` objects,
reads their QML properties/grouped `anchors`/`margins`/`WlrLayershell` values
and produces `ManifestWindow { object, kind, type_name, role, id_name, spec }`
where `spec` is a `kani_shell::window::WindowSpec`. Roles are derived from the
custom component name (`Bar`, `Dock`, `WallpaperLayer`, `ScreenCorners`/
`CornerStrip`, `WindowNotch`, menus, etc.) or fall back to the namespace
(`utility`, `popup`, ...). `manifest.kabuto_minimum()` returns only the
Kabuto-minimum roles (`bar`, `dock`, `wallpaper`, `corners`, `notch`) in
object-id order. With the default headless config, a full Kabuto `shell.qml`
yields one bar, one dock, one wallpaper, two corner strips (top/bottom) per
screen; the notch window is loaded only when `HandheldMode.enabled` and
`HandheldMode.loaded` are true, and then appears as role `notch`.

## Known stubs and limitations

- No real Wayland surfaces, rendering, input, keyboard focus or layer-shell
  configuration is implemented in this crate; window objects are models and
  manifest specs consumed by other layers.
- No D-Bus session/system-bus access, network, BlueZ, NetworkManager, UPower,
  PipeWire, Polkit/PAM, notification daemon or clipboard selection protocol.
  All those services are metadata + in-memory/safe stubs.
- IPC is in-process only: no Unix socket, framing or `Kani ipc` transport is
  opened here. Client ids/subscriptions are virtual; `take_events` polling
  replaces blocking `wait` timeouts. QML parameter type annotations are not
  preserved by the current `qml-syntax` AST, so auto-discovered QML function/
  signal parameters are registered as `Any` (use `IpcRegistry::register_function`
  with explicit specs for strict typing; return types and property kinds are
  inferred). Manual schema targets without a backing QML object validate schema
  but return `IpcError::NoBackingObject` on call.
- `Process` is dry-run by default; allowed commands run synchronously (no
  streaming, no stdin writes, no async event loop integration). `FileView`
  has no background watch thread/poll timer; change detection requires a
  `reload()` call. Real reads are enabled by default unless using
  `RuntimeConfig::isolated()`; real writes require `write_roots`.
- `RawLevelSource` does not spawn `cava`; only the pure state machine and
  properties are wired. `VideoFrameRelay`/`MediaPlayer` are metadata stubs.
- `Variants` selects `currentIndex` from optional `available`/`minWidth`/
  `maxWidth` fields and reuses delegate instances across model changes,
  exposing live `instances`. `ListView`/`GridView` are headless: delegates are
  instantiated and positioned but not rendered or virtualised (`cacheBuffer`
  is metadata only).
- `PersistentProperties`, `BoundComponent`, `Retainable`/`RetainableLock`,
  `TransformWatcher`, `EasingCurve` and `ColorQuantizer` are implemented in
  `advanced.rs` with headless semantics: persistence is in-memory plus JSON
  under the configured state dir when available; retainables track lifecycle
  counts/signals rather than physically keeping QObjects alive across reload;
  the quantizer supports PPM/PGM/PBM/PAM and 8-bit non-interlaced PNG sources.
- QML evaluation uses `qml-runtime`'s `MiniJs` evaluator by default, now with
  template interpolation, destructuring/spread, getters/setters, classes,
  exceptions, regex methods, `Set`/`Map`, JSON and broad built-ins. It remains
  a subset of ECMAScript (no generators/async, Proxy/Symbol, tagged templates,
  dynamic import, or JS regex backreferences/lookbehind); the optional
  `quickjs` feature of `qml-runtime` is not exposed by this crate.
- Some Kabuto typography/visual properties are registered as dynamic metadata
  only; nothing is painted. Service enum values and defaults mirror
  Quickshell's QML layer where needed for Kabuto load-time behavior.

## Tests

```sh
cargo test -p qml-runtime -p kani-runtime
```

- `qml-runtime/tests/native.rs`: generic native objects/singletons/methods,
  dependency tracking, factories/listeners, native global functions and
  MiniJs Kabuto patterns.
- `kani-runtime/tests/runtime.rs`: `Quickshell` API, `Variants` per-screen and
  width selection, `FileView`/`JsonAdapter` injected reads and write safety,
  `Process`/`StdioCollector`/`SplitParser`/`RawLevelSource` dry-run and safe
  allowed commands, window specs/manifest.
- `kani-runtime/tests/ipc.rs`: `IpcHandler` automatic registration, typed
  call/prop-get/signal subscriptions and one-shot waits, disabled/renamed
  targets, destroy/unload/reload detachment, engine-drop cleanup, manual typed
  schema, and a leak stress test cycling 3000 client connections, 1500
  create/destroy handlers and 400 reloads asserting registry/object baselines.
- `kani-runtime/tests/kabuto.rs`: loads Kabuto `theme/ShellLayout.qml`,
  `theme/SpectrumFeed.qml` and full `shell.qml` from `QML_RUNTIME_KABUTO_ROOT`
  (or `QML_SYNTAX_KABUTO_ROOT`/sibling/default checkout; skipped with a log if
  absent), checking clean diagnostics, delegate-per-screen counts, dry-run
  logs and the Kabuto-minimum manifest.
