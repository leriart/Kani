# kani

Pure-Rust `Kani` binary and Quickshell-compatible CLI. It replaces the
old Qt/cxx-qt binary: no `libQt6*`, `libQRhi`, `cxx-qt`, `qs_*` or generated
C++. The CLI, process name `Kani`, instance layout and exit codes remain
Quickshell-compatible.

## Dependencies

Only pure workspace crates:

- `qml-syntax` + `qml-runtime` for parsing and loading QML (including the
  persistent AST disk cache).
- `kani-runtime` (Quickshell/Kabuto types, `Quickshell.screens`, `Variants`,
  native windows, manifest and `IpcRegistry`) and `kani-engine`
  (`ShellRuntime`, session-plan conversion and per-window scenes).
- `kani-session` + `kani-host` (`HeadlessShell` with `Session<EventLoop>`,
  multi-window `ShellHost` on Wayland and one wgpu `Renderer` per surface).
- `kani-render` + `kani-wayland` for surfaces and optional offscreen rendering.
- `libc` for `fork`/`setsid` (`-d`), `fcntl` locks and signals.

`build.rs` is pure Rust: it only embeds git revision, `rustc` version and
rustflags for `--version`; there is no C++, Qt headers, `qmake` or jemalloc
link requirement.

## Commands

- `--version` / `-V`: `Quickshell 0.3.2 (revision <git>, distributed by kani <ver>)`.
  `-v --version` adds build info (`rs` engine, `rustc`, flags, GPU/system,
  `KANI_*`/`QS_*` environment).
- `--help` / `-h` and per-subcommand help preserve CLI11 behaviour and exit
  codes (`106` required, `108` excluded, `109` extra, ...).
- `-p/--path`, `-c/--config`, `-m/--manifest`, `-n/--no-duplicate`,
  `-d/--daemonize`, `--no-color`, `--log-times`, `--log-rules`, `-v/--verbose`.
- `check` (and `--check` alias): scans the QML tree reachable from
  `shell.qml`, parses every file with `qml-syntax` and loads the root with
  `kani-runtime`. Prints `<path>:<line>:<col>: <error>`, a `Runtime plan: ...`
  summary when the manifest declares windows and `N files checked, M errors`;
  exits 1 on errors.
- `launch` (default) or `kani file.qml`: parses `//@ pragma`, applies only
  safe environment variables (no Qt env), and loads QML with `kani-runtime`.
  When `KANI_HEADLESS=1` or no `WAYLAND_DISPLAY` is present it builds a real
  `kani_session::Session<EventLoop>` with the manifest plan, runs deterministic
  QML ticks, prints `Configuration loaded: ... [rs headless]` and
  `Session: N windows, ...`, and optionally renders a window scene offscreen
  with `kani-render` (skipped cleanly without a GPU). A plain QML root without
  windows falls back to one 1280x720 `utility` window. With a real Wayland
  display it uses `kani-host::ShellHost` + `WaylandAdapter` to create all
  planned surfaces, open popups, render each window's isolated scene, tick
  QML, reload on shell file mtime changes, and shut down on close/Escape; any
  Wayland failure falls back to headless.
- `list` / `list --all` / `--json` / `--show-dead`: instance registry under
  `$XDG_RUNTIME_DIR/quickshell` (`fcntl` lock + `instance.info`), preserving
  text/JSON formats.
- `kill`: selects the instance and sends `SIGTERM`.
- `ipc show|call|wait|listen|prop get`: Unix-socket client at
  `by-id/<id>/ipc.sock` with the line protocol. `IpcHandler` is implemented and
  leak-safe in-process in `kani-runtime`, but the CLI socket transport is not
  wired to the live engine yet; commands return a clear error (exit 255).
- `log [FILE]`: reads the instance plain-text log or a supplied file
  (`-t`, `-f`, `--no-color`, `--log-times`).
- `errors`: groups warnings/errors from the instance log (`--static` runs
  `check`) using the existing normalize/owner/report model.
- `memory`, `frames`, `ui`: status commands that, when a config is selected
  (`-p`/`-c`), load the shell headlessly in-process and report real session
  counts (windows, popups, screens; `ui` lists role/screen/instance per
  window).

## Environment

- `KANI_ENGINE`: `rs` default. `qt` warns that it is unavailable in this build
  and uses `rs`; unknown values warn and use `rs`.
- `KANI_HEADLESS=1`: force headless mode even with a Wayland display.
- `KANI_TICKS=N`: deterministic headless smoke ticks (default 3).
- `KANI_QML_CACHE`: `0`/`false` disables the persistent AST cache; `1` enables
  it (default in the CLI) or a value sets a custom cache directory;
  `KANI_QML_CACHE_DIR` overrides the directory (default
  `$XDG_CACHE_HOME/kani/qml-cache`).
- Legacy/compat: `KANI_ENV_OVERRIDE`, `KANI_GPU_VENDOR`, `QSRS_*` aliases,
  `QS_APP_ID`, `QS_ICON_THEME`, `QS_CONFIG_PATH`, `QS_CONFIG_NAME`,
  `QS_MANIFEST`.
- `//@ pragma Env/DefaultEnv/AppId/ShellId/...` follow Quickshell parsing;
  `apply_env` applies only `Env`/`DefaultEnv` and `KANI_ENV_OVERRIDE`. Qt-only
  pragmas are accepted and ignored (WebEngine prints a notice).

## Tests

```sh
cargo test -p kani          # unit + isolated CLI/headless launch tests
cargo build -p kani --release
sh scripts/check-no-qt.sh target/release/Kani
sh scripts/test.sh          # workspace tests + no-Qt check + headless smoke (77 = skip)
```

`tests/cli.rs` runs the binary with temporary `HOME`/`XDG_*`,
`KANI_HEADLESS=1` and no Wayland/D-Bus variables; it never touches the live
session. `scripts/check-no-qt.sh` verifies manifests/lock and `ldd` output.

## Current limits

- `Kani ipc` socket transport is not connected to the live `IpcRegistry` yet;
  the in-process registry and QML `IpcHandler` lifecycle are implemented and
  tested in `kani-runtime`.
- `memory`/`frames`/`ui` report real in-process session counts but are not a
  live frame meter or visual-tree inspector.
- The live Wayland multi-window path (`ShellHost`) is compile-checked in this
  environment (no compositor in tests); live popups/reload are not E2E tested.
- Offscreen headless rendering covers one window (max 256 px); full multi-window
  offscreen rendering is not part of the CLI smoke.
- Qt-only options/pragmas are ignored; there is no jemalloc/auto-reclaim (the
  `KANI_AUTO_RECLAIM*` variables are accepted but inert).

## License

AGPL-3.0-only. See root `LICENSE` and `NOTICE`.
