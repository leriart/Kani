# kani-render

Pure-Rust scene graph and `wgpu 27` renderer for the future Kani engine.
The crate has **no Qt, cxx, QRhi, Wayland or QML dependency**; it only depends
on `wgpu`, `raw-window-handle`, `swash`, `fontdb`, `image`, `naga`,
`bytemuck` and `pollster`.

## Layers

| Module | Responsibility |
| --- | --- |
| `scene` | Backend-independent arena scene graph: `Scene`, `NodeId`, `NodeKind` (`Group`, `Rect`, `Text`, `Image`, `Shader`, `Shape`, `Video`), common fields `transform`, `opacity`, `clip`, `z`, `visible`, `effect`, `size`, `children`. `push_node`, `set_*` (including `set_effect`, `set_shape_paths`, `set_video_frame`), `remove`, and `resolve()` for painter-order traversal with inherited transform/opacity/clip and stable `z`. |
| `color` | Non-premultiplied sRGB `Color` parsing (`#rgb`, `#rrggbb`, Qt-style `#aarrggbb`, named basics; CSS `#rrggbbaa` via `parse_css_hex`), linear/radial `Gradient` and stop sampling. |
| `text` | `FontStore` (system fonts via `fontdb` + `register_font_data`), `TextStyle`, shaping with `swash` (kerning/ligatures, multiline, letter spacing), `FontMetrics`, `measure()`/`layout()`, glyph rasterization to 8-bit alpha with quarter-pixel subpixel offsets, LRU byte-budget `GlyphCache`, bounded font-resolution cache and byte-budgeted shelf `GlyphAtlas` with reset/reclaim. |
| `image` | PNG/JPEG/WebP/BMP/GIF decoding through `image` to RGBA8 with dimension/pixel caps and optional downscale, byte/entry-budgeted LRU `ImageCache` (`CacheBudget`), and the injectable `ImageLoader` hook used by `ImageSource::Url`. |
| `shape` | `QtQuick.Shapes` path model: `ShapePath`, `PathCommand` (`MoveTo`, `LineTo`, `Arc`, `CubicTo`, `AngleArc`, `Close`), `Stroke` (caps/joins), SVG path subset parser (`parse_svg_path`), polyline flattening, ear-clipping fill triangulation, stroke tessellation and gradient vertex coloring. |
| `shader` | WGSL validation through `naga` (`validate_wgsl`, `validate_user_shader`) and the documented user-shader interface/template. |
| `hot` | `ShaderRegistry` hot reload: mtime + content-hash polling with injectable `ShaderClock`/`ShaderFileSystem`, path+hash validation cache, last-good-on-error semantics and `@file:<path>` shader sources. |
| `gpu` | `Renderer` with `new_headless(width, height)` (offscreen RGBA8 target) and `new_surface(Arc<T>, width, height)` (`raw-window-handle 0.6` `HasWindowHandle + HasDisplayHandle`), rect, shape, textured-quad, user and effect pipelines, bounded glyph/image/video/pipeline caches, capped pooled offscreen layers, reclaim hooks for hidden/idle windows and readback. |
| `stats` | `RenderStats` (nodes, visible nodes, draw calls, textures/texture bytes, glyph cache/atlas bytes, peaks, evictions, clears, pages, image cache bytes/entries/evictions, GPU texture cache bytes/evictions, layer pool bytes, cache hits/misses, layer acquire/recycle, video counters, font resolution cache, RSS from `/proc/self/statm`, VRAM estimate). |

### Scene model

```rust
let mut scene = Scene::new();
let rect = scene.push_node(None, NodeKind::Rect {
    color: Color::parse("#3b82f6")?,
    radius: 8.0,
    border: None,
    gradient: None,
});
scene.set_translation(rect, 20.0, 20.0);
scene.set_size(rect, 200.0, 80.0);
```

