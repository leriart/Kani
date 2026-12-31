# Benchmarks

`kani-bench` is the reproducible **headless** benchmark harness for the
pure-Rust Kani engine (`qml-syntax`, `qml-runtime`, `kani-runtime`,
`kani-render` and the `Kani` binary). It measures parser throughput, cold
vs warm QML cache startup, async `Loader` time-slicing, headless wgpu
rendering, renderer cache bounds/reclaim and binary/source footprint.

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

`--quick` uses 1 run, 8 render frames and skips the full Kabuto `shell.qml`
fixture. Full mode uses 3 runs, 30 render frames, async budgets 1/4/16 on a
64-child loader component, and measures the full Kabuto shell once.

## Measured environment (full release run)

Values captured by the report below (release profile, `--runs 3`,
`--frames 30`):

| Field | Value |
| --- | --- |
| Tool | `kani-bench 0.1.29`, schema `1`, mode `full` |
| OS / arch | Freedesktop SDK 26.08 (Flatpak runtime), x86_64 |
| Kernel | `7.3.11-arch1-2` |
| CPU | AMD Ryzen 7 5700G with Radeon Graphics, 16 threads |
| RAM | 16,618,975,232 bytes (~15.5 GiB) |
| Rust | `rustc 1.100.0 (0ef1bc386 2026-11-09)` |
| Build profile | `release` (`opt-level=3`, fat LTO) |
| wgpu adapter | NVIDIA GeForce GTX 1050 Ti, Vulkan, `DiscreteGpu`, driver `NVIDIA 580.196.11` |
| Kabuto corpus | production `.qml` files (skips `tests`, `docs`, `docs-test`), checkout present |

GPU numbers depend on the adapter/driver; software adapters are not directly
comparable to this discrete GPU. `kabuto-shell` is an external checkout; its
load diagnostics (1 error in this checkout) are reported as data.

## Results (release, full)

### Corpus parsing (read + parse, median of 3)

| Corpus | Files | Bytes | Median ms | Files/s | MB/s | Failures |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Kani workspace (excl. `target`/`dist`) | 134 | 254,365 | 2.72 | 49,222 | 89.1 | 0 |
| Kabuto Shell production | 193 | 3,309,533 | 31.29 | 6,169 | 100.9 | 0 |
| **Total** | **327** | **3,563,898** | **34.01** | **9,615** | **99.9** | **0** |

### QML startup / persistent AST cache

Cache enabled in a temp dir, fresh engine/runtime per run. `cold` = empty
cache directory; `warm` = populated cache directory. Medians of 3 runs except
full shell (1 run each, bounded runtime).

| Fixture | Phase | Runs | Median ms | Objects | Bindings | Timers | Cache hits/misses/parses | Bytes read/written |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- | --- |
| Kabuto `theme/SpectrumFeed.qml` (`kani-runtime`, 1 screen) | cold | 3 | 1.392 | 28 | 28 | 1 | 1 / 3 / 3 | 619 / 9,880 |
| Kabuto `theme/SpectrumFeed.qml` | warm | 3 | 1.096 | 28 | 28 | 1 | 4 / 0 / 0 | 10,499 / 0 |
| Kabuto `shell.qml` (`kani-runtime`, 1 screen) | cold | 1 | 1,683.90 | 2,236 | 8,759 | 93 | 3,939 / 52 / 52 | 72,377,032 / 1,021,793 |
| Kabuto `shell.qml` | warm | 1 | 1,421.14 | 2,236 | 8,759 | 93 | 3,991 / 0 / 0 | 73,398,825 / 0 |
| Synthetic 300-rect fixture (`qml-runtime`) | cold | 3 | 6.319 | 301 | 2,102 | 0 | 0 / 1 / 1 | 0 / 97,383 |
| Synthetic 300-rect fixture | warm | 3 | 6.015 | 301 | 2,102 | 0 | 1 / 0 / 0 | 97,383 / 0 |

Full shell warm startup was ~15.6% faster than cold; warm runs performed zero
parses and zero misses. SpectrumFeed cold had 1 hit because one source was
resolved twice within the load. The synthetic fixture loads on a bare lenient
`qml-runtime` engine without QtQuick type registration, so its diagnostic count
(2,100 warnings, 0 errors) is expected. Process RSS at shell load was
~101 MiB in this single-process `all` run.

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
raising the budget to 1 completed in 66 ticks (ready). Async time-slicing trades
spread-out work for predictable per-tick budgets; total single-threaded time is
slightly higher than blocking due to per-tick scheduling.

### Headless renderer

Scene: 1,280x720, 57 nodes (gradient background, rects with radius/border/
gradient, 11 text nodes, 4 PNG images, vector shape, blur+shadow effect),
30 frames x 3 runs.

