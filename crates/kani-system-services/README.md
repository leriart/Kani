# kani-system-services

Production-oriented system service adapters for Kani that are missing from the
pure `kani-shell` models: a safe external PAM helper protocol, a zbus 5 polkit
authentication agent, brightness backends/service, and a clipboard/text
selection bridge contract.

The crate is headless and side-effect free at construction: it never links or
calls libpam in-process, never opens a D-Bus connection implicitly, never
spawns a helper, and never reads or writes real backlight devices unless the
caller explicitly connects/refreshes/sets. All tests run without a display,
audio, compositor, live session/system bus, PAM or backlight hardware.

## Modules

| Module | Contents |
| --- | --- |
| `codec` | Incremental 4-byte big-endian length-prefixed JSON framing (`FrameDecoder`, `encode_frame`, `FrameError`, 1 MiB default limit) shared by helper protocols. Handles partial reads and multiple frames per chunk. |
| `pam` | Wire protocol (`HostMessage`, `HelperMessage`, `PromptKind`, `PamResult`, `PamWireError`), pure `PamState` state machine (`PamEvent`, `PamPhase`), `PamTransport` trait, `MemoryPamTransport`, `ProcessPamTransport`, `PamConversation`. Re-exports kani-shell `PamError`/`PamPrompt`. |
| `polkit` | `AuthFlow`/`AuthFlowSnapshot` pure model, `PolkitIdentity`, `AuthRequest`, `PolkitSubject`, `PolkitAgentConfig`, pluggable `PolkitBackendFactory`/`PolkitAuthSession` (`PamPolkitBackendFactory`, `ScriptedPolkitBackend`), `AuthorityResponder` (`ZbusAuthorityResponder`), zbus `AuthenticationAgent` interface and `PolkitAgent::connect*`. |
| `brightness` | `BrightnessDevice`, `BrightnessKind`, `BrightnessBackend`, `BrightnessService` with change events/clamp/step, `MockBrightnessBackend`, `SysfsBackend` (`/sys/class/backlight`, root injectable), `DdcBackend` (explicit external tool path), pure parsers `parse_ddcutil_detect` and `parse_ddcutil_getvcp_brightness`. |
| `clipboard` | `TextSelectionBridge` trait, `MemoryTextSelectionBridge`, `ClipboardBridge` wrapping `kani_shell::ClipboardModel`, re-exported MIME constants and clipboard types. |
| `bin/kani-pam-helper` | Protocol-compatible reference helper with scripted modes (`success`, `echo`, `info_then_success`, `max_tries`, `start_failed`, `service_error`, `hang`, `malformed`, `oversized`, `partial`, `close`). It never loads libpam; it exists for protocol development and integration tests. |

## Connection and threading model

* **PAM**: `ProcessPamTransport::spawn*` explicitly starts an external helper
  with piped stdin/stdout. The child is owned by the transport and killed on
  `abort()`/`Drop`. One `kani-pam-reader` thread decodes stdout frames and
  forwards them over an `mpsc` channel; `PamConversation::next_event()` blocks
  the calling thread up to its timeout (30 s default) and drives the pure state
  machine. No thread is spawned by construction or pure state tests. Shells
  should own a `PamConversation` on a worker thread or poll with
  `try_next_event()`.
* **Polkit**: `PolkitAgent::connect(connection)` takes an existing
  `zbus::Connection` (use `connect_address` against an isolated bus in tests;
  never call it with the live bus in tests). It serves
  `org.freedesktop.PolicyKit1.AuthenticationAgent` at the configured path and
  calls `RegisterAuthenticationAgentWithOptions` (falling back to
  `RegisterAuthenticationAgent` on `UnknownMethod`). `BeginAuthentication`
  futures await an async oneshot until the worker completes the flow, matching
  the polkit protocol (the method stays pending while the dialog is open).
  A dedicated `kani-polkit-agent` worker thread owns queue/active flow, backend
  sessions and the `AuthorityResponder`; the D-Bus interface only forwards
  commands through an `mpsc` channel and updates a short-lived shared view.
  Host actions (`submit`, `cancel`, `select_identity`) and `next_event` are
  synchronous for the shell thread; the shared view is updated before events
  are published. `Drop` signals shutdown and waits briefly; call
  `unregister().await`/`unregister_blocking()` to unregister cleanly and join
  the worker.
* **Brightness**: synchronous by design. `SysfsBackend` reads/writes sysfs
  files; `DdcBackend` spawns the configured tool with a timeout and kills it
  on expiry; `BrightnessService` should be driven from a worker if the shell
  UI thread cannot block. Construction never scans devices.