`Scene::resolve()` skips invisible nodes/subtrees, zero-opacity subtrees and
empty clip intersections, composes `T * R * S` transforms down the tree, maps
local clip rects to world-space AABBs and intersects them with ancestor clips,
and orders siblings by ascending `z` using a stable sort (equal `z` keeps
insertion order). `NodeKind::Group` nodes are included in the resolved list
for traversal/statistics but paint nothing.

### Rendering

* Rects: one instanced shader handles solid fill, rounded-corner SDF
  antialiasing, border (color + width) and linear/radial gradients (up to four
  resampled stops). Consecutive rects are batched into a single draw call.
* Text: glyphs are shaped each frame, rasterized once per
  `(font, glyph, size, subpixel bin)` into a byte/entry-bounded LRU glyph cache
  (16 MiB default), packed in a byte-budgeted shelf atlas (2048x2048, 16 MiB
  default) and drawn as batched textured quads multiplied by the text color and
  inherited opacity. If the atlas fills mid-frame the overflow is diagnosed and
  the atlas is reclaimed at the next frame boundary (never mid-frame, so queued
  UVs stay valid); glyphs that overflow for a single frame are skipped rather
  than panicking. Consecutive text with the same atlas shares one draw call.
* Images: decoded lazily once per painted source (CPU LRU cache, default 64 MiB
  / 128 entries), uploaded once (GPU texture cache keyed by
  `ImageSource::cache_key()`, default 64 MiB budget with LRU eviction of
  textures unused by the current frame), and fitted with `Fill`, `Contain`,
  `Cover`, `None`, `ScaleDown` or `Tile`. Consecutive quads sharing a texture
  are batched. Decode limits default to max dimension 8192 / max 64 MP and can be
  tightened or given a downscale box via `ImageDecodeLimits`.
* User shaders: must be valid WGSL with `vs_main` and `fs_main` and the uniform
  layout described in `shader::USER_SHADER_TEMPLATE`. Invalid shaders are
  reported in `Renderer::diagnostics()` and skipped; pipeline validation errors
  are captured through a wgpu error scope instead of panicking. User pipelines
  are cached by source/format hash in a bounded LRU (64 default). A node's
  `wgsl` may be `"@file:<path>"` to use a file-backed shader managed by
  `Renderer::shader_registry()`; the renderer polls tracked files and reloads
  changed shaders in place on the next frame. `Renderer::reload_shader(path)`
  reloads immediately. Validation uses `naga`; an invalid edit keeps the last
  good source/pipeline and records a diagnostic (never removes the working
  pipeline or panics).
* Shapes: `NodeKind::Shape { paths }` flattens `ShapePath` commands (lines,
  cubic Beziers, SVG endpoint arcs, center/sweep `PathAngleArc`, SVG path
  data and polylines), triangulates fills with ear clipping (solid color or
  linear/radial gradient sampled per vertex) and tessellates strokes with
  cap/join handling. All shape triangles in a run are uploaded in one vertex
  buffer and drawn by the WGSL `shape` pipeline with per-vertex color and
  clip.
* Effects: `Node.effect: Option<Effect>` (mapped from `MultiEffect` and
  `layer.effect`) renders the node plus its subtree into an offscreen layer,
  optionally runs a separable Gaussian blur (horizontal + vertical passes),
  generates a tinted/offset shadow silhouette, blurs it, and composites
  shadow + content with brightness/contrast/saturation/colorization. All
  intermediate layers come from the offscreen layer pool and are released
  back after the frame is submitted. `ShaderEffect` uniform arrays are
  uploaded through the existing `UserUniforms` interface; video frames use
  cached `RGBA8` textures that upload in place on sequence changes and can be
  released with `Renderer::release_video_texture`.
* Offscreen layers: `acquire_offscreen_layer`, `render_to_layer`,
  `read_layer_rgba`, `release_offscreen_layer`. Requests larger than the
  configured maximum dimension (8192 default) fail with `RenderError::InvalidSize`.
  Releases go back to a pool capped by both layer count (8 default) and bytes
  (32 MiB default); excess layers are dropped. Re-acquiring a matching size
  increments `layers_recycled`. `set_layer_limits`, `trim_layer_pool` and
  `clear_layer_pool` control/release pooled textures.

