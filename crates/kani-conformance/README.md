# kani-conformance

Conformance and regression tooling for the pure-Rust Kani engine (`qml-syntax`
and `qml-runtime`). Pure Rust: no Qt, no display, no session bus, no writes to
the user session.

## Contents

- **Corpus scanning** (`corpus`): deterministic `.qml` discovery (skips
  `target`, `dist`, `.git`, `node_modules`, `tmp` plus explicit skips such as
  Kabuto's `tests`, `docs`, `docs-test`) and parse failure reporting.
- **API inventory** (`inventory`): reproducible counts of imports (module URIs
  with versions/aliases, paths, `.js` scripts, `root:` imports), base types,
  declared properties/aliases, signals, functions, handlers (including
  attached handlers), enums, inline components, pragmas, per-module and
  per-file counts. Output is deterministic JSON plus a human summary; use
  `inventory --write-doc PATH` to write a Markdown snapshot.
- **Headless smoke** (`smoke`): loads real Kani/Kabuto QML through
  `qml-runtime` in lenient mode, tolerating diagnostics for missing services.
- **Differential oracle** (`oracle`): Qt-vs-Rust snapshot trait and JSON
  schema (no Qt dependency), with a Rust runtime oracle and diff helpers.
- **Scene manifest** (`scene`): pure data model for future visual tests
  (scene nodes, windows, screenshot expectations) without requiring a display.
- **Metrics** (`metrics`): `/proc` parser (RSS/PSS/HWM/threads/CPU), A/B
  comparison with regression thresholds (default +5% for RSS/PSS/HWM/VRAM/
  threads/CPU) and synthetic fixtures. Live PID reads are only performed by
  the explicit CLI `--pid` flag, never in tests.
- **Report** (`report`): soak/conformance report skeleton serializable to JSON
  and Markdown.
- **Soak/stability** (`soak`): deterministic iteration-based soak over
  `qml-runtime` engine create/destroy and reload cycles, `Loader`/`Repeater`/
  `ListModel` container churn, `kani-runtime` register/load/destroy cycles,
  `kani-shell::io::IpcRegistry` churn, `kani-session` plan reload/slot reuse,
  `kani-wm` state-update bounds and real Kani/Kabuto fixtures. Asserts bounded
  object/binding/surface/pool/WM collection counts and samples `/proc/self/status`
  RSS with a generous noisy-safe allowance.
- **Startup determinism** (`startup`): fixed-iteration parse/load determinism
  (identical AST/object/binding/diagnostic counts, no wall-clock assertions),
  including cold/warm persistent `KQMC` AST cache and async `Loader` paths.
- **Qt-free audit** (`audit`): pure-Rust mirror of `scripts/check-no-qt.sh`
  scanning `Cargo.toml`, `crates/*/Cargo.toml`, `Cargo.lock` and optionally a
  built binary with `ldd`; missing binaries/`ldd` are reported as `skip`.

## CLI

```sh
# Human summary of the Kabuto Shell corpus
cargo run -p kani-conformance -- inventory

# Deterministic JSON + regenerate the inventory document
cargo run -p kani-conformance -- inventory --json
cargo run -p kani-conformance -- inventory --write-doc /tmp/API-INVENTORY.md

# Point at another checkout
cargo run -p kani-conformance -- inventory --root /path/to/kabuto-shell --label kabuto-shell

# Parse Kani + Kabuto corpus (missing Kabuto is reported, not fatal)
cargo run -p kani-conformance -- parse

# Deterministic headless soak (default 100 iterations; --long = 500)
cargo run -p kani-conformance -- soak
cargo run -p kani-conformance -- soak --iterations 20 --real-fixtures 1 --json

# Qt-free audit (manifests, Cargo.lock, optional binary with ldd)
cargo run -p kani-conformance -- audit
cargo run -p kani-conformance -- audit --json --binary target/release/Kani

# Synthetic /proc parsing and A/B regression comparison
cargo run -p kani-conformance -- metrics parse --status status.txt --smaps smaps_rollup.txt --stat stat.txt
cargo run -p kani-conformance -- metrics compare --baseline a.json --candidate b.json
```

The Kabuto root defaults to `QML_SYNTAX_KABUTO_ROOT`, then a sibling
`../kabuto-shell` of the Kani workspace, then the development checkout path.
Missing Kabuto is skipped gracefully by tests.

## Tests

```sh
cargo test -p kani-conformance
```

Tests use checked-in fixtures (`tests/fixtures/`) and synthetic `/proc` text;
they never read the live session, display, audio or compositor.

## Known limitations

- The inventory is syntactic: it records used types/names from the AST, it does
  not resolve imports to files or evaluate bindings.
- The differential oracle currently ships only the Rust side; the Qt oracle is
  expected to emit the same snapshot JSON from outside this crate.
- Visual scene/screenshot tests are a manifest model only; no GPU or image
  comparison is performed yet.
- `/proc` PSS comes from `smaps_rollup`; when unavailable only RSS/HWM/threads/
  CPU are compared. CPU ticks assume the default 100 Hz `USER_HZ` unless
  overridden.
- Startup tests avoid wall-clock thresholds and assert deterministic
  object/binding/timer/diagnostic counts; cold/warm cache timings and async
  `Loader` tick budgets are measured by `kani-bench` and documented in
  `docs/BENCHMARKS.md`.
- Memory-bound tests in `tests/memory.rs` cover CPU caches always and GPU
  renderer cache/layer/reclaim behavior when a wgpu adapter is available; no
  adapter is reported as a clean skip. Renderer cache bounds and reclaim are
  also covered by the `memory` section of `docs/BENCHMARKS.md`.