* **Clipboard**: trait methods are synchronous and non-blocking; Wayland
  adapters queue protocol requests and feed selection events back through
  `sync_from_compositor`.

## PAM helper protocol

Frames are `4-byte BE length || UTF-8 JSON` (maximum 1 MiB). Host → helper:

```json
{"type":"start","version":1,"user":"alice","service":"login","config_dir":"/etc/pam.d"}
{"type":"response","value":"secret"}
{"type":"abort"}
```

Helper → host:

```json
{"type":"prompt","text":"Password: ","kind":"secret","is_error":false,"response_required":true}
{"type":"completed","result":"success"}
{"type":"error","error":{"kind":"start_failed","message":"..."}}
```

`PromptKind` is `echo` (visible response), `echo_off` or `secret` (hidden).
`PamResult` values are `success`, `failed`, `error`, `max_tries`, matching
Quickshell's `PamResult` (and the `PamResult::Error` completion emitted after a
fatal error). Wire errors map to kani-shell `PamError` (`StartFailed` →
`ServiceError`, `AuthFailed` → `AuthError`, conversation/transport failures →
`ConversationFailed`, `Aborted` → `Aborted`). Malformed, oversized, truncated,
closed or unexpected frames become `PamError::ConversationFailed` plus
`PamEvent::Completed(PamResult::Error)`; a helper that hangs past the timeout
is killed and reported the same way. Secret responses are never stored in
state and `RedactedHostMessage` hides them from debug output.

`ProcessPamTransport::spawn_command` accepts any executable speaking the
protocol. `KANI_PAM_HELPER` selects the helper path for the default polkit
backend (default `kani-pam-helper`), `KANI_PAM_SERVICE` overrides the PAM
service (default `polkit-1`).

## Polkit agent details

* Agent object interface: `org.freedesktop.PolicyKit1.AuthenticationAgent`
  at the configured path with `BeginAuthentication(action_id, message,
  icon_name, details, cookie, identities)` and `CancelAuthentication(cookie)`.
  Identities are deduplicated; only `unix-user`/`unix-group` are supported
  (others are filtered, matching Quickshell), and requests without supported
  identities fail immediately.
* Authority registration: `org.freedesktop.PolicyKit1.Authority` on
  `org.freedesktop.PolicyKit1` at `/org/freedesktop/PolicyKit1/Authority`;
  unregister calls `UnregisterAuthenticationAgent`.
* Flow mapping: `AuthFlow` mirrors Quickshell's `AuthFlow` properties
  (`message`, `iconName`/`icon_name`, `actionId`, `cookie`, `identities`,
  `selectedIdentity`, `isResponseRequired`, `inputPrompt`, `responseVisible`,
  `supplementaryMessage`, `supplementaryIsError`, `isCompleted`,
  `isSuccessful`, `isCancelled`, `failed`) and exposes `submit`,
  `select_identity(_index)`, `cancel`, event queue and
  `to_polkit_response()` mapping to `kani_shell`'s `PolkitResponse`.
  `AuthRequest::to_polkit_request()` maps to kani-shell `PolkitRequest`.
* Queueing/retries: requests are processed one at a time in arrival order;
  authentication failure sets `failed`, keeps the flow active and
  automatically starts a fresh backend session for the selected identity
  (Quickshell behaviour). Selecting another identity cancels the current
  session and starts a new one. User cancel completes with a polkit
  `Cancelled` error; daemon `CancelAuthentication` completes queued or active
  requests with `Cancelled` and emits `by_daemon = true`. Success first calls
  `AuthenticationAgentResponse2(uid, cookie, identity)` through the configured
  `AuthorityResponder`, then completes `BeginAuthentication`.
* Events: `RequestStarted`, `Prompt`, `Supplementary`, `FlowChanged`,
  `AuthenticationFailed`, `AuthenticationSucceeded`,
  `AuthenticationCancelled`, `AuthenticationError`, `QueueChanged`,
  `RegistrationChanged`.

## Brightness details

* `SysfsBackend` scans sorted directories under the injectable root, reads
  `brightness`, `max_brightness`, optional `actual_brightness` and
  `device/name` (falling back to the directory name). Permission/parse errors
  degrade to `readable = false`/`writable = false` without panicking; writes
  map `PermissionDenied` to `BrightnessError::PermissionDenied`, invalid IDs or
  path traversal to `NotFound`, and values above `max_brightness` to
  `InvalidValue`.
