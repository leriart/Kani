# Benchmarks

`kani-bench` is the reproducible **headless** benchmark harness for the
pure-Rust Kani engine (`qml-syntax`, `qml-runtime`, `kani-runtime`,
`kani-render` and the `Kani` binary). It measures parser throughput, cold
vs warm QML cache startup, async `Loader` time-slicing, headless wgpu
rendering, renderer cache bounds/reclaim/soak and binary/source footprint.

All benchmark runs are headless: no display, audio, compositor, session bus or
user-session writes. Temporary cache/source trees live under `TMPDIR` and are
removed after each run. Missing Kabuto Shell checkouts and wgpu adapters skip
cleanly. The harness emits deterministic counts and a stable JSON schema
(`schema_version: 1`); the full field reference is in
[`crates/kani-bench/README.md`](../crates/kani-bench/README.md).

## Run

```sh
# build release kani-bench + kani and run all sections (human tables)
sh scripts/bench.sh

# fast single-run JSON
sh scripts/bench.sh --quick --json --output /tmp/kani-bench.json

# full JSON from an already built binary
cargo build --release -p kani-bench -p kani
target/release/kani-bench all --binary target/release/Kani --json
```

Options: `--json`, `--quick`, `--runs N`, `--frames N`, `--output FILE`,
`--kani-root PATH`, `--kabuto-root PATH`, `--binary PATH`,
`--qt-bundle PATH`, `--no-shell`. Commands: `all`, `parse`, `startup`,
`async`, `render`, `memory`, `footprint`. Tests: `cargo test -p kani-bench`
(headless, tiny workloads, invariant assertions only).

## Measured environment (full release run)

| Field | Value |
| --- | --- |
| Tool | `kani-bench 0.2.0`, schema `1`, mode `full` |
| OS / arch | Freedesktop SDK 26.08 (Flatpak runtime), x86_64 |
| Kernel | `7.2.15-valve-stable3.9-3-1-neptune-72-g113d0e79f3b2` |
| CPU | AMD Ryzen Z1 Extreme, 16 threads |
| RAM | 12,191,735,808 bytes (~11.4 GiB) |
| Rust | `rustc 1.97.1 (8bab26f4f 2026-07-14)` |
| Build profile | `release` (`opt-level=3`, fat LTO) |
| wgpu adapter | AMD Ryzen Z1 Extreme (RADV PHOENIX), Vulkan, IntegratedGpu, Mesa 26.2.8 |
| Kabuto corpus | production `.qml` files (skips `tests`, `docs`, `docs-test`), checkout present |

GPU numbers depend on the adapter/driver. The earlier NVIDIA GTX 1050 Ti
numbers are not directly comparable to this integrated RADV adapter.

## Results (release, full)

### Corpus parsing (read + parse, median of 3)

| Corpus | Files | Bytes | Median ms | Files/s | MB/s | Failures |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Kani workspace (excl. `target`/`dist`) | 15 | 5,901 | 0.20 | 75,358 | 28.3 | 0 |
| Kabuto Shell production | 193 | 3,309,685 | 30.13 | 6,406 | 104.8 | 0 |
| **Total** | **208** | **3,315,586** | **30.33** | **6,859** | **104.3** | **0** |

### QML startup / persistent AST cache

Cache enabled in a temp dir, fresh engine/runtime per run. `cold` = empty
cache directory; `warm` = populated cache directory. Medians of 3 runs except
full shell (1 run each, bounded runtime).

| Fixture | Phase | Runs | Median ms | Objects | Bindings | Timers | Cache hits/misses/parses | Bytes read/written |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- | --- |
| Kabuto `theme/SpectrumFeed.qml` (`kani-runtime`, 1 screen) | cold | 3 | 5.687 | 94 | 28 | 1 | 1 / 3 / 3 | 0 / 9,874 |
| Kabuto `theme/SpectrumFeed.qml` | warm | 3 | 4.504 | 94 | 28 | 1 | 4 / 0 / 0 | 9,874 / 0 |
| Kabuto `shell.qml` (`kani-runtime`, 1 screen) | cold | 1 | 417.63 | 5,073 | 8,745 | 93 | 112 / 50 / 50 | 0 / 1,009,560 |
| Kabuto `shell.qml` | warm | 1 | 393.07 | 5,073 | 8,745 | 93 | 162 / 0 / 0 | 1,009,560 / 0 |
| Synthetic 300-rect fixture (`qml-runtime`) | cold | 3 | 4.496 | 301 | 2,102 | 0 | 0 / 1 / 1 | 0 / 97,374 |
| Synthetic 300-rect fixture | warm | 3 | 3.501 | 301 | 2,102 | 0 | 1 / 0 / 0 | 97,374 / 0 |

