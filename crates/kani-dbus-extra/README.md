# kani-dbus-extra

Real D-Bus adapters for the Kani desktop shell, layered on top of the pure
models in `kani-shell`:

| Module | D-Bus interfaces | kani-shell model |
| --- | --- | --- |
| `tray` | `org.kde.StatusNotifierWatcher`, `org.kde.StatusNotifierItem`, `com.canonical.dbusmenu` | `SystemTrayModel`, `DbusMenuModel` |
| `network` | `org.freedesktop.NetworkManager` (root, Device, Device.Wireless, Device.Wired, AccessPoint, Connection.Active, Settings, Settings.Connection, IP4Config) | `NetworkManagerModel` + `WifiNetwork`/`WifiDevice`/`NetworkDevice`/`NMSettings` |
| `bluetooth` | `org.bluez` (`ObjectManager`, `Adapter1`, `Device1`, `Battery1`, `AgentManager1`, `Agent1`) | `BluetoothModel` + `DeviceMeta`/state |
| `clipboard` | injected compositor bridge (command channel); no standard D-Bus clipboard | `ClipboardModel` + history/search |

Supporting modules:

* `bus` — explicit connection entry points (`connect_session`,
  `connect_system`, `connect_address`) and `Properties.Get/Set/GetAll` helpers.
* `value` — `PropValue`/`PropMap`, an owned, bus-independent value tree used
  by every pure mapping function and test.
* `error` — `DbusExtraError` (`Zbus`, `InvalidProperty`, `InvalidState`,
  `NotFound`, `Unsupported`, `Backend`) and `Result<T>`.
* `pump` (private) — background signal pump and event channel.

## Connection and threading model

No service connects to the live session/system bus implicitly at construction:

* `*Service::new(connection)` takes an already-created
  `zbus::blocking::Connection` and performs **no synchronous D-Bus method
  call**; it only starts the background signal pump on that connection.
* `*Service::connect_session()`, `*Service::connect_address(addr)` (and
  `BluetoothService::connect_system()`) are explicit conveniences that call
  `bus::connect_session/system/address` first.
* `*Service::refresh()` / `TrayService::initialize()` load the initial state
  using blocking calls on the caller thread.

Each service owns **one named background thread** running an `async-io`
executor (`pump.rs`). The thread subscribes to the needed match-rule signal
streams, decodes messages into small owned events and forwards them over a
`std::sync::mpsc` channel. Callers drain events with `tick()` on their own
thread (typically the shell/QML thread), so all model mutation and event
handling stay single-threaded and deterministic:

```rust
use kani_dbus_extra::{connect_session, tray::TrayService};

let conn = connect_session()?;
let mut tray = TrayService::new(conn);
tray.initialize()?; // registers host + fetches items (blocking)
loop {
    for event in tray.tick() {
        // update QML-facing state
        let _ = event;
    }
    // call tray.activate(...), tray.menu_click(...), etc. as needed
    # break;
}
# Ok::<(), kani_dbus_extra::DbusExtraError>(())
```

* `Drop` for a service raises the pump stop flag and joins its thread; the
  signal loop wakes at least every 100 ms even on a silent bus.
* Explicit methods (`activate`, `connect_with_psk`, `pair`, ...) issue
  blocking zbus calls on the **caller** thread and return `Result`; do not call
  them from the pump thread. `tick()` itself never blocks on the bus, but
  some event handlers reload properties with blocking calls, so keep ticks on
  a thread that may tolerate a short D-Bus round trip.
* Non-fatal pump/handler errors are stored in `last_error()`/
  `take_last_error()` so one failed refresh does not discard already decoded
  events.

## Tray / DBusMenu details

* Watcher host registration (`RegisterStatusNotifierHost`) is best effort;
  `refresh()` reads `RegisteredStatusNotifierItems` and resolves
  `busName/path` (or bare `busName`, defaulting to `/StatusNotifierItem`).
* Item `GetAll` properties map `Id`, `Title`, `Status`, `Category`,
  `IconName`, `AttentionIconName`, `OverlayIconName`, `ToolTip`, `Menu` and
  `ItemIsMenu` into `StatusNotifierItem`. `NewTitle`/`NewIcon`/`NewToolTip`/
  `NewMenu`/... trigger a property refresh; `NewStatus` updates status
  directly.
* `Activate`, `SecondaryActivate`, `ContextMenu` and `Scroll` are proxied
  with `org.kde.StatusNotifierItem`. `activate_with_token` /
  `context_menu(..., token)` forward an optional XDG activation token through
  an optional `ActivateWithToken(x y s)` extension call and fall back cleanly
  when the item does not implement it.
* DBusMenu layouts are fetched with `GetLayout(0, -1, [])`, converted from
  `(ia{sv}av)` into kani-shell `MenuItem`s (mnemonics stripped for display),
  and updated by `LayoutUpdated` (full refetch) and
  `ItemsPropertiesUpdated` (incremental patch). `AboutToShow`/`AboutToClose`/
  `Event` are sent through `DbusMenuClient`, which implements
  `kani_shell::services::DbusMenuBackend`; clicking a checkable item toggles
  the local model and sends `clicked`.
