# kani-dbus-services

Async `zbus` 5 clients and a `org.freedesktop.Notifications` server for the Kani
desktop services. The crate builds on the pure models in `kani-shell`:
the D-Bus transport lives here, while state machines and conversions stay
testable without a bus, display, compositor or audio server.

## Modules

| Module | Contents |
| --- | --- |
| `lib` | `connect_session()` / `connect_address()` connection helpers, blocking wrappers, `now_ms()`, shared `Error`/`Result` |
| `convert` | `zvariant::Value`/`OwnedValue` to `kani_shell::services::mpris::VariantValue` conversion, metadata/dictionary helpers |
| `mpris` | `MprisRegistry` pure state, `MprisService` watcher/control handle, `ZbusMprisTransport` + injectable `MprisCommandTransport`, `MprisRoot`/`MprisPlayer` zbus proxies, metadata extension (`xesam:albumArtist`), commands (`Play`, `Pause`, `PlayPause`, `Stop`, `Next`, `Previous`, `Seek`, `SetPosition`, `SetVolume`, `SetLoopStatus`, `SetShuffle`, `SetRate`, `OpenUri`, `Raise`, `Quit`) |
| `upower` | `UPowerState` / `UPowerService` root+device queries, `PropertiesChanged`/`DeviceAdded`/`DeviceRemoved` parsing, `PowerProfilesState`, `PowerProfilesEndpoint` detection (`net.hadess.PowerProfiles` and `org.freedesktop.UPower.PowerProfiles`), active profile setter |
| `notifications` | `NotificationHandler` pure in-memory server logic wrapping `kani_shell::services::notifications::NotificationServer`, `NotificationsInterface` zbus server object, `NotificationDaemon` lifecycle |

## Connection and API

No service opens a bus connection during construction. The caller establishes a
connection first:

```rust
use kani_dbus_services::{connect_session, MprisService, NotificationDaemon, UPowerService};

let connection = connect_session().await?;

let mpris = MprisService::new(connection.clone());
let events = mpris.refresh().await?; // list org.mpris.MediaPlayer2.* and load properties
mpris.execute("org.mpris.MediaPlayer2.spotify", &kani_dbus_services::MprisCommand::Play).await?;

let upower = UPowerService::new(connection.clone());
upower.refresh().await?;
upower.set_active_profile(kani_dbus_services::PowerProfile::PowerSaver).await?;

let daemon = NotificationDaemon::start(connection.clone()).await?; // explicit start(connection)
```

- `connect_session().await` reads the ambient session-bus environment;
  `connect_address("unix:path=...").await` connects to an explicit address.
  Blocking variants `connect_session_blocking` / `connect_address_blocking` use
  `zbus::block_on` and must not be called from inside an async context.
- `MprisService::new(connection)`, `UPowerService::new(connection)` and
  `NotificationDaemon::start(connection)` take an existing `zbus::Connection`.
  For offline command tests, `MprisService::with_transport(MockTransport)` uses
  the injectable `MprisCommandTransport` trait.
- `MprisService::watch` and `UPowerService::watch` are explicit async loops;
  `spawn_watch` spawns them detached on the connection's executor. The
  notification daemon registers its interface on the connection's object server
  and claims `org.freedesktop.Notifications` with `DoNotQueue` (never
  `ReplaceExisting`, so it cannot steal a live user daemon). Callers drive
  expiry from their event loop with `NotificationDaemon::expire(now_ms)` and
  can use `next_expiry_ms()` to schedule it.
- `NotificationDaemon` also exposes `reload(keep_on_reload)`,
  `dismiss`, `invoke_action`, `emit_activation_token`, `flush_signals` and
  `release`. `GetCapabilities`/`GetServerInformation`/`Notify`/
  `CloseNotification` are served by `NotificationsInterface`, emitting
  `NotificationClosed`, `ActionInvoked` and `ActivationToken`.

## Threading and executor requirements

- The crate uses zbus' default `async-io` backend and does not require a tokio
  runtime. Futures can be driven with `zbus::block_on` or any executor that can
  poll zbus futures (tokio is possible if the workspace enables `zbus/tokio`).
- `zbus::Connection` is `Clone + Send + Sync` and drives its own internal I/O
  thread/executor. `spawn_watch` and `NotificationsInterface` run on that
  executor; watcher callbacks must not block.
- Service handles share their pure state through `Arc<Mutex<...>>` with short
  synchronous critical sections. No mutex guard is held across an `.await`.
- `NotificationDaemon::start_blocking(connection)` is a blocking wrapper for
  synchronous hosts.

## Tests

```sh
cargo test -p kani-dbus-services
```

- Unit tests cover pure conversions, MPRIS registry/state injection and mocked
  command transport, UPower/PowerProfiles property parsing, and the in-memory
  notifications handler including `keepOnReload` semantics. They never open a
  D-Bus connection.
- `tests/isolated_bus.rs` contains optional integration tests against a private
  `dbus-daemon --session` started with `DBUS_SESSION_BUS_ADDRESS` removed and a
  socket under the OS temporary directory. They are skipped
  gracefully when `dbus-daemon` is not installed and never touch the live user
  session bus. The mock MPRIS player, mock UPower/PowerProfiles service and
  notification daemon round-trips run only in that isolated bus.

## Limitations

- **MPRIS**: `kani-shell`'s `MprisMetadata` does not carry `xesam:albumArtist`;
  this crate keeps it in `MprisMetadataExt` alongside the kani model. Missing
  properties are left at `kani-shell` defaults rather than invented; writable
  player properties other than loop/shuffle/rate/volume are not exposed.
  Watcher property updates rely on `PropertiesChanged` senders being mapped via
  `NameOwnerChanged`/`GetNameOwner`; unknown senders are ignored until the next
  refresh.
- **UPower/PowerProfiles**: `Holds` is parsed from structured `a{sv}`/`aa{sv}`
  payloads (including UPower's `ActiveProfileHolds` alias); health is UPower's
  `Capacity` field exposed through `kani_shell::services::upower::BatteryDevice`
  and `health_percentage()`. PowerProfiles endpoint probing checks the known
  bus names/paths and tolerates the service being absent. Setting a profile
  writes `ActiveProfile` through `org.freedesktop.DBus.Properties.Set`.
- **Notifications**: image-data byte arrays and inline-reply XDG hints are
  retained as `VariantValue::Other`/opaque hints because `VariantValue` has no
  byte-array variant. Expiry timers are caller-driven (no implicit timer task);
  `reload(false)` closes live notifications with the model's `Expired` reason.
  The daemon refuses to replace an existing owner of
  `org.freedesktop.Notifications`.
- **Connection errors**: transient service disappearance surfaces as
  `Error::Dbus`; callers are expected to reconnect/refresh on name-owner
  signals. No automatic reconnect or daemon-activation logic is implemented.