The full Kabuto shell is ~0.42 s cold / ~0.39 s warm in this release harness,
comfortably below the 1.98 s startup target (previously 1.68 s / 1.42 s before
the Phase 6 template cache, import-directory cache, `Rc` metadata and parallel
preload work). Warm runs perform zero parses and zero misses. Full-shell
loaded graph includes 5,073 objects, 8,745 bindings and 93 timers.

### Async Loader time-slicing (64-child component)

| Kind | Budget | Ticks | Pauses | Max objects/tick | Avg objects/tick | Loader objects | Median ms | Ready |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| async | 1 | 66 | 0 | 1 | 0.98 | 65 | 0.417 | yes |
| async | 4 | 17 | 0 | 4 | 3.82 | 65 | 0.378 | yes |
| async | 16 | 5 | 0 | 16 | 13.00 | 65 | 0.375 | yes |
| sync (blocking) | — | 0 | 0 | 65 | — | 65 | 0.256 | yes |

Per-tick created-object sequences are recorded in JSON (`per_tick_objects`);
the first tick includes compilation work and creates no child objects. Pause
with budget 0: 4 ticks advanced zero objects and stayed at progress 0.0;
raising the budget to 1 completed in 66 ticks (ready).

### Headless renderer

Scene: 1,280x720, 57 nodes (gradient background, rects with radius/border/
gradient, 11 text nodes, 4 PNG images, vector shape, blur+shadow effect),
30 frames x 3 runs.

| Metric | Value |
| --- | ---: |
| Adapter | AMD Ryzen Z1 Extreme (RADV PHOENIX), Vulkan, IntegratedGpu, Mesa 26.2.8 |
| First frame | 30.10 ms |
| Steady median | 9.196 ms/frame (108.7 FPS) |
| Per-run ms/frame | 9.291, 9.087, 9.196 |
| Draw calls / textures | 16 / 11 |
| Texture bytes / VRAM estimate | 38,982,992 B (37.18 MiB) / 39,042,912 B (37.23 MiB) |
| Process RSS at sample | 120,426,496 B (114.8 MiB) |
| Glyph cache bytes / peak | 16,947 / 16,947 (hits 56,866, misses 191) |
| Glyph atlas bytes / peak / pages | 16,777,216 / 16,777,216 / 1 page |
| Image cache bytes / peak | 65,536 / 65,536 (4 images) |
| GPU image texture bytes | 87,376 |
| Layer pool bytes | 18,432,000 (shared pool; recycled across frames) |

RSS is process-wide and includes earlier sections in the `all` run; it is not
an isolated renderer-process measurement. Phase 6 batching now writes one
persistent vertex arena per frame, reuses effect/shader uniform bind groups and
caches text layout (512 entries).

### Renderer memory / cache bounds / soak

Default-budget stress (98 nodes x 2 frames, 1,280x720):

| Cache | Before reclaim | After hidden reclaim |
| --- | ---: | ---: |
| Resident cached bytes | 55,958,733 | 20,463,616 |
| Glyph CPU / peak | 132,989 / 132,989 | 0 |
| Glyph atlas / peak | 16,777,216 / 16,777,216 | 0 |
| Image CPU / peak | 65,536 / 65,536 | 0 |
| GPU image textures | 87,376 | 0 |
| Layer pool bytes | 18,432,000 | 0 |

