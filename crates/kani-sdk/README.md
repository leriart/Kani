# kani-sdk

Library-mode SDK ("LibQuickshell" equivalent) to embed and control the Kani
shell runtime without going through the `Kani` binary. It exposes shell
lifecycle, QML root loading/compilation, per-window plans and scenes, reload
generations, watchers and native integration hooks.

## API overview

- `ShellBuilder` / `KaniApp`: configure shell root/file, config name, app and
  shell IDs, data/state/cache dirs, headless vs Wayland mode, injected screens,
  environment/pragmas, frame interval, shutdown policy, type/service/scene/
  plan/IPC/assets/shader/reload/watch/log/diagnostic/frame hooks and adapters.
- Lifecycle: `Created → Loaded → Running → Reloading → Running`, plus
  `Stopped` and `Failed`. Explicit `load`, `start`, `step`, `pump`, `reload`,
  `stop`, blocking `run` and cleanup on `Drop`.
- QML pipeline: uses `kani-engine::QmlDocument`, `qml-runtime`,
  `qml-syntax` and `kani-shell` type registration; merges file pragmas with
  builder pragmas; exposes structured diagnostics.
- Windows/frames: headless `kani-session::Session<EventLoop>` plan
  reconciliation and an optional compile-checked `WaylandHost` wrapper over
  `kani-host::ShellHost` (only connects in Wayland mode when a display is
  present); callbacks receive `WindowId`/`SurfaceId`, `WindowKey`, size/scale
  and scenes.
- Reload: injectable `Clock` (`FakeClock`/`SystemClock`), `WatchSource`
  (`PollingFileWatcher` content hashing, `FakeWatcher`), transactional
  generations (previous generation kept if new load fails), persistent state
  hooks, shader reload validation via `kani-render`.
- Integrations: `NativeService`, `KaniSdkAdapter`, `IpcRegistry` handlers,
  `AssetRegistry` providers, `ShaderRegistry`, diagnostics/log/event/frame
  callbacks and optional GPU offscreen preview (`render_offscreen_rgba`, clean
  skip when no adapter).

## Example

```rust
use kani_sdk::{KaniApp, ShutdownPolicy, StepReport};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = KaniApp::builder()
        .with_app_id("org.example.shell")
        .with_shell_root("/path/to/shell")
        .with_config_name("shell.qml")
        .with_shutdown_policy(ShutdownPolicy::Manual)
        .build();
    app.load()?;
    app.start()?;
    let report: StepReport = app.step(16.0)?;
    println!("tick {} frames {}", report.tick, report.frames.len());
    app.stop()?;
    Ok(())
}
```

## Tests

```sh
cargo test -p kani-sdk
```

19 headless tests cover cleanup/Drop, hooks/adapters, lifecycle/diagnostics/
IPC, window plans/Wayland guard, reload generations and shader hooks; GPU
paths skip cleanly without an adapter.

## Limitations

- Window plans are supplied through `WindowPlanProvider` and are not inferred
  automatically from the QML tree.
- One shared root document; per-window content requires a `SceneProvider`.
- Asset/image/font registries are resolution hooks, not automatic loaders for
  the engine/renderer.
- Live Wayland surface rendering is compile-checked only in headless tests.
- `KaniApp` is single-threaded / non-`Send`; multiple apps may coexist on one
  thread.
- Shader hot reload validates WGSL; GLSL/QSB transpilation is not included.

## License

AGPL-3.0-only. See root `LICENSE` and `NOTICE`.