* `DdcBackend` runs `<tool> detect --brief`, then
  `getvcp 10 --brief --display N` for each display and
  `setvcp 10 <value> --display N` for writes (maximum validated against the
  last parsed VCP 10 max; defaults to 100 if unknown). Commands run with a 5 s
  default timeout, stderr is captured (truncated to 512 chars), and parser
  helpers are pure. A failing per-display `getvcp` yields an unreadable
  device instead of failing the whole scan.
* `BrightnessService` diffs refreshes into `DeviceAdded`/`DeviceRemoved`/
  `DeviceChanged` events, clamps raw values to `0..=max` and percentages to
  `0..=100`, rejects non-finite percentages/steps, and provides
  `set_percent`, `set_raw`, `step_percent`, `step_raw`, `drain_events`.
  The model `BrightnessDevice` exposes `percentage()` and
  `raw_from_percentage()`.

## Clipboard bridge

`kani-shell` owns the pure selection/history model (`ClipboardModel`). This
crate adds `TextSelectionBridge` (offer/clear/read), a deterministic
`MemoryTextSelectionBridge`, and `ClipboardBridge` with events
(`Changed`, `External`, `Cleared`). Real Wayland/X11 selection protocols
(`wl_data_device`, `wlr-data-control`, `ext-data-control`, X11 selections)
belong in `kani-wayland`; `kani-dbus-extra` also provides a command-channel
compositor bridge. There is no standard freedesktop D-Bus clipboard interface.

## Tests

```sh
cargo test -p kani-system-services
```

* Unit tests: framing/partial/malformed codec; PAM state machine (success,
  failure, max tries, cancel, abort, malformed, timeout, unexpected
  transitions); PAM memory transport; polkit flow/retries/selection/events;
  polkit worker queueing/cancel/responder failure; sysfs temporary fixtures
  (including read-only files and malformed entries); ddcutil parsers, fake
  script command construction and timeout; mock brightness service clamping,
  stepping and events; clipboard model/bridge events and error propagation.
* Integration tests: `tests/pam_process.rs` spawns the in-crate reference
  helper (`CARGO_BIN_EXE_kani-pam-helper`) for success/failure/max-tries,
  echo/info prompts, partial frames, malformed/oversized/closed streams,
  timeout/abort process termination and missing helper errors.
  `tests/polkit_bus.rs` spawns a private `dbus-daemon --session` with
  `DBUS_SESSION_BUS_ADDRESS` removed and skips cleanly if `dbus-daemon` is
  missing (`KANI_TEST_DBUS_DAEMON` overrides the path); it exercises
  registration, retry, queueing, user/daemon cancel and unregistration against
  a mock authority. Temporary files live under the OS temporary directory.

## Limitations

* **PAM helper**: this crate ships only a scripted reference helper that never
  loads libpam. A production deployment must provide an external helper linked
  against libpam (and `pam_start_confdir`/`pam_authenticate`/`pam_end` or
  equivalent) speaking the same JSON protocol; `kani-pam-helper` is explicitly
  a test/development stand-in and rejects/scripts according to its mode.
* **Polkit privileged response**: real polkit only permits uid 0 to call
  `AuthenticationAgentResponse2`. The default `ZbusAuthorityResponder` calls
  it directly (valid against mocks/custom authorities/development setups);
  production use requires a privileged helper/responder (for example
  `polkit-agent-helper-1`) or an injected `AuthorityResponder`. The agent
  always reports the response through the responder before returning success,
  so a rejected response is never treated as authorized.
* **Polkit identities**: passwd/group names are numeric fallbacks; no
  `/etc/passwd`/`/etc/group` lookup is performed in this pure layer.
* **DDC/CI**: relies on an external `ddcutil`-compatible tool; parsing covers
  `detect --brief` blocks and `VCP 10` brief responses, not every vendor
  output variant. `set_brightness` validates against the last known max
  (default 100) and returns an optimistic device state without a post-write
  `getvcp` verification.
* **Sysfs**: only `brightness`/`max_brightness`/`actual_brightness` are
  modeled; `bl_power`, device type and udev/permission mediation are out of
  scope. `writable` is a best-effort open probe and may be stale.
* **Clipboard**: no compositor implementation here; only trait/model/memory
  backend and tests.
* **Tests**: the isolated-bus suite is skipped when no `dbus-daemon` binary is
  installed; pure worker/flow tests still run headless.
