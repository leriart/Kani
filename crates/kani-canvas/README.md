# kani-canvas

Pure-Rust recording and software rasterizer for the **Canvas 2D** API used by
`Canvas` items in QML shells (Kabuto Shell uses it in 29 files: bar,
visualizer and skins). It has no Qt, QML, Wayland, wgpu, display or audio
dependency: it records a deterministic display list and rasterizes it in
memory with `tiny-skia` into tightly packed RGBA8 (`CanvasImage`).

## API overview

- `Canvas` / `CanvasContext`: state stack (`save`/`restore`), transforms
  (`translate`, `scale`, `rotate`, `transform`, `setTransform`,
  `resetTransform`), `globalAlpha`, `globalCompositeOperation`, line
  styles/dashes, shadows, `fillStyle`/`strokeStyle` (CSS colors, linear/radial
  gradients, patterns), paths (`beginPath`, `moveTo`, `lineTo`,
  `quadraticCurveTo`, `bezierCurveTo`, `arc`, `arcTo`, `ellipse`, `rect`,
  `roundRect`, `closePath`), `fill`/`stroke`/`clip`, `fillRect`/`strokeRect`/
  `clearRect`, text (`fillText`, `strokeText`, `measureText`, font/alignment/
  baseline), images (`drawImage` with RGBA/PNG/source/dest rects),
  `getImageData`/`putImageData`/`createImageData`, `createLinearGradient`,
  `createRadialGradient`, `createPattern`, `reset`.
- Output: `rasterize() -> &CanvasImage`, `to_scene_image() -> CanvasImage`,
  dirty tracking, `CanvasStats`, `CanvasLimits` (default 8192 px / 16M px
  guard), diagnostics, `resize()`, `register_font_data()`.
- `CanvasRecorder`: typed command bridge (`apply(CanvasCall)`) for
  `qml-runtime` without embedding JavaScript in this crate. Outcomes:
  `None`, `TextMetrics`, `ImageData`, `Gradient`, `Pattern`.
- Rasterizer: `tiny-skia` paths/fills/strokes/clips/gradients/alpha/
  composites/shadows; text via `fontdb` + `swash` with a deterministic fallback
  when no font is available.
- Deterministic frame cache and command/stat counters for headless tests.

## Tests

```sh
cargo test -p kani-canvas
```

36 tests cover rects/paths/arcs/beziers/roundRect, fills/strokes/caps/dash,
transforms/save-restore, nested clips, gradients, alpha/compositing
(`source-over`, `source-in`, `destination-out`, `lighter`), `drawImage`,
patterns, image-data round-trips, text metrics/fallback/real fonts, shadows,
reset/determinism, command bridge and malformed/non-finite arguments.

## Limitations

- Shadows apply to paths/rects/text, not `drawImage`; blur is two box-blur
  passes.
- Radial gradients with `r0 > 0` and offset centers approximate stops.
- Text uses a single face and LTR shaping; `direction` only affects start/end
  alignment; bounding boxes are approximate.
- `repeat-x`/`repeat-y` are approximated; `Path2D`, `createConicGradient`,
  CSS filters, `OffscreenCanvas` and `isPointInPath` are not implemented.
- 8-digit hex colors follow CSS `#rrggbbaa` order (not Qt `#aarrggbb`).

## License

AGPL-3.0-only. See root `LICENSE` and `NOTICE`.