* Pure helpers `parse_layout`, `diff_menu`, `apply_menu_diff`,
  `apply_properties_updated` are covered by bus-free tests.

Limitations: icon pixmaps (`IconPixmap`/`ToolTip` pixmaps) and icon theme
paths are not rasterized here (only icon names are modeled); two items with
the same `Id` collide in `SystemTrayModel`; vanished owners are removed via
watcher `StatusNotifierItemUnregistered` (there is no extra
`NameOwnerChanged` subscription); `ActivateWithToken` is an optional
extension and its exact naming may vary between trays.

## NetworkManager details

* Root properties map to `NetworkManagerRoot` (version, state, connectivity,
  networking/wifi flags, device/active-connection paths). Devices map to
  `NetworkDevice` (`DeviceType`, state, active connection, IPv4 address) with
  optional `WifiDevice`/`WifiNetwork` or `WiredDevice` details.
* Active connections map into `NetworkManagerModel` (`NetworkConnection`,
  `ConnectionState`, events) while `NMSettings` exposes configured connection
  profiles from `Settings.Connection.GetSettings`.
* AP security is classified from `Flags`/`WpaFlags`/`RsnFlags` into
  `WifiSecurityType::{Open, Wep, WpaPsk, Wpa2Psk, Wpa3Sae, Enterprise}`.
* Signals: `StateChanged`, `DeviceAdded/Removed`, `AccessPointAdded/Removed`,
  `NewConnection`, `ConnectionRemoved`, `Settings.Connection.Updated/Removed`
  and `PropertiesChanged` for the NM interfaces/paths.
* Explicit methods: `enable_wifi`/`set_wireless_enabled`,
  `set_networking_enabled`, `check_connectivity`, `connect`,
  `disconnect`, `connect_with_psk`, `request_scan`, `add_wifi_connection`,
  `delete_connection`, `apply_action`.

`connect_with_psk` builds explicit `a{sa{sv}}` settings (`connection`,
`802-11-wireless`, optional `802-11-wireless-security` with `key-mgmt`
`wpa-psk`/`sae`, `ipv4`, `ipv6`) and calls
`AddAndActivateConnection(settings, device, access_point)`. Building the
settings has no side effects; only that method call (or another explicit
method) touches the live network. `add_wifi_connection` only adds a profile
without activating it.

Limitations: no VPN/secret storage UI, no Settings.Connection.Update
serialization (read/delete only), WPA-Enterprise credentials are not
generated, OWE is classified with WPA3-SAE, and `apply_action(Activate)`
chooses a matching device heuristically.

## Bluetooth / BlueZ details

* `ObjectManager.GetManagedObjects` plus `InterfacesAdded`/`InterfacesRemoved`
  and `PropertiesChanged` populate `BluetoothModel<BlueZBackend>` (adapters,
  devices, battery percentage, RSSI) and `DeviceMeta` (`Bonded`,
  `WakeAllowed`, `ServicesResolved`, pairing flags).
* `BlueZBackend` implements kani-shell's `BluetoothBackend` for
  `SetPowered`, `StartDiscovery`, `StopDiscovery`, `Connect`, `Disconnect`,
  `Pair` and `RemoveDevice`.
* Service methods: `set_powered`, `start_discovery`, `stop_discovery`,
  `set_discoverable`, `set_pairable`, `connect`, `disconnect`, `pair`,
  `cancel_pair`, `trust`, `forget`, `register_agent`/
  `register_agent_with_capability`, `unregister_agent`,
  `set_discovery_filter`.
* `PairingAgent` is a minimal `org.bluez.Agent1` object auto-accepting pairing
  (`NoInputNoOutput`) registered at `/org/kani/bluez/agent`.
* `device_state()` derives `Pairing`/`PairingFailed`/`Connected`/
  `Disconnected`/`Unknown`.

Limitations: BlueZ has no device state property, so state is inferred;
profile connect/disconnect calls are exposed on the proxy but not tracked in
`BluetoothModel`; agent is non-interactive by design; no persistent trust
policy beyond `Trusted`.

## Clipboard details

`ClipboardService` wraps `kani_shell::services::clipboard::ClipboardModel`
with a bounded, mutable history (`remove_history`, `clear_history`,
`search_history`, `restore_history_entry`) and a `ChannelClipboardBackend`
that emits `ClipboardCommand::{Offer, Clear, RequestRead, InjectPaste}` to a
compositor driver thread. Content from the compositor is fed back with
`sync_from_compositor` without re-offering it.

There is no standardized freedesktop D-Bus clipboard interface, and the
portal does not expose clipboard contents. Real Wayland data-device /
`wlr-data-control` / X11 selection integration is therefore deferred to
`kani-wayland`; the `CompositorClipboard` trait and
`UnsupportedCompositorClipboard` stub document that boundary.

## Tests

```sh
cargo test -p kani-dbus-extra
```

All mapping/property/security/signal/diff/history tests are pure and require
no bus, display, audio server or compositor. `tests/isolated_bus.rs` looks for
`dbus-daemon`, starts a private session bus with a temporary socket and skips
cleanly when the daemon is not installed. No test connects to the live
session or system bus.