| Metric | Value |
| --- | ---: |
| Adapter | NVIDIA GeForce GTX 1050 Ti, Vulkan, DiscreteGpu, NVIDIA 580.196.11 |
| First frame | 18.63 ms |
| Steady median | 1.227 ms/frame (815.1 FPS) |
| Per-run ms/frame | 1.232, 1.127, 1.227 |
| Draw calls / textures | 16 / 11 |
| Texture bytes / VRAM estimate | 38,961,152 B (37.16 MiB) / 39,019,872 B (37.21 MiB) |
| Process RSS at sample | 363,601,920 B (346.8 MiB) |
| Glyph cache bytes / peak | 16,947 / 16,947 (hits 56,866, misses 191) |
| Glyph atlas bytes / peak / pages | 16,777,216 / 16,777,216 / 1 page |
| Image cache bytes / peak | 65,536 / 65,536 (4 images) |
| GPU image texture bytes | 65,536 |
| Layer pool bytes | 18,432,000 (5 pooled layers; 455 acquired, 450 recycled) |
| Resident cache total | 55,820,851 B (53.23 MiB) |

RSS is process-wide and includes earlier sections in the `all` run; it is not
an isolated renderer-process measurement.

### Renderer memory / cache bounds

Default-budget stress (98 nodes x 2 frames, 1,280x720):

| Cache | Before reclaim | After hidden reclaim |
| --- | ---: | ---: |
| Resident cached bytes | 55,936,893 | 20,463,616 |
| Glyph CPU / peak | 132,989 / 132,989 | 0 |
| Glyph atlas / peak | 16,777,216 / 16,777,216 | 0 |
| Image CPU / peak | 65,536 / 65,536 | 0 |
| GPU image textures | 65,536 | 0 |
| Layer pool bytes | 18,432,000 | 0 |

Hidden reclaim freed 35,473,277 bytes and emptied image textures and layer
pool. Tight-budget phase limits: glyph cache 4,096 B / 32 entries, atlas
128x128 (65,536 B), CPU image cache 32,768 B / 2 entries, GPU image textures
65,536 B, layer pool 2 layers / 1,048,576 B. Observed: glyph 1,928 B (peak
4,096 B, 16,794 evictions), atlas 65,536 B, image CPU 32,768 B (2 evictions),
GPU textures 65,536 B, layer pool 0 B; `within_limits: true`. Tight reclaim
freed 165,768 B. The 64 KiB atlas/target textures remain outside cache budgets
and are not reclaimed until atlas rebuild/drop.

### Binary / bundle / source footprint

| Metric | Value |
| --- | --- |
| Release `kani` binary | 10,503,760 B (10.02 MiB) |
| `ldd` dependencies | 5: `linux-vdso.so.1`, `libgcc_s.so.1`, `libm.so.6`, `libc.so.6`, `ld-linux-x86-64.so.2` |
| Qt / QRhi libraries | none (`has_qt: false`) |
| Historical Qt bundle reference | 58 MiB (60,817,408 B), source `documented_reference` (local `dist/kani-0.1.29-x86_64.tar.gz` absent) |
| Binary / old Qt bundle | 0.173x (17.3% of reference; ~82.7% smaller) |
| Source footprint | 20 crates, 274 source files / 129,661 lines (Rust 259 files / 129,057 lines; QML 9 / 180; WGSL 6 / 424) |

The reference archive was not present in this checkout, so the report marks the
58 MiB figure as a documented historical reference rather than a live local
measurement. The binary links only system libc/libm/libgcc/vdso and no Qt.

## Live Kabuto Shell comparison (isolated Wayland session)

A real Kabuto Shell run was measured against original Quickshell 0.3.2 (C++)
using an isolated virtual Wayland session: `kwin_wayland --virtual`, two
1920x1080 outputs, Qt scale factor 1.25, private session D-Bus, copied
`~/.config/kabuto` and `~/.cache/kabuto`, and the same Kabuto Shell checkout
with its 4K H.264 video wallpaper configuration. Both processes were sampled
for 8 s (0.5 s interval) with `kabuto-shell/scripts/bench-kani.py --pid`.

| Metric | Quickshell 0.3.2 C++ | Kani 0.1.1 pure Rust |
| --- | ---: | ---: |
| Startup to `Configuration Loaded` | 1.98 s | 8.57 s |
| RSS mean / max | 1637 / 1930 MiB | 741 / 742 MiB |
| PSS mean | 1514 MiB | 691 MiB |
| Private RSS (last sample) | 1764 MiB | 665 MiB |
| Threads | 121 | 13 |
| CPU (1 core, 8 s window) | 47.2% | 9.3% |
| Open media FDs | 4 | 0 |
| Rendered output | full Kabuto UI (bars, dock, video wallpaper) | bars, dock, corners and labels visible; video/visualizer frames incomplete |

Raw values: Quickshell `rss_kb_mean=1676072.80`, `rss_kb_max=1976188`,
`pss_kb_mean=1550008.73`, `private_kb_last=1806428`, `threads_last=121`,
`cpu_percent=47.21`, `media_fds_total=4`; Kani `rss_kb_mean=759210.35`,
`rss_kb_max=759608`, `pss_kb_mean=707323.35`, `private_kb_last=681296`,
`threads_last=13`, `cpu_percent=9.25`, `media_fds_total=0`.

