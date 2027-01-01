// SPDX-License-Identifier: AGPL-3.0-only
//! Pure-Rust scene graph and wgpu renderer for Kani.
//!
//! `kani-render` has no Qt, cxx, QRhi, Wayland or QML dependency. It is built
//! from three layers:
//!
//! * A backend-independent scene graph ([`scene::Scene`]): nodes carry a
//!   [`scene::NodeKind`] (`Group`, `Rect`, `Text`, `Image`, `Shader`, `Shape`,
//!   `Video`), a local transform, opacity, clip rect, stable `z`, visibility,
//!   optional offscreen `Effect`, size and children. [`scene::Scene::resolve`]
//!   traverses the tree and resolves inherited opacity, clip and transform in
//!   painter order.
//! * CPU-side services: [`color`] parsing and gradients, [`image`] decoding
//!   with a byte-budgeted LRU cache and injectable [`image::ImageLoader`],
//!   [`shape`] path flattening/tessellation for `QtQuick.Shapes`, [`text`]
//!   shaping/metrics/wrapping/glyph rasterization with swash plus bounded
//!   glyph/atlas caches, [`shader`] WGSL validation through naga, and [`hot`]
//!   polling shader hot reload with last-good fallback.
//! * A wgpu 27 renderer ([`gpu::Renderer`]): offscreen headless rendering
//!   (`new_headless` + `render_to_rgba`), raw-window-handle 0.6 surface
//!   rendering (`new_surface` + `render_surface`), optional multi-window GPU
//!   sharing through [`gpu::GpuShared`] (`new_surface_with_shared` /
//!   `new_headless_with_shared`), capped/pooled offscreen layers, cache
//!   budgets and hidden/idle reclamation, and [`stats::RenderStats`] counters.
//!
//! ```no_run
//! use kani_render::{Color, NodeKind, Scene, Renderer};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut scene = Scene::new();
//! let rect = scene.push_node(
//!     None,
//!     NodeKind::Rect {
//!         color: Color::parse("#3b82f6")?,
//!         radius: 8.0,
//!         border: None,
//!         gradient: None,
//!     },
//! );
//! scene.set_size(rect, 200.0, 80.0);
//! scene.set_translation(rect, 20.0, 20.0);
//!
//! let mut renderer = Renderer::new_headless(240, 120)?;
//! let pixels = renderer.render_to_rgba(&scene)?;
//! assert_eq!(pixels.len(), 240 * 120 * 4);
//! # Ok(())
//! # }
//! ```

pub mod color;
pub mod gpu;
pub mod hot;
pub mod icon;
pub mod image;
pub mod scene;
pub mod shader;
pub mod shape;
pub mod stats;
pub mod text;

pub use color::{Color, ColorParseError, Gradient, GradientStop};
pub use gpu::{
    CacheConfig, GpuShared, LayerId, ReclaimMode, RenderError, Renderer, SurfaceConfigInfo,
};
pub use hot::{
    parse_shader_file_ref, ShaderClock, ShaderEntryInfo, ShaderFileSystem, ShaderRegistry,
    ShaderReload, SystemClock, SystemFileSystem, SHADER_FILE_PREFIX,
};
pub use icon::{
    default_icon_search_paths, find_theme_icon, find_theme_icon_cached, refresh_icon_caches,
    IconTheme,
};
pub use image::{
    decode_animation_bytes, decode_image_bytes, decode_image_bytes_with_limits,
    decode_svg_bytes_with_diagnostics, decode_svg_bytes_with_limits, decode_svg_bytes_with_size,
    generate_mip_chain,
    is_svg_bytes, load_animation_file, load_image_file, load_image_file_with_limits,
    resize_rgba, AnimationFrame, AnimatedImage, CacheBudget, FrameAnimation, ImageCache,
    ImageData, ImageDecodeLimits, ImageError, ImageLoader,
};
pub use scene::{
    Affine2D, BlurMode, Border, CaptureDef, ClipRect, Effect, EffectParams, ImageFit, ImageSource,
    MaskDef, Node, NodeId, NodeKind, RectF, Scene, ShaderTextureBinding, ShaderTextureSource,
    Transform,
};
pub use shape::{
    ear_clip, flatten_path, parse_svg_path, tessellate, FillRule, FlatContour, LineCap, LineJoin,
    PathCommand, ShapePath, Stroke, TriVertex,
};
pub use shader::{
    looks_like_glsl, translate_glsl_fragment, validate_user_shader, validate_wgsl, GlslUniform,
    GlslUniformKind, ShaderError, TranslatedGlsl, ValidatedShader,
};
pub use stats::{current_rss_bytes, RenderStats};
pub use text::{
    parse_rich_text, parse_rich_text_styled, rich_text_plain, rasterize_color_glyph,
    rasterize_glyph, ColorGlyphBitmap, ColorGlyphCache, FontMetrics, FontStore, GlyphAtlas,
    GlyphBitmap, GlyphCache, GlyphCacheKey, HorizontalAlignment, PositionedGlyph,
    RichTextSpan, SpanStyle, TextElideMode, TextFormat, TextLayout, TextStyle, TextWrapMode,
    VerticalAlignment,
};