### Cache limits, reclamation and remote images

`Renderer::cache_config()` / `Renderer::configure_caches(CacheConfig)` expose
and apply all bounds: `CacheBudget { max_bytes, max_entries, max_texture_bytes }`
for CPU/GPU images, glyph cache entries/bytes, atlas size/budget, font
resolution cache size, GPU texture budget, user pipeline cache, video texture
count, offscreen layer pool count/bytes/max dimension and shader poll interval.
Resizing the atlas recreates its GPU texture and drops the old one.

`Renderer::reclaim_glyph_cache()` frees glyph cache/atlas CPU memory,
`rebuild_glyph_atlas()` recreates the atlas GPU texture (dropping the old one),
`release_unused_textures()` releases GPU image/video textures untouched by the
last frame, and `reclaim(ReclaimMode::{Trim,Hidden})` bundles them.
`Renderer::on_hidden()` clears CPU/GPU image caches, video textures, glyph CPU
caches and the layer pool; `Renderer::on_frame_idle(idle_frames)` trims unused
GPU resources and frees glyph CPU memory on idle frames and drops image caches
after 8 idle frames. `Renderer::clear_image_cache()` drops all CPU/GPU image
entries; `release_image_texture(key)`, `invalidate_image(key)` and
`image_texture_generation(key)` allow targeted release/invalidation and detect
stale texture references. GPU texture generations increase on every upload.

Images are only decoded/uploaded lazily when a painted node references them, so
large scenes do not preload all images at once. `ImageSource::Url(url)` is
supported through the injectable `ImageLoader` trait
(`Renderer::set_image_loader` / `ImageCache::set_loader`); the crate performs
no network I/O itself and reports a diagnostic when a URL is painted without a
loader. A loader can perform HTTP/file/cache fetching and return RGBA bytes;
the result is cached under `url:<url>` and validated before upload.

### Shader hot reload

`ShaderRegistry` tracks shader files (bounded entry/validation cache),
polling modification time and content hash with injectable `ShaderClock` and
`ShaderFileSystem` implementations (`SystemClock`/`SystemFileSystem` are the
defaults). Start/stop/interval are configurable via `set_poll_interval_ms`;
`poll()` returns per-file `ShaderReload` outcomes. Validation is cached by
`(path, hash)`. On a valid change the generation increments and the active
source updates; on an invalid change the last good source/pipeline stays active
and an error diagnostic is recorded. The renderer calls `poll_shader_reloads()`
at frame start and exposes `reload_shader(path)` for immediate reloads. Tests
cover fake-clock/fake-FS reloads and real temp files under the OS temporary directory.
* Text: `TextStyle` carries `horizontal_alignment`, `vertical_alignment`,
  `wrap_mode`, `elide` and `max_lines`; `FontStore::layout_with_options`
  performs word/anywhere wrapping, ellipsis elision and line caps, and the
  renderer offsets glyphs inside the node box.
* Clipping is performed in the fragment shaders against the world-space clip
  rectangle; opacity is applied as alpha scaling down the tree.

### Color hex convention

`Color::parse` follows Qt `QColor`-style hex strings: 3 digits (`#rgb`), 6
digits (`#rrggbb`) and 8 digits interpreted as **`#aarrggbb`** (alpha first).
CSS's `#rrggbbaa` ordering is available explicitly with
`Color::parse_css_hex`.

### User shader interface

```wgsl
struct Uniforms {
    transform: vec4<f32>,          // m00, m01, m10, m11 (local -> world)
    translation_size: vec4<f32>,   // tx, ty, width, height (local pixels)
    viewport_opacity: vec4<f32>,   // viewport width, height, opacity, 0
    clip: vec4<f32>,               // world clip rect x, y, w, h
    params: array<vec4<f32>, 8>,   // node uniforms (up to 32 floats), zero padded
};
@group(0) @binding(0) var<uniform> u: Uniforms;
```

