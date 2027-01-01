# kani-runtime

Pure-Rust Quickshell/Kabuto runtime layer for Kani's QML engine.

The crate depends on `qml-runtime`, `qml-syntax`, `kani-shell` and
`serde_json`. Loading QML in an isolated configuration never opens a display,
session bus, compositor socket or audio device; all native objects use the
generic `qml-runtime` hooks (`create_object`, `add_native_property`,
`register_native_method`, `register_native_property_listener`,
`register_native_factory`, `install_singleton`, `install_global_value` and
`install_native_function`). Live desktop integration is attached by the host
(`kani-host`/`kani`) and configured through `RuntimeConfig`.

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
| `env` / `read_process_env` | empty / `true` | `Quickshell.env(name)` / service/process environment lookup. `RuntimeConfig::isolated()` turns process env off. |
| `version` / `features` | `(0,3,2)` / `raw-levels-stream`, `video-frame-relay` | `Quickshell.hasVersion(major, minor, features)`. |
| `files` | empty | Virtual `FileView` files. |
| `allow_real_reads` | `true` (`false` in `isolated()`) | Whether `FileView` may read paths that are not virtual. |
| `write_roots` | empty | Only real filesystem writes below these roots are permitted. |
| `allowed_processes` | empty | Programs that `Process` may spawn for real; everything else is dry-run in tests. |
| `icons` | empty | Theme icon map for `Quickshell.iconPath`/`hasThemeIcon`. |
| `service_bus_address` | `None` | Explicit live D-Bus address; production `Kani` auto-detects session/system buses and split workers. |
| `managed_reload` / `watch_files` | host-managed | Transactional `Quickshell.reload()`/file-watch lifecycle used by host/SDK. |

`Runtime` exposes `engine()`/`engine_mut()`, `load_str`/`load_file`,
transactional `reload_str`/`reload_file`, `screens`/`set_screens`,
`exec_log()`, `process_log()`, clipboard APIs, `manifest()`,
`kabuto_minimum()`, IPC registry/server APIs, Wayland protocol action/event
hooks, X11 backend hooks, frame-meter/log APIs and `reclaim_memory()`.

## Quickshell core and lifecycle

- **`Quickshell` singleton**: screens, clipboard, process/instance/shell ids,
  directories, `env`, `hasVersion`, `hasQtVersion`, `execDetached`, icon/path
  helpers, `reload`, `inhibitReloadPopup`, `_retire`/`GC`, configured
  properties and `watchFiles`.
- **Reload**: `reload()` requests a real reload from the host/SDK; reloads are
  transactional (failed loads keep the previous root), honor `watchFiles`,
  emit `reloadCompleted`/`reloadFailed`, preserve IPC generation listeners,
  services, persistent state and reconcile windows/popups. `_retire`/`GC`
  release caches safely; `inhibitReloadPopup` is a queryable/consumable flag.
- **`ShellRoot`**, **`Region`** (rect/radius/mask geometry), **`IpcHandler`**
  (in-process registry + optional Unix-socket server), **`Singleton`**,
  **`Scope`**, **`ShellScreen`**, **`PanelAnchors`**, **`PanelMargins`**,
  **`ProxyWindowBase`**, **`Variants`**, **`PersistentProperties`**,
  **`Retainable`**, **`DesktopEntries`/`QsMenu*`** (real `.desktop` parsing).
- **`PanelWindow` / `FloatingWindow` / `PopupWindow` / `XPanelWindow`**: native
  property metadata and `build_manifest` projection to
  `kani_shell::window::WindowSpec`/`PopupSpec`; live surfaces are created by
  `kani-host`/`kani-wayland`.
- **`Hyprland` / `I3` / `WindowManager` / `ToplevelManager`**: runtime models
  support deterministic empty fallback and live socket providers (Hyprland/i3
  events, snapshots, workspace activation/removal/projections, toplevel
  activate/close) with reconnect/cleanup. Niri/ext-workspace/static providers
  live in `kani-wm`.
- **Wayland/session hooks**: runtime exposes protocol actions/events for
  clipboard, text input/IME, session lock, screencopy, idle inhibit/monitor,
  shortcut inhibit, background effect, screen corners, global shortcuts and
  toplevels, and releases resources on unload/reload/destroy.
- **`Quickshell.Widgets`**: `WrapperItem`/`WrapperRectangle`/`WrapperMouseArea`/
  `ClippingRectangle`/`ClippingWrapperRectangle`/`ClippingWrapperRectangleInternal`/
  `IconImage`/`IconLabel`/layout managers with layout sizing, clipping,
  content/border rules and icon-theme resolution.

## Quickshell.Io

- **`FileView`**: backed by `kani_shell::io::FileView` with an injectable
  filesystem, background watcher, virtual files, restricted real writes,
  atomic/block rules, `JsonAdapter` and error reporting.
- **`Process`**: real async child processes in production with stdout/stderr
  streaming, stdin writes, `kill`/`terminate`/`closeStdin`; isolated tests
  default to dry-run unless allow-listed.
- **`StdioCollector`**, **`SplitParser`**, **`DataStream`**,
  **`DataStreamParser`**: fed from real `Process`/`Socket` bytes with
  incremental split markers, cross-chunk delimiters and wait-for-end semantics.
- **`Socket` / `SocketServer`**: real Unix-domain and TCP client sockets with
  background reader/writer threads, partial reads, reconnect/error reporting;
  `SocketServer` accepts concurrent Unix-domain clients and creates `Socket`
  handlers from a `Component`; resources close and socket files are removed on
  destroy/reload.
- **`RawLevelSource`**: real `cava`/command-backed levels with pure fallback.

## Services, Wayland, X11 and widgets

