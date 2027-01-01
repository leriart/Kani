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

## Live Kabuto Shell comparison (historical isolated session)

A live Kabuto Shell run was compared against Quickshell 0.3.2 (C++) in an
isolated virtual Wayland session on older hardware (`kwin_wayland --virtual`,
two 1920x1080 outputs, scale 1.25, private session bus, copied Kabuto config/
cache, 8 s `/proc` sampling). These live numbers are retained as historical
integration diagnostics and were **not** re-run in the current headless
environment (no compositor). They predate the Phase 2-5 completion of video,
Canvas/effects, text shaping, services and Qt adapters.

| Metric | Quickshell 0.3.2 C++ | Kani 0.1.1 historical |
| --- | ---: | ---: |
| Startup to `Configuration Loaded` | 1.98 s | 8.57 s |
| RSS mean / max | 1637 / 1930 MiB | 741 / 742 MiB |
| PSS mean | 1514 MiB | 691 MiB |
| Threads | 121 | 13 |
| CPU (1 core, 8 s window) | 47.2% | 9.3% |
| Open media FDs | 4 | 0 |
| Rendered output | full Kabuto UI | bars/dock/corners/labels; video incomplete at the time |

Current Phase 6 measurements: headless QML startup 417.6 ms cold (target
< 1.98 s), debug Kabuto full-shell load 2.08-2.23 s, `Kani check` 0.591 s,
renderer 9.2 ms/frame on software/integrated RADV and zero growth in the soak
(test environment has no live Wayland compositor or session bus, so a fresh
live-shell CPU/RSS run and GitHub release publication remain environment-gated).
The reproducible headless `kani-bench` results above are the published
baseline.

## JSON schema and reproducibility notes

The JSON report is deterministic except for timing/RSS fields. `environment`
captures OS, kernel, CPU, memory, rustc, build profile and wgpu adapter;
`parse` reports per-corpus runs/medians; `startup` reports cold/warm object,
binding, timer, cache, diagnostics and RSS counters; `async_loader` records
per-tick object sequences; `render` records scene stats and per-run frame
times; `memory` records stress/bounds/soak cache snapshots; `footprint` records
binary size, `ldd` libraries, Qt checks and source line counts with a
documented Qt bundle reference.