The vertex stage receives only `@builtin(vertex_index)` (4-vertex triangle
strip) and must write `@builtin(position)` plus whatever varyings the fragment
stage needs. See `shader::USER_SHADER_TEMPLATE` for a complete working example.

## Testing

```sh
cargo test -p kani-render
```

All logic tests are headless and require no display, audio, compositor or GPU.
GPU tests attempt `Renderer::new_headless`; if no adapter is available they
print a clear skip message and return without failing. When an adapter exists
(including software Vulkan/GL), the tests verify rect/gradient/border/clip/z
rendering, text glyphs, image fit and caching, user shader rendering and
diagnostics, and offscreen layer recycling. GPU tests within the crate are
serialized through a mutex because software backends can deadlock when several
devices are created concurrently.

## Known limitations

* Text shaping uses one resolved font per text node (no per-script fallback
  chain) and Latin script inference; complex-script itemization and bidi are
  left to a future integration. Glyph layout is not cached across frames.
  Wrapping/elision shapes candidate lines on demand and uses a simple “…” 
  ellipsis; rich/styled text formats are treated as plain text.
* Gradients upload four resampled stops per rect; gradients with more than four
  stops are approximated by uniform resampling. Shape gradient colors are
  sampled per vertex (exact for linear gradients, piecewise-linear for radial
  gradients).
* Shape fills assume simple polygons (no holes or self-intersection
  resolution); SVG arcs ignore x-axis rotation; stroke joins are approximated
  by segment quads plus round fans for `Round`; shape edges are not
  antialiased (no MSAA) and caps/joins for non-round styles are basic.
* Effects use full-frame offscreen layers (not tight node-bound layers) and
  render nested effects recursively; a scene with many large effects can
  allocate several frame-sized textures per visible effect. `MultiEffect`
  masking (`maskEnabled`/`maskSource`) is not implemented. Shadow/content
  compositing runs one extra fullscreen pass when color adjustments or shadows
  are active.
* Local clips are transformed to world-space AABBs; rotated clips are therefore
  conservative (the bounding box) rather than exact rotated rectangles.
* The glyph atlas is a single byte-budgeted shelf page (2048×2048, 16 MiB
  default) rather than multi-page. If one frame needs more glyph pixels than fit
  in the page, overflowing glyphs are skipped with a diagnostic; the page is
  reset at the next frame boundary (bounded memory, not unbounded growth). Call
  `Renderer::clear_glyph_cache()` or `reclaim_glyph_cache()` to reclaim earlier;
  `rebuild_glyph_atlas()` drops/recreates the GPU atlas texture.
* Image cache keys come from `ImageSource::cache_key()` (`path:...`,
  `bytes:<key>` or `url:<url>`). Changing a file or reusing a byte key with
  different data requires `invalidate_image(key)` or `clear_image_cache()`.
  Video textures are keyed separately by their `NodeKind::Video.key`; call
  `release_video_texture(key)` or `clear_image_cache()` to free them. URL
  sources require an injected `ImageLoader`; no HTTP client is bundled.
* Shader hot reload is polling based (no OS watcher); changes are observed on
  the next poll/frame after the poll interval or via `reload_shader`. Only
  user shader files (`@file:` / registry) are reloaded; built-in pipelines are
  compiled into the binary.
* `ImageLoader` calls are synchronous on the render thread; an integration that
  needs async network fetches can perform them in a background worker and
  return cached bytes from its loader implementation.
* Video nodes render host-supplied RGBA frames through a plain frame API; there
  is no decoder/codec integration in this crate, and `AnimatedImage` GIFs
  without host frames decode only the first frame through the image crate.
* Textures are uploaded without mipmaps; minification uses linear filtering.
* Surface creation needs a real window/display handle; `new_surface` verifies
  adapter/surface compatibility, but presentation testing belongs to the
  Wayland/desktop integration.
* No blend modes other than source-alpha blending, no depth buffer, and no
  MSAA.

## License

AGPL-3.0-only (see the repository `LICENSE` and `NOTICE`).
