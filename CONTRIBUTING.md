# Contributing to Kani

Kani (蟹) is a pure-Rust desktop runtime for QML shells implementing the
**Quickshell 0.3.2** API, CLI and IPC contract. There is no Qt, cxx-qt, QRhi
or Qt bundle in the active tree.

## Guidelines

- Code and comments in English; primary documentation in English with concise
  Spanish secondary summaries where provided.
- Tests must pass headless: no display, no audio, no Wayland compositor, no
  real session/system bus and no writes outside temporary directories.
- Never touch the user's live session from tests or development scripts.
- New crates use `version.workspace = true`, `edition.workspace = true`,
  `license = "AGPL-3.0-only"` and `publish = false`.
- Keep changes focused; do not reformat the whole tree.
- Preserve legal provenance in `NOTICE`; only `LICENSE` (AGPL-3.0-only) is the
  project license.

## Layout

| Path | Responsibility |
| --- | --- |
| `crates/qml-syntax`, `crates/qml-runtime` | QML parser and reactive/JS runtime |
| `crates/kani-runtime`, `crates/kani-quick` | Quickshell API objects and QtQuick core |
| `crates/kani-engine`, `crates/kani-render`, `crates/kani-canvas`, `crates/kani-media` | Scene bridge, wgpu renderer, Canvas 2D and multimedia |
| `crates/kani-wayland`, `crates/kani-session`, `crates/kani-host` | Wayland client, window planning and multi-window host |
| `crates/kani-shell`, `crates/kani-dbus-services`, `crates/kani-dbus-extra`, `crates/kani-wm`, `crates/kani-system-services` | Shell models, D-Bus services, unified WindowManager and system services |
| `crates/kani-sdk`, `crates/kani` | Library mode and the Quickshell-compatible `Kani` CLI |
| `crates/kani-conformance`, `crates/kani-bench` | Corpus, conformance, soak and benchmark tooling |
| `docs/` | Architecture and compatibility documentation |

## Commands

```sh
cargo build --release -p kani
cargo test --workspace
sh scripts/test.sh
sh scripts/check-no-qt.sh
sh scripts/bundle.sh dist
```