Hidden reclaim freed 35,495,117 bytes and emptied image textures and layer
pool. Tight-budget phase (`within_limits: true`): glyph cache 4,096 B / 32
entries, 128x128 atlas, CPU image cache 32,768 B / 2 entries, GPU image
textures 65,536 B, layer pool 2 layers / 1,048,576 B; all caches and pool
within bounds. The Phase 6 soak (6 cycles x 3 frames, 100 nodes) reported
stable textures 13 -> max 13, texture bytes 39,007,908 -> same, VRAM
39,007,924 -> same, video textures max 32, 18 video uploads, layer pool
18,432,000 B, RSS 118,673,408 B before/after (growth 0) and
`within_bounds: true`.

### Binary / bundle / source footprint

| Metric | Value |
| --- | --- |
| Release `kani` binary | 18,918,272 B (18.04 MiB) |
| `ldd` dependencies | 5: `linux-vdso.so.1`, `libgcc_s.so.1`, `libm.so.6`, `libc.so.6`, `ld-linux-x86-64.so.2` |
| Qt / QRhi libraries | none (`has_qt: false`) |
| Historical Qt bundle reference | 58 MiB (60,817,408 B), source `documented_reference` |
| Binary / old Qt bundle | 0.311x (31.1% of reference) |
| Source footprint | 20 crates, 384 source files / 238,161 lines (Rust 366 files / 237,531 lines; QML 12 / 196; WGSL 6 / 434) |

The binary links only system libc/libm/libgcc/vdso and no Qt.

## Live Kabuto Shell comparison — Quickshell 0.3.2 vs Kani (post Fase 0–3)

Post Fase 0–3 re-measurement on the same host/session (KWin Wayland,
`WAYLAND_DISPLAY=wayland-0`, installed Kabuto config, `/home/deck/.config/
quickshell/kabuto/shell.qml`, 193 QML files, 0 diagnostics). Kani now uses
`KANI_TRACE_STARTUP`/`KANI_TRACE_FRAMES` spans plus `/proc/<pid>/stat`
sampling; the Quickshell column is unchanged from the 0.1.1 run below.

| Metric | Quickshell 0.3.2 C++ (fresh) | Kani (post Fase 0–3, live) |
| --- | ---: | ---: |
| Startup to IPC-ready | 1.214 s | **~1.6 s** (`ipc_ready` span; first frame ~3.0 s with wgpu pipeline compile) |
| Headless Kabuto load (`KANI_HEADLESS=1`) | — | ~1.1–1.9 s to `headless_loaded` (6,664 objects, 0 diagnostics); `check` ~1.0 s / ~112 MiB |
| CPU idle (1 core) | 32–34% | **~25–34%** (was 108%; dominated by Kabuto background timers/processes/clock ticks) |
| RSS (steady) | 899 MiB fresh / 355 MiB long-run | ~373–382 MiB |
| Threads | 127–130 | **20** |
| Scene builds (steady) | — | ~12–24 ms/s (`build_ms`); the pre-fix icon-theme rescan cost ~1,400 ms/s |

Key fixes behind this column: dirty-revision frame pacing (no continuous
render), per-window scene caching, `KANI_TRACE_STARTUP` span attribution,
linear/time-sliced stream parsing, SIMD kernels, and a process-wide shared
icon-theme index (each `IconImage` lookup previously rescanned every XDG
icon directory, ~1 s per scene rebuild).

Remaining budget to the Fase 5 targets: idle CPU <10% (currently ~25% from
legitimate background service/timer work), RSS <250–300 MiB, threads <20.

## Live Kabuto Shell comparison — Quickshell 0.3.2 vs Kani 0.1.1 (original)

Measured on the live SteamOS 3.9.10 KDE Wayland session (KWin 6.7.3, one
Wayland display, AMD Ryzen Z1 Extreme / RADV PHOENIX, Mesa 26.2.0-devel,
12,191,735,808 B RAM) using the installed Kabuto Shell configuration
(`/home/deck/.config/quickshell/kabuto/shell.qml`, 193 QML files). Both
runtimes were started as the `kabuto-shell.service` user service and sampled
for 10 s at 0.5 s intervals with Kabuto's `/proc` harness
(`scripts/bench-kani.py`); the same wallpaper/video and desktop session were
active. Raw reports and a machine-readable summary are published in
[`benchmarks/`](benchmarks/): `quickshell-vs-kani-0.1.1.json`,
`quickshell-0.3.2-live-fresh.json`, `quickshell-0.3.2-live-longrun.json` and
`kani-0.1.1-live.json`.

