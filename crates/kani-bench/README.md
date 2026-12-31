# kani-bench

Reproducible **headless** benchmark harness for the pure-Rust Kani runtime.
It measures corpus parsing, QML startup with the persistent AST cache,
time-sliced async `Loader` work, headless wgpu rendering, renderer cache
bounds/reclamation and binary/source footprint. Results are available as
human-readable tables or stable JSON (`schema_version: 1`).

Pure Rust, no Qt, no display, no audio, no compositor and no session-bus
access. Missing Kabuto Shell checkouts and wgpu adapters skip cleanly. All
temporary files are created under the OS temporary directory (`TMPDIR`) and
removed on drop; the harness never writes user configuration, cache or data
directories.

## Sections

| Section | What it measures |
| --- | --- |
| `parse` | Read + parse throughput of every `.qml` in the Kani workspace (excluding `target`/`dist`) and the Kabuto Shell production corpus (`193` QML files when present; skips `tests`/`docs`/`docs-test`). Reports files, bytes, median ms, files/s, MB/s and failures. |
| `startup` | Cold (empty cache directory) vs warm (populated cache) startup of real fixtures (`theme/SpectrumFeed.qml`, optional full `shell.qml` via `kani-runtime` on one screen) and a generated large synthetic fixture, with the `qml-runtime` disk cache enabled in a temp dir. Reports cache hits/misses/parses/writes/bytes, objects, bindings, timers, diagnostics and RSS/HWM. |
| `async` | Async `Loader` with several work budgets vs synchronous loading. Reports deterministic ticks, pauses, per-tick created-object counts, max/avg objects per tick and median timing; also pauses with budget 0 and resumes. |
| `render` | Headless offscreen wgpu render of a representative 1280x720 scene (gradients, rects, borders, text, 4 PNG images, vector shape, blur+shadow effect) for N frames. Reports adapter name/backend/device type/driver, first frame and median ms/frame, FPS, draw calls, textures, texture bytes, VRAM estimate, RSS and cache peaks. |
| `memory` | Renderer cache stress and hidden-window reclaim under default budgets, plus a tight-budget phase (glyph cache, atlas, image CPU/GPU, layer pool) reporting observed bytes, peaks, evictions and whether all bounds hold. |
| `footprint` | Size/ldd/absence-of-Qt for the release `Kani` binary, comparison against the documented 58 MiB historical Qt bundle reference (or a local `dist/kani-0.1.29-x86_64.tar.gz` / `--qt-bundle PATH` when present), and workspace crate/source line counts. |

## CLI

```sh
# all sections, human tables
cargo run --release -p kani-bench -- all

# same via the workspace script (builds release kani-bench + kani)
sh scripts/bench.sh

# fast single-run JSON
sh scripts/bench.sh --quick --json --output /tmp/kani-bench.json

# individual sections / options
cargo run --release -p kani-bench -- parse --runs 5
cargo run --release -p kani-bench -- startup --no-shell
cargo run --release -p kani-bench -- render --frames 60 --json
```

Options: `--json`, `--quick`, `--runs N`, `--frames N`, `--output FILE`,
`--kani-root PATH`, `--kabuto-root PATH`, `--binary PATH`,
`--qt-bundle PATH`, `--no-shell`, `-h/--help`, `-V/--version`.

Default paths: Kani workspace is discovered from `KANI_ROOT`, the compiled
workspace or the current directory; Kabuto Shell from
`QML_RUNTIME_KABUTO_ROOT` / `QML_SYNTAX_KABUTO_ROOT`, a sibling
`../kabuto-shell` or the historical development path. Use `--kani-root` /
`--kabuto-root` for explicit absolute paths. Every path is configurable and
missing optional roots are reported, never fatal.

Exit codes: `0` success, `2` usage or runtime error.

## JSON schema (`schema_version: 1`)

Top-level keys are always present in this order; sections not selected by the
command are `null`:

