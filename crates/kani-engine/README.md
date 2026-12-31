# kani-engine

Integration layer between Kani's pure-Rust QML runtime and its wgpu renderer.
It contains no Qt, `cxx-qt` or QRhi dependency.

- `qml-runtime` evaluates QML (bindings, timers, animations, imports,
  containers, optional QuickJS).
- `bridge::QmlDocument` registers the visual types (`Item`, `Rectangle`,
  `Text`, `Image`, `AnimatedImage`, `ShaderEffect`, `MouseArea`,
  `Gradient*`, `Shape`/`ShapePath`/`Path*`, `MultiEffect`, `Video`,
  `VideoOutput`, `MediaPlayer`, `Canvas` placeholder) and snapshots the QML
  object tree into a `kani_render::Scene` (color, radius, grouped border,
  `font.*`, image fit, multi-stop gradients, shape paths,
  `MultiEffect`/`layer.effect`, `ShaderEffect` uniforms, text alignment/wrap/
  elide, RGBA video frames, transforms, opacity, clip and z).
- `preprocess` rewrites known namespace enum constants (`Text.AlignHCenter`,
  `Gradient.Horizontal`, `PathArc.Clockwise`, `Shape.CurveRenderer`,
  `Image.PreserveAspectCrop`, `Font.DemiBold`, ...) to numeric values before
  loading, without modifying `qml-runtime`.
- `kani-render` draws the scene with wgpu (offscreen or a Wayland surface).
- `shell::ShellRuntime` wraps `kani-runtime` (`Quickshell` types,
  `Variants`, `Quickshell.screens`, native windows), loads a shell, builds the
  window manifest (`PanelWindow`, `FloatingWindow`, `PopupWindow`), converts
  it into a `kani_session::SessionPlan` (bar/dock/wallpaper/visualizer/corner/
  notch/popup/utility roles, anchors, margins, exclusive zone, layer,
  namespace, output, DPI, Region click-through masks and popup anchor data)
  and builds isolated per-window scenes (`scene_for_window`).
- `kani-wayland` supplies the `raw-window-handle 0.6` `SurfaceHandle` used for
  live layer-shell/xdg surfaces.

## Binaries

### `kani-engine-render`

Offscreen `.qml` to PNG render for visual tests and debugging. Without a file
it renders an animated rectangle + text demo.

```sh
cargo run -p kani-engine --bin kani-engine-render -- \
    --tick 500 --out /tmp/demo.png --diagnostics
cargo run -p kani-engine --bin kani-engine-render -- --width 640 --height 360 shell.qml
```

### `kani-engine-window`

Opens a live layer-shell surface and presents a QML document until the
compositor closes it or Escape is pressed. It only connects to Wayland when
explicitly run; tests never invoke it.

```sh
cargo run -p kani-engine --bin kani-engine-window -- \
    --namespace kani-rs-demo --layer overlay --width 320 --height 180 \
    [--qml shell.qml] [--output DP-1]
```

## Tests

```sh
cargo test -p kani-engine
```

- `tests/bridge.rs`: QML → scene mapping (borders, grouped fonts, relative
  images, clip/opacity/z, `ShaderEffect` uniforms, gradients, shapes,
  `MultiEffect`, text layout, video frames) plus offscreen wgpu pixel checks
  (skipped cleanly without an adapter).
- `tests/shell.rs`: manifest → session plan for multi-window fixtures
  (`ShellRoot`/`PanelWindow`/`FloatingWindow`/`PopupWindow`, Region masks,
  popup anchors, DPI 1.5), pure manifest helpers, isolated per-window scenes
  and full Kabuto `shell.qml` on 1 and 2 screens when the corpus is present.
- Fixtures: `tests/fixtures/demo.qml` and `tile.png`.

## Current limits

- The bridge snapshots the scene per frame (`sync()` rebuilds the scene);
  incremental node reconciliation and cross-frame text caches are not wired
  yet.
- `ShaderEffect` accepts complete WGSL (`wgsl`/`shaderSource` with
  `vs_main`/`fs_main` and the `kani-render` uniform layout); GLSL/QSB shaders
  (`vertexShader`/`fragmentShader`) are rejected with a diagnostic and the
  node falls back to a group. Uniforms follow numeric/bool/color/array
  declarations order, which must match the shader's `params`.
- Rectangle gradients support vertical/horizontal orientation and
  multi-stop (renderer resamples to four stops); `LinearGradient`/
  `RadialGradient` use shape-local coordinates.
- `Shape` fill uses ear clipping (simple polygons, no holes); strokes have
  basic caps/joins; `PathSvg` supports `M/L/H/V/A/C/Q/Z` without arc rotation;
  `PathPolyline.path` accepts point/map/object arrays.
- `MultiEffect` implements separable blur, offset shadow, brightness/
  contrast/saturation/colorization; `maskEnabled`/`maskSource` are ignored and
  effects use full-frame offscreen layers.
- `AnimatedImage` without injected frames renders the first frame; `Video`/
  `AnimatedImage` use the RGBA frame API
  (`QmlDocument::set_video_frame`/`remove_video_frame`); `MediaPlayer`/
  `VideoOutput`/`Canvas` are placeholders in the scene bridge.
- Text uses one font per node and a plain `...` ellipsis; rich text and
  multi-line height metrics are limited.
- `ShellRuntime::session_plan` keeps `PopupWindow` entries in
  `entries`/`popups` (role `Popup`) and opens them through
  `Session::open_popup` once a parent is mapped; other `PanelWindow` roles map
  to `Utility`.
- Manifest scale `1.0` maps to `scale: None` to inherit screen DPR; explicit
  non-1.0 values are preserved.

## License

AGPL-3.0-only. See root `LICENSE` and `NOTICE`.