| Metric | Quickshell 0.3.2 C++ (fresh, 48 s) | Quickshell 0.3.2 C++ (long-run, 1 h 28 min) | Kani 0.1.1 (live, 95 s / 57 s after ready) |
| --- | ---: | ---: | ---: |
| Startup to ready | 1.214 s to `Configuration Loaded` | — | 35.846 s service restart → IPC ready (35.8–38.5 s across restarts) |
| Process spawn after service restart | 0.652 s | — | 0.261 s (QML/renderer readiness dominates) |
| RSS mean / max | 898.5 / 908.2 MiB | 355.4 / 359.8 MiB | 412.1 / 413.6 MiB |
| PSS mean | 870.5 MiB | 335.0 MiB | 404.1 MiB |
| VmHWM peak | 1155.8 MiB | 747.2 MiB | 413.6 MiB |
| Threads (peak) | 127 | 130 | 41 (39 steady) |
| CPU (1 core, 10 s window) | 32.30% | 33.91% | 108.10% |
| Open video/image FDs | 2 | 2 | 0 |
| Kabuto surface | full live Quickshell UI | full live Quickshell UI | live instance registered, 6720 QML objects, 0 load diagnostics |

Interpretation of this run:

- **Memory / threads**: at comparable fresh uptime Kani uses ~2.2× less mean
  RSS (412 vs 899 MiB), ~2.2× less PSS and ~3.1× fewer threads; peak RSS is
  ~2.8× lower. Quickshell's long-running process settles to ~355 MiB RSS, so
  the long-run baseline is included to avoid overstating the fresh delta.
- **CPU**: Kani used ~108% of one core versus ~32–34% for Quickshell (~3.2×
  more CPU) on this live render loop.
- **Startup**: Quickshell reached `Configuration Loaded` in ~1.2 s; Kani's
  live service restart took ~36 s to create the IPC-ready instance (Kani's
  headless release load remains ~0.4 s, so this live path is a known
  startup-performance gap to investigate).
- **Media**: Quickshell opens 2 video-wallpaper FDs; Kani reported 0 open
  media FDs during the sample.
- **Scope**: this is a single-host live desktop measurement, not a virtual
  isolated session; the machine also ran the normal KDE session and Kabuto
  backend/helper processes. A fresh live E2E pixel comparison and CPU/RSS
  profiling of the 36 s Kani startup remain follow-up work.

Historical isolated-session reference (older hardware, `kwin_wayland
--virtual`, two 1920x1080 outputs, scale 1.25, private bus, 8 s sampling;
predates the semantic completion pass and windows/rendering changes): Kani
previously reported 8.57 s startup, 741 MiB RSS, 13 threads and 9.3% CPU versus
Quickshell 1.98 s / 1637 MiB / 121 threads / 47.2% CPU. It is retained only as
context and is superseded by the live table above.

Headless Phase 6/7 measurements remain: QML startup 417.6 ms cold (target
< 1.98 s), debug Kabuto full-shell load 2.08–2.23 s, `Kani check` 0.591 s,
renderer 9.2 ms/frame on integrated RADV and zero growth in the soak. The
reproducible headless `kani-bench` results above are the published baseline;
`cargo test --workspace` and the Kabuto headless check (193 files, 0 errors)
pass in this release.

## JSON schema and reproducibility notes

The JSON report is deterministic except for timing/RSS fields. `environment`
captures OS, kernel, CPU, memory, rustc, build profile and wgpu adapter;
`parse` reports per-corpus runs/medians; `startup` reports cold/warm object,
binding, timer, cache, diagnostics and RSS counters; `async_loader` records
per-tick object sequences; `render` records scene stats and per-run frame
times; `memory` records stress/bounds/soak cache snapshots; `footprint` records
binary size, `ldd` libraries, Qt checks and source line counts with a
documented Qt bundle reference.