```json
{
  "schema_version": 1,
  "tool": "kani-bench",
  "tool_version": "0.1.29",
  "mode": "quick | full",
  "runs": 3,
  "frames": 30,
  "environment": {
    "os": "...", "kernel": "...", "arch": "...", "cpu_model": "...",
    "cpu_threads": 16, "memory_total_bytes": 0, "rustc": "...",
    "build_profile": "release | debug",
    "adapter": {
      "name": "...", "vendor": 0, "device": 0, "backend": "Vulkan",
      "device_type": "DiscreteGpu", "driver": "...", "driver_info": "..."
    }
  },
  "parse": {
    "corpora": [{
      "label": "kani", "root": "...", "present": true, "skipped_reason": null,
      "files": 0, "bytes": 0, "failures": 0, "failure_samples": [],
      "runs_ms": [], "elapsed_ms_median": 0.0, "files_per_s": 0.0, "mb_per_s": 0.0
    }],
    "total_files": 0, "total_bytes": 0, "elapsed_ms_median": 0.0,
    "files_per_s": 0.0, "mb_per_s": 0.0, "total_failures": 0
  },
  "startup": {
    "fixtures": [{
      "label": "...", "path": "...", "engine": "qml-runtime | kani-runtime",
      "present": true, "loaded": true, "skipped_reason": null,
      "cold": { "runs": 3, "runs_ms": [], "ms_median": 0.0,
                "cache": { "hits": 0, "misses": 0, "writes": 0, "evicted": 0,
                           "corruptions": 0, "cleanup_removed": 0,
                           "bytes_read": 0, "bytes_written": 0,
                           "parses": 0, "write_errors": 0 },
                "objects": 0, "bindings": 0, "timers": 0, "scopes": 0,
                "diagnostics": 0, "errors": 0,
                "rss_bytes": 0, "peak_rss_bytes": 0 },
      "warm": { "...": "same shape as cold" },
      "equal_object_counts": true
    }]
  },
  "async_loader": {
    "workload_children": 64,
    "cases": [{
      "kind": "async | sync", "budget": 1, "ticks": 0, "pauses": 0,
      "total_objects": 0, "loader_objects": 0,
      "max_objects_per_tick": 0, "avg_objects_per_tick": 0.0,
      "per_tick_objects": [], "runs_ms": [], "elapsed_ms_median": 0.0,
      "final_ready": true, "progress_at_end": 1.0
    }],
    "pause_resume": {
      "budget_after_resume": 1, "paused_ticks": 4,
      "objects_while_paused": 0, "progress_while_paused": 0.0,
      "resumed_ticks": 0, "final_ready": true,
      "paused_ms_median": 0.0, "resumed_ms_median": 0.0
    }
  },
  "render": {
    "available": true, "skip_reason": null, "adapter": { "...": "adapter info" },
    "width": 1280, "height": 720, "frames_per_run": 30, "runs": 3,
    "scene_nodes": 0, "first_frame_ms": 0.0, "runs_ms_per_frame": [],
    "ms_per_frame_median": 0.0, "fps": 0.0,
    "draw_calls": 0, "textures": 0, "texture_bytes": 0,
    "vram_estimate_bytes": 0, "rss_bytes": 0,
    "stats": { "...": "RenderStats fields (nodes, glyph/image/texture/layer counters, peaks, evictions)" },
    "caches": { "cached_bytes": 0, "image_texture_count": 0,
                "image_texture_bytes": 0, "layer_pool_len": 0, "layer_pool_bytes": 0 }
  },
  "memory": {
    "available": true, "skip_reason": null, "adapter": { "...": "adapter info" },
    "stress": { "width": 0, "height": 0, "nodes": 0, "frames": 0,
                "before_reclaim": { "stats": {}, "caches": {} },
                "after_reclaim": { "stats": {}, "caches": {} },
                "reclaim_freed_bytes": 0, "cached_bytes_delta": 0 },
    "bounds": { "limits": { "glyph_cache_max_bytes": 0, "atlas_size": 0, "image_max_bytes": 0, "...": "..." },
                "before_reclaim": {}, "after_reclaim": {},
                "glyph_cache_within": true, "glyph_atlas_within": true,
                "image_cache_within": true, "texture_cache_within": true,
                "layer_pool_within": true, "within_limits": true }
  },
  "footprint": {
    "binary": { "path": "...", "present": true, "size_bytes": 0,
                "ldd_available": true, "ldd_dependency_count": 0,
                "ldd_libraries": [], "has_qt": false, "qt_libraries": [] },
    "qt_bundle_reference": { "bytes": 0, "source": "local_archive | documented_reference", "path": null },
    "binary_vs_qt_bundle": 0.0,
    "source": { "workspace_root": "...", "crates": 0,
                "rust_files": 0, "rust_lines": 0,
                "qml_files": 0, "qml_lines": 0,
                "wgsl_files": 0, "wgsl_lines": 0,
                "total_source_files": 0, "total_source_lines": 0 }
  }
}
```

## Tests and quick runs

```sh
cargo test -p kani-bench               # tiny workloads, no wall-clock thresholds
cargo build --release -p kani-bench    # release benchmark binary
sh scripts/bench.sh --quick            # fast end-to-end run
```

Tests assert deterministic counts, cache hit/miss semantics, budget scaling,
JSON schema keys and cache-bound invariants. Render/memory tests skip cleanly
when no wgpu adapter exists. `--quick` uses 1 run, 8 frames and skips the full
Kabuto shell startup fixture (`--no-shell` does the same in full mode).

## Limitations

- Benchmarks are headless. They do not measure live Wayland presentation,
  compositor pacing, input, D-Bus services or full-shell CPU under a real
  desktop session; those need the historical `/proc` live-shell harness.
- `startup.peak_rss_bytes` is the process `VmHWM` high-water mark at sampling
  time and is cumulative across sections in a single `all` run. `render.rss_bytes`
  is likewise process RSS (includes earlier sections when running `all`).
- `parse` times file read + parse from disk; OS page-cache state affects runs
  with only a handful of files. Medians over `--runs` mitigate noise.
- `kabuto-shell` loads the external checkout as-is; diagnostics/errors reported
  by the fixture are data, not hidden. It is measured once in full mode.
- The old Qt bundle comparison uses `dist/kani-0.1.29-x86_64.tar.gz` when
  present; otherwise it falls back to the documented 58 MiB reference and marks
  `source: "documented_reference"`.
- GPU numbers include the adapter/driver string; hardware vs software adapters
  are not directly comparable.

## License

AGPL-3.0-only. See the repository `LICENSE` and `NOTICE`.