- **Production services** (`kani-shell`, `kani-dbus-services`,
  `kani-dbus-extra`, `kani-system-services`): MPRIS, notifications, UPower/
  PowerProfiles, NetworkManager, BlueZ, SystemTray/DBusMenu/QsMenu, PipeWire
  (`pw-dump`/`wpctl`), Greetd and clipboard history. Production `Kani`
  auto-detects session/system D-Bus addresses and Greetd socket, runs split
  session/system workers with D-Bus signal subscriptions plus bounded fallback
  polling, reconnect/backoff, clean shutdown, notification daemon and live
  PAM-helper/polkit-agent authentication. `RuntimeConfig::isolated()` keeps
  tests offline/deterministic; private-bus tests skip unless `dbus-daemon`
  exists. PipeWire remains subprocess based (no libpipewire client).
- **`Quickshell.Wayland`**: pure-Rust `kani-wayland` bindings/protocol state
  cover compositor/shm/seat/output, layer-shell, xdg-shell/popups,
  fractional scale/viewporter, `wl_data_device` clipboard/primary/DnD,
  `zwp_text_input_v3`, session lock, screencopy/ext-image-copy, idle
  inhibit/notify, shortcut inhibit, background-effect and ext-workspace; host
  integration routes actions/events and releases them on reload/shutdown.
  `zwp_input_method_v2` and global-shortcuts remain model/action contracts
  where no workspace protocol crate is available.
- **`Quickshell.X11` / `x11.rs`**: pure-Rust core/EWMH client plus basic
  RandR 1.2–1.4 and XInput2 raw input; production hosts auto-connect when
  `DISPLAY` is set, update `X11Connection`/`X11Window`, and route input.
  Limits: US key fallback, no full XKB/XRender/GLX/Composite.
- **QtQuick/Widgets/Controls**: metadata and native hooks for QtQuick core,
  Controls, Dialogs, GraphicalEffects, Multimedia, Kirigami/Plasma,
  `Canvas`, `Shape`/SVG, `ShaderEffect`/`ShaderEffectSource`, `MultiEffect`,
  `VideoOutput`/`MediaPlayer`/`VideoFrameRelay`; rendering is performed by
  `kani-engine`/`kani-render`/`kani-canvas` (headless scene/pixel tests).

## IPC registry and lifecycle (`ipc.rs`)

`IpcHandler` objects are mirrored into a thread-safe `IpcRegistry` exposed as
`Arc<Mutex<IpcRegistry>>` via `Runtime::ipc_handle()`. A flush hook
registers/updates schema (functions, properties, signals); changing `target`
renames entries and detaches old subscriptions; `enabled: false` rejects
calls/subscriptions; destroying objects unregisters handlers and listeners.

Public `Runtime` API: `ipc_handle`, `ipc_sync`, typed `ipc_call`/`ipc_prop_get`,
`ipc_subscribe`/`ipc_subscribe_wait`/`ipc_unsubscribe`,
`ipc_connect_client`/`ipc_disconnect_client`/`ipc_take_events`, `ipc_stats`,
`ipc_handlers`, and the Unix-socket server (`start_ipc_server`,
`attach_ipc_server`, `shutdown_ipc_server`). Successful reloads bump the IPC
generation; `Kani ipc listen` clients automatically re-subscribe/reconnect
across generations while failed reloads preserve the old root and generation.

## Kabuto-minimum manifest helper

`Runtime::manifest()` scans the engine arena for `PanelWindow`,
`FloatingWindow` and `PopupWindow`, reads QML properties/groups and produces
`ManifestWindow { object, kind, type_name, role, id_name, spec }` where `spec`
is a `kani_shell::window::WindowSpec`. Roles derive from component names or
namespace. With default headless config, a full Kabuto `shell.qml` yields one
bar, dock, wallpaper and two corner strips per screen; the notch loads only
when `HandheldMode.enabled` and `HandheldMode.loaded` are true.

## Scope and remaining limitations

- Live Wayland surfaces, rendering, input, layer-shell and GPU composition live
  in `kani-wayland`, `kani-session`, `kani-host`, `kani-render` and
  `kani-engine`. Runtime window objects are models projected to
  `WindowSpec`/`PopupSpec`.
- Views render scrolled/clipped content with bridge-level delegate culling and
  basic Flickable drag/wheel/inertia, but QML still instantiates all delegates
  (no recycling pool); Controls/Widgets visuals are deterministic headless
  approximations, not a full Qt style engine.
- JS (`MiniJs`) covers generators, async/await with synchronous Promises,
  tagged templates, regex backreferences/groups/lookarounds, TZ-aware local
  Date, ordered Map/Set and enforced freeze/seal; `Proxy`/`Symbol`/dynamic
  `import` return explicit unsupported errors; optional `quickjs` is not
  exposed by this crate.
- Rendering/media gaps are documented in `docs/COMPATIBILITY.md` (SVG filters/
  luminance masks, some advanced effect kernels, heuristic QML TextMetrics,
  no hardware DMA-BUF video decode, `AudioInput` unsupported, runtime audio
  capture deterministic with optional CLI process sink in `kani-media`).
- Diagnostics and logs are intentional: unsupported Qt effects/features emit
  explicit diagnostics instead of silent stubs.

## Tests

```sh
cargo test -p qml-runtime -p kani-runtime -p kani-engine -p kani-host
```

The crate has headless tests for Quickshell core/reload/IPC/services/Wayland/
X11 hooks, Widgets/Controls/input, socket/parser IO, frame logs/reclaim,
Kabuto manifest loads (clean diagnostics when the reference checkout is
present), parser/cache fuzz, reload/leak and soak coverage. Tests use private
temp sockets/files and never touch the live session; optional buses, GPU
adapters, displays and FFmpeg are skipped or injected deterministically when
unavailable.
