<div align="center">

<img src="assets/kani-logo.svg" alt="Kani logo: seal with the kanji 蟹 (crab)" width="128">

# Kani (蟹)

**Pure-Rust desktop runtime for QML shells**

[![License AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue?style=flat-square)](LICENSE)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-orange?style=flat-square)](Cargo.toml)
[![wgpu](https://img.shields.io/badge/render-wgpu-6f42c1?style=flat-square)](https://wgpu.rs)
[![Native Wayland](https://img.shields.io/badge/Wayland-native-16a34a?style=flat-square)](https://wayland.freedesktop.org)
[![No Qt](https://img.shields.io/badge/Qt-none-critical?style=flat-square)](#architecture)

[**English**](README.md) · [Español](README.es.md)

[Highlights](#highlights) · [Architecture](#architecture) · [Build](#build) · [Usage](#usage) · [Compatibility](#compatibility) · [License](#license)

</div>

---

**Kani** runs QML desktop shells with a Rust binary (`Kani`) that keeps the **Quickshell 0.3.2 API**: same QML, same CLI and same IPC. The entire engine — QML/QuickJS parser and runtime, **wgpu** scene and renderer, Wayland client, desktop services and shell host — is pure Rust: **no Qt, no cxx-qt, no QRhi and no Qt bundle**. The reference client is [**Kabuto Shell**](https://github.com/leriart/kabuto-shell).

## Highlights

| | |
| --- | --- |
| **Pure Rust, zero Qt** | `Kani` links only the system libc/libm/libgcc. No `libQt6*`, `libQRhi`, `cxx-qt`, QML plugins or bundled Qt. |
| **Real QML/JavaScript** | Own QML parser (`qml-syntax`), reactive runtime with QuickJS (`qml-runtime`), imports/`qmldir`/`root:`/`qs.*`, singletons, inline components, `Loader`/`Repeater`/`ListModel`, eased animations and layouts. |
| **wgpu renderer** | Item scene, rectangles, gradients, swash text, images/SVG/icons, `QtQuick.Shapes`, `MultiEffect`/blur/shadow, WGSL `ShaderEffect`, RGBA video and recycled offscreen layers. |
| **Native Wayland** | Own `wayland-client` stack: `zwlr-layer-shell-v1`, xdg-shell/popups, DPR/fractional scale, multi-monitor, input masks, session lock, screencopy, idle inhibitors, background-effect and Hyprland protocols. |
| **Multi-window session** | `kani-session` and `kani-host` plan and render bar, dock, wallpaper, visualizer, corners, notch and popups per output, with reload/recycling and KWin-style rules. |
| **Desktop services** | MPRIS, UPower/PowerProfiles, freedesktop notifications, StatusNotifier/DBusMenu tray, BlueZ, NetworkManager, polkit, PAM, PipeWire, greetd and `DesktopEntries`. |
| **Quickshell QML** | `Quickshell` singleton, `ShellRoot`, `ShellScreen`, `Variants`, `Scope`, `LazyLoader`, `PersistentProperties`, `BoundComponent`, `Region`, `PopupAnchor`, `FileView`/`JsonAdapter`/`Process`/`SocketServer`/`IpcHandler`, `ObjectModel`/`ScriptModel`, etc. |
| **Quickshell CLI compatible** | Same CLI (`-p/-c/-m`, `check`, `log`, `list`, `kill`, `ipc`, `--version`), exit codes, XDG instance paths and `KANI_*`/`QS_*` variables. |

## Architecture

```
QML (.qml / .js / qmldir)
  │
  ▼
qml-syntax ── pure-Rust QML parser
  │
  ▼
qml-runtime + kani-runtime ── objects, reactive bindings, QuickJS,
  │                             Quickshell & QML services, reload
  ├─ kani-quick ── items, anchors, layouts, text, input, animations
  ├─ kani-render + kani-canvas ── wgpu, text, shapes, effects, video, Canvas 2D
  ├─ kani-media ── FFmpeg CLI + image/GIF/APNG backends
  ├─ kani-wayland + kani-session ── layer-shell, xdg, multi-monitor, DPR
  ├─ kani-host + kani-engine + kani-sdk ── windows, scenes, frames and library mode
  ├─ kani-shell + kani-dbus-services + kani-dbus-extra
  ├─ kani-wm + kani-system-services ── unified WindowManager, PAM/polkit/brightness
  └─ kani ── `Kani` binary: CLI, instances, config, IPC, bundle
```

| Crate | Responsibility |
| --- | --- |
| `qml-syntax` | QML declarative parser (public AST, line/column errors, Kani+Kabuto corpus). |
| `qml-runtime` | Object model, reactive bindings, JS (`MiniJs` + optional QuickJS), imports, containers, headless layouts, animations. |
| `kani-runtime` | Native Quickshell/Quickshell.\* and QML service objects on top of `qml-runtime`. |
| `kani-quick` | QtQuick core: item tree, anchors, layouts, text measurement, input/handlers, animations, states/transitions. |
| `kani-render` | **wgpu 27** scene and renderer: rects, text, images, Shapes, gradients, effects, WGSL shaders, video, stats. |
| `kani-canvas` | Canvas 2D (recorded JS API + tiny-skia rasterizer) for `Canvas`. |
| `kani-media` | Qt-free media backend: FFmpeg CLI, image/GIF/APNG, `MediaHub` with refcount/cache. |
| `kani-wayland` | Pure Wayland client: layer-shell, xdg-shell, popups, outputs, DPR, protocols; `SurfaceHandle`. |
| `kani-session` | Headless per-role/output window planner, reload, hotplug, Game Mode/fullscreen, Kabuto profile. |
| `kani-host` | Joins Wayland session + surfaces + per-window wgpu renderers and frame loop. |
| `kani-engine` | QML → wgpu scene bridge (`QmlDocument`), enum preprocessing, headless harness. |
| `kani-shell` | Window models, pure IO (`FileView`, `Process`, sockets, IPC), services and media contracts. |
| `kani-dbus-services` | Real zbus clients/server: MPRIS, UPower/PowerProfiles, notifications. |
| `kani-dbus-extra` | D-Bus adapters for tray/DBusMenu, NetworkManager, BlueZ and clipboard. |
| `kani-wm` | Unified `Quickshell.WindowManager` with Hyprland, Sway/i3, Niri, ext-workspace and static providers. |
| `kani-system-services` | Safe subprocess PAM, polkit agent and sysfs/DDC brightness with injectable backends. |
| `kani-sdk` | LibQuickshell-style library mode: lifecycle, load/reload, native hooks, IPC and assets. |
| `kani-conformance` | Quickshell API inventory, corpus, headless smoke tests, JSON oracle, soak/leaks, metrics/regressions. |
| `kani-bench` | Reproducible headless benchmark harness (parse, cache startup, async Loader, wgpu render, memory bounds, footprint). |
| `kani` | `Kani` binary and compatible CLI (XDG config, instances, logs, check, headless/Wayland launch). |

Reference documentation:

- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — workspace layout, runtime pipeline, lifecycle and rendering stack.
- [`docs/COMPATIBILITY.md`](docs/COMPATIBILITY.md) — Quickshell 0.3.2 surface, QML/QtQuick coverage and explicit limits.
- [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md) — methodology, measured results, JSON schema and comparisons.
- [`docs/es/ARCHITECTURE.md`](docs/es/ARCHITECTURE.md), [`docs/es/COMPATIBILITY.md`](docs/es/COMPATIBILITY.md) and [`docs/es/BENCHMARKS.md`](docs/es/BENCHMARKS.md) — Spanish summaries.
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — contributor guidelines, workspace layout and headless test rules.

## Performance and comparisons

Measured with the reproducible headless harness [`kani-bench`](crates/kani-bench/README.md) in release mode (`--runs 3 --frames 30`, AMD Ryzen 7 5700G, 16 threads, 15.5 GiB RAM, NVIDIA GTX 1050 Ti Vulkan / driver 580.196.11). Reproduce with `sh scripts/bench.sh`; full methodology, environment and JSON schema are in [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md).

| Benchmark | Result |
| --- | --- |
| QML parse throughput | 327 files / 3.56 MB in 34.0 ms (~99.9 MB/s), 0 failures (134 Kani + 193 Kabuto) |
| Startup with AST disk cache | `theme/SpectrumFeed.qml` 1.392 ms cold / 1.096 ms warm (0 parses); full Kabuto `shell.qml` 1.68 s cold / 1.42 s warm (2,236 objects, 8,759 bindings, 93 timers) |
| Async `Loader` time-slicing | 64 children: budget 1 = 66 ticks, budget 4 = 17, budget 16 = 5 (max objects/tick strictly bounded); sync blocks in 1 tick |
| Offscreen wgpu renderer | 1280x720, 57 nodes: 1.227 ms/frame steady (815 FPS), 18.63 ms first frame, 16 draw calls, 11 textures, 39.0 MB estimated VRAM |
| Cache bounds and reclaim | Hidden reclaim frees 35.5 MB of cached glyph/atlas/image/texture/layer-pool memory; tight budgets hold (`within_limits: true`, glyph cache and image LRU evict as configured) |
| Binary footprint | `Kani` release binary 10.02 MiB, 5 system dependencies (`libc`, `libm`, `libgcc_s`, `ld-linux`, vdso), no Qt/QRhi |

### Live Kabuto Shell comparison (measured)

Real-session check in an isolated virtual Wayland session (`kwin_wayland --virtual`, 2 x 1920x1080, Qt scale 1.25, private session bus, copied Kabuto config/cache, 8 s `/proc` window sampled every 0.5 s with `kabuto-shell/scripts/bench-kani.py`). Both runtimes loaded the same Kabuto Shell checkout and 4K H.264 video-wallpaper configuration.

| Metric | Quickshell 0.3.2 (original C++) | Kani 0.1.1 (pure Rust) |
| --- | ---: | ---: |
| Startup to `Configuration Loaded` | 1.98 s | 8.57 s |
| RSS mean / max | 1637 / 1930 MiB | 741 / 742 MiB |
| PSS mean | 1514 MiB | 691 MiB |
| Private RSS (last sample) | 1764 MiB | 665 MiB |
| Threads | 121 | 13 |
| CPU (one core, 8 s window) | 47.2% | 9.3% |
| Open media FDs | 4 | 0 |
| Rendered output | full Kabuto UI (bars, dock, video wallpaper) | bars, dock, screen corners and labels visible; video wallpaper/visualizer frames still incomplete |

This run validates the shared GPU context (`GpuShared`), full QtQuick anchor/line/layout/text implicit sizing, async `Process`/collector streaming and idle-frame gating: memory and CPU are now well below Quickshell, while cold startup is still limited by QML/JS loading and video-frame delivery remains to be wired. The headless table above is the reproducible benchmark baseline; details and the historical Qt baseline are in [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md).

## Install

Prebuilt Linux x86_64 release bundles are published on GitHub Releases. Install or upgrade without root:

```sh
curl -fsSL https://raw.githubusercontent.com/leriart/Kani/main/scripts/install.sh | sh
```

The installer places the bundle under `${XDG_DATA_HOME:-$HOME/.local/share}/kani`, links `Kani` into `~/.local/bin`, verifies the SHA-256 checksum and prints a PATH hint. Use `--version`, `--prefix`, `--bin-dir`, `--dry-run`, `--yes`, or `--uninstall` (with optional `--purge` to remove user config/cache/state).

## Build

Minimum dependencies: `cargo`/`rustc` (Rust 2024), `git`, `tar`, `gzip`, `sha256sum`; optional `ffmpeg`/`ffprobe` for video and `ldd` for verification. No Qt, CMake or private headers are required.

```sh
# development binary
cargo build --release -p kani
target/release/Kani --version

# full test suite (headless, no display/audio/compositor/session bus)
cargo test --workspace

# test script + no-Qt check + isolated QML smoke
sh scripts/test.sh

# reproducible bundle in dist/ (bin/Kani + licenses/NOTICE/assets + SHA-256 checksums)
sh scripts/bundle.sh dist
```

The resulting bundle (`dist/kani-<version>-x86_64.tar.gz`, `.sha256` and `SHA256SUMS`) is self-contained for Kani itself and links only system libraries. `scripts/check-no-qt.sh [BINARY]` verifies the workspace, `Cargo.lock` and binary carry no Qt/QRhi/cxx-qt.

## Usage

| Command | Effect |
| --- | --- |
| `Kani -p /path/to/shell` | Launch the shell (Wayland window when a display exists; headless smoke otherwise) |
| `Kani -c name` | Launch `~/.config/quickshell/<name>/shell.qml` |
| `Kani -p /path/to/shell -d` | Launch in background (`--daemonize`) |
| `Kani -p /path/to/shell check` | Parse/validate all reachable QML without launching |
| `Kani list [-a] [-j]` | List live instances (`$XDG_RUNTIME_DIR/quickshell`) |
| `Kani kill [-i id] [-p pid]` | Stop an instance |
| `Kani log [file] [-t N] [-f]` | Read an instance log |
| `Kani ipc show\|call\|wait\|listen\|prop get` | Instance IPC over Unix socket |
| `Kani memory` · `Kani frames` · `Kani ui` | Instance diagnostics |
| `Kani paths` · `Kani self path` | Show binary, install, launcher, config, data and cache paths |
| `Kani doctor` | Report version, executable, Qt-free/ldd summary, XDG dirs and Wayland availability |
| `Kani self uninstall [--yes] [--purge] [--dry-run]` | Remove an installed bundle and launcher (alias: `Kani uninstall`); keeps user config unless `--purge` |

| Variable | Values | Effect |
| --- | --- | --- |
| `KANI_ENGINE` | `rs` (default) | Rust engine; `qt` warns and falls back to `rs` in this build |
| `KANI_HEADLESS` | `1` | Force load/ticks headless without opening a window |
| `KANI_TICKS` | integer (3) | Deterministic headless smoke ticks |
| `KANI_ENV_OVERRIDE` | `K=V ...` | Override shell environment |
| `KANI_GPU_VENDOR` | `0x10de`, `0x1002`, ... | Force GPU probe vendor |
| `QS_APP_ID`, `QS_ICON_THEME`, `QS_CONFIG_PATH`, `QS_CONFIG_NAME`, `QS_MANIFEST` | text | Quickshell compatibility |
| `QS_*` / `KANI_*` | see `Kani --help` and docs | Legacy aliases/options |

`//@ pragma` lines (`Env`, `DefaultEnv`, `AppId`, `ShellId`, `DataDir`, `StateDir`, `CacheDir`, `IconTheme`, `DropExpensiveFonts`, `Internal`, etc.) follow Quickshell semantics.

## Compatibility

Kani tracks the **Quickshell 0.3.2 API** (types/properties/signals, attached objects, reload and CLI/IPC) and covers the QtQuick/QML contract real shells rely on. See [`docs/COMPATIBILITY.md`](docs/COMPATIBILITY.md) for the detailed surface and status. Optional Qt modules (Controls, Dialogs, Kirigami/Plasma, WebEngine, etc.) are outside the pure core and explicitly scoped there.

All tests run headless and isolated: no display, audio, Wayland compositor, real session bus or writes outside temporary directories. Service tests needing D-Bus use an isolated bus when `dbus-daemon` is available and skip cleanly otherwise.

## License

**AGPL-3.0-only** (see [`LICENSE`](LICENSE)). Kani is an independent project descended from `qs-rs` (snowarch/Hikari) and carries Quickshell semantics (outfoxxed); provenance, license conversion and attributions (including the MIT `qmlrs` parser seed) are in [`NOTICE`](NOTICE). The **Kani** name, 蟹 kanji and [`assets/`](assets/) logo are original project identity.

<div align="center">
<sub>RUST // QUICKJS // WGPU // WAYLAND // AGPL-3.0</sub>
</div>
