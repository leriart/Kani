# kani-shell

Pure-Rust desktop shell API types, Quickshell.Io primitives and service models
for the Kani engine. This crate contains **no Qt, cxx, wgpu, Wayland or audio
library**: it is the headless contract layer that QML bindings, the renderer
and the future Wayland/D-Bus adapters build on.

## Modules

| Module | Contents |
| --- | --- |
| `window` | `PanelWindow`, `FloatingWindow`, `PopupWindow`, `Variants`, `ShellRoot`, `ShellModel`; plain `WindowSpec`/`PopupSpec` platform conversion (`to_spec()`) |
| `io::fileview` | `FileView` (path/text/data/reload/poll/adapter) with injectable `FileSystem` and clock timestamps; `FileError`, `FileAdapter`, `JsonAdapter` |
| `io::process` | `Process` spawn with controlled environment/cwd, stdout/stderr capture, exit code, running state, restart and SIGTERM |
| `io::raw_levels` | `RawLevels` (exact port of the pure 16-bit cava normalizer from `quickshell-io`) and `RawLevelSource` start/restart state machine |
| `io::ipc` | `IpcHandler`, `IpcRegistry`, `IpcRequest` validation/dispatch and handler `describe()` |
| `services::mpris` | `MprisPlayerModel`, `MprisMetadata`, `MprisService`, injectable `MprisTransport`, zbus 5 `MprisPlayerProxy` contract |
| `services::notifications` | `NotificationServer` in-memory store (`notify`/replace/close/expire/actions) with injectable `NotificationTransport` |
| `services::upower` | `UPowerModel` + `BatteryDevice` aggregation |
| `services::pipewire` | `PipeWireModel` audio nodes, volume/mute/default sink with injectable `PipeWireBackend` |
| `services::systemtray` | `StatusNotifierItem` registry and events |
| `services::dbusmenu` | `MenuItem` tree, click/toggle handling and layout rows |
| `services::bluetooth` | BlueZ `BluetoothAdapter`/`BluetoothDevice` model with injectable backend |
| `services::network` | NetworkManager `NetworkConnection` model and queued `NetworkAction`s |
| `services::polkit_pam` | Injectable `PolkitAgent` and `PamAuthenticator`/`PamConversation` contracts with mocks |
| `services::clipboard` | `ClipboardModel` selections, MIME payloads, bounded history and `ClipboardBackend` |
| `media` | `MediaBackend`/`VideoFrameSource` transport + frame interfaces and deterministic `TestMediaBackend` |
| `register` | `register_types(&mut TypeRegistry)` and `register_engine_types(&mut Engine)` for all QML-facing types |

## Design notes and known limitations

- **Window types** compile to plain `WindowSpec`/`PopupSpec` structs so
  `kani-wayland` can consume them without sharing types. No Wayland connection
  or platform surface is created here.
- **FileView** polling is driven by the caller (`poll(now_ms)`); OS inotify
  notifications are not implemented (the future platform layer can call
  `poll` from a watcher or feed changes). `JsonAdapter` currently validates
  UTF-8 and passes text through; structured JSON parsing belongs to QML/JS.
- **Process** spawns real local commands (tests use harmless `sh -c` snippets);
  stdin writing is not exposed yet, and Unix `SIGTERM` is sent through libc
  `kill` only on Unix targets.
- **RawLevelSource** is the pure state machine + parser; no cava subprocess is
  spawned. The future platform layer spawns cava with
  `cava_stdout_config()` and feeds stdout bytes into `feed()`.
- **MPRIS**: the zbus 5 proxy trait compiles against
  `org.mpris.MediaPlayer2.Player`; no session-bus connection is opened and no
  signal watcher is installed. `MprisTransport` is the injection point for the
  zbus client adapter.
- **Notifications**: `NotificationServer` owns ids/store/expiry/action/close
  semantics and emits through `NotificationTransport`. The zbus interface
  serving `org.freedesktop.Notifications` is a documented adapter stub.
- **Other services** (UPower, PipeWire, tray, DBusMenu, Bluetooth,
  NetworkManager, polkit/PAM, clipboard) are pure models with injectable
  backends; real system-bus/PipeWire/PAM clients are future adapter work.
- **Media**: `TestMediaBackend` generates deterministic RGBA frames and
  transport state; FFmpeg/GStreamer backends are not linked. See the
  `media` module docs for the future backend contract.

## Tests

```sh
cargo test -p kani-shell
```

Tests are headless: no session bus, audio server, display, compositor,
`systemctl` or `Kani` invocation. `Process` tests execute small `sh -c` commands.