The live run validates the shared wgpu device/pipelines/fonts across windows
(`GpuShared`), QtQuick anchors/lines/positioners/text implicit sizing, async
`Process` stream collectors and dirty-frame gating. Kani now uses roughly 45%
of Quickshell's mean RSS/PSS and ~19% of its measured CPU on this workload. Cold
startup remains slower because Kabuto's large QML/JS tree is still evaluated
by the built-in script interpreter and helper output is processed after the
first frame; video frame delivery (`MediaPlayer`/`VideoOutput`) is still
incomplete, so the desktop video wallpaper is not drawn yet.

These live numbers are integration diagnostics; the reproducible headless
`kani-bench` results above remain the published benchmark baseline. The
historical Qt line baseline below is kept for context only.

## Comparison with historical live-shell baselines

The table below separates **historical live-shell measurements** (documented
in the project's earlier README/ROADMAP from an 8 s `/proc` window on Kabuto
Shell with 2 monitors, video wallpaper and active visualizer) from the
**current headless microbenchmarks**. They use different workloads and are not
apples-to-apples; current live GUI metrics were not measured by `kani-bench`
and are not claimed here.

| Metric / scenario | Historical Quickshell C++ (live shell) | Historical Kani Qt line (live shell) | Current `kani-bench` headless (release) |
| --- | --- | --- | --- |
| Workload | Kabuto Shell, 2 screens, video wallpaper, visualizer, 8 s `/proc` | Same live shell/window | Headless fixtures/microbenchmarks; no GUI session |
| RSS (live shell) | 1124.6 MiB | ~640 MiB | Not measured live; headless process RSS at render sample 346.8 MiB (cumulative in `all`) |
| Threads (live shell) | 63 | 49 | Not measured (headless harness) |
| CPU, 1 core (live shell) | 18.5% | 7.4% | Not measured live; microbenchmark timings above |
| Video decoders | 2 | 1 | n/a (no live video pipeline in harness) |
| Old Qt bundle / runtime size | ~58 MiB documented Qt bundle | ~58 MiB documented Qt bundle | `Kani` binary 10.02 MiB, 5 system libs, no Qt |
| Headless renderer 1280x720 | n/a | n/a | 1.227 ms/frame, 815 FPS, 16 draw calls on GTX 1050 Ti Vulkan |
| QML parse throughput | n/a | n/a | 327 files / 3.56 MB in 34.0 ms (~100 MB/s) |
| QML startup cache | n/a | n/a | SpectrumFeed 1.392 ms cold / 1.096 ms warm; full Kabuto shell 1.68 s cold / 1.42 s warm (1 screen, headless) |

The historical baselines are documented references, not re-measured by this
harness. Use the external live-shell `/proc` harness (not part of `kani-bench`)
for GUI session comparisons.

## JSON schema and reproducibility notes

- `schema_version: 1`; top-level keys are always present in fixed order
  (`schema_version`, `tool`, `tool_version`, `mode`, `runs`, `frames`,
  `environment`, `parse`, `startup`, `async_loader`, `render`, `memory`,
  `footprint`); unselected sections are `null`. See
  [`crates/kani-bench/README.md`](../crates/kani-bench/README.md) for the shape
  of every section.
- Counts (`files`, `bytes`, cache counters, objects/bindings/timers, ticks,
  pauses, per-tick objects, draw calls, textures, cache bytes/peaks/evictions)
  are deterministic for a fixed fixture/configuration. Timings are median of
  `--runs` and naturally vary with host load.
- `startup.peak_rss_bytes` is process `VmHWM` at sample time and cumulative
  across sections in one `all` run; `render.rss_bytes` is process RSS at the
  last frame (not an isolated renderer process).
- `parse` includes file read from disk; OS page cache can affect small runs.
- Missing Kabuto root produces `present: false` and skips fixtures cleanly;
  no wgpu adapter produces `available: false` with `skip_reason` and exit 0.
- `--quick` is intended for CI/docs smoke; publish full results with explicit
  mode, adapter and commit context.

## Known limitations

- No live Wayland/Wayland-compositor frame pacing, input, D-Bus services,
  multi-monitor or video decoding; those require a real session harness.
- Renderer timing includes the Kani scene as a static scene each frame (no
  QML binding/animation workload per frame); scene snapshot and QML execution
  are benchmarked separately via `startup`/`async`.
- GPU numbers are adapter-specific; software Vulkan/GL adapters will be much
  slower. Text metrics depend on installed system fonts.
- The synthetic startup fixture is a lenient bare-engine parse/cache workload;
  real Kabuto fixtures exercise the full `kani-runtime` type registry and
  multi-file tree.
- Historical live-shell baselines come from earlier project documentation and
  are not regenerated by this crate.

Spanish summary: [`es/BENCHMARKS.md`](es/BENCHMARKS.md).
