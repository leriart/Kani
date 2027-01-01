// SPDX-License-Identifier: AGPL-3.0-only
//! wgpu 27 renderer for [`crate::scene::Scene`].
//!
//! Two entry points are provided:
//!
//! * [`Renderer::new_headless`] creates an offscreen RGBA8 target that works
//!   without a display as long as a wgpu adapter is available (for example a
//!   software Vulkan/GL adapter). Rendering can be read back with
//!   [`Renderer::render_to_rgba`].
//! * [`Renderer::new_surface`] accepts any `Arc<T>` where `T` implements
//!   `raw-window-handle 0.6`'s `HasWindowHandle + HasDisplayHandle`, creates a
//!   `wgpu::Surface`, and draws with [`Renderer::render_surface`]. Wayland
//!   integration is expected to pass its `SurfaceHandle` here.
//! * Multi-window hosts should create one [`GpuShared`] and use
//!   [`Renderer::new_surface_with_shared`] / [`Renderer::new_headless_with_shared`]
//!   so all windows share one `wgpu::Instance`/adapter/device/queue, the
//!   compiled built-in shader pipelines (cached per target texture format) and
//!   the parsed font database. Surfaces, swapchains, caches and statistics
//!   remain per-renderer.
//!
//! Rendering is painter-ordered: nodes are visited in the order produced by
//! [`Scene::resolve`] (stable `z`), consecutive rects are batched into one
//! instanced draw call, and consecutive quads (glyphs or images) sharing a
//! texture are batched as well. Offscreen layers are pooled and recycled by
//! size. Text glyphs are rasterized with swash into a CPU bitmap cache plus a
//! packed atlas texture; images are decoded with the `image` crate and cached
//! both on the CPU and as GPU textures.
//!
//! Limitations are documented in `crates/kani-render/README.md`.

use crate::color::{Color, Gradient};
use crate::hot::{ShaderRegistry, ShaderReload, parse_shader_file_ref};
use crate::image::{
    CacheBudget, ImageCache, ImageData, ImageDecodeLimits, ImageLoader, generate_mip_chain,
};
use crate::scene::{
    BlurMode, CaptureDef, Effect, EffectParams, ImageFit, ImageSource, NodeKind, RectF,
    ResolvedNode, Scene, ShaderTextureSource,
};
use crate::shader::{MAX_USER_UNIFORM_VECTORS, MAX_USER_UNIFORMS, validate_user_shader};
use crate::shape::{TriVertex, tessellate};
use crate::stats::{RenderStats, current_rss_bytes};
use crate::text::{
    ColorGlyphCache, FontStore, GlyphAtlas, GlyphCache, GlyphCacheKey, HorizontalAlignment,
    PositionedGlyph, VerticalAlignment, rasterize_color_glyph, rasterize_glyph,
};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};
use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, mpsc};
use wgpu::util::DeviceExt;

const RECT_WGSL: &str = include_str!("shaders/rect.wgsl");
const QUAD_WGSL: &str = include_str!("shaders/quad.wgsl");
const SHAPE_WGSL: &str = include_str!("shaders/shape.wgsl");
const BLUR_WGSL: &str = include_str!("shaders/blur.wgsl");
const SHADOW_WGSL: &str = include_str!("shaders/shadow.wgsl");
const COMPOSITE_WGSL: &str = include_str!("shaders/composite.wgsl");
const ATLAS_SIZE: u32 = 2048;
/// Maximum sampler2D textures bound to one user shader draw.
const MAX_USER_TEXTURES: usize = 4;
const ATLAS_KEY: &str = "__glyph_atlas__";
/// Default upper bound on pooled offscreen layer textures.
pub const DEFAULT_LAYER_POOL_MAX_LAYERS: usize = 8;
/// Default byte budget for pooled offscreen layer textures (32 MiB).
pub const DEFAULT_LAYER_POOL_MAX_BYTES: u64 = 32 * 1024 * 1024;
/// Default maximum width/height accepted by `acquire_offscreen_layer`.
pub const DEFAULT_MAX_LAYER_DIMENSION: u32 = 8192;
/// Default maximum number of cached user shader pipelines.
pub const DEFAULT_USER_PIPELINE_CACHE_MAX: usize = 64;
/// Default maximum number of live video frame textures.
pub const DEFAULT_VIDEO_TEXTURE_MAX: usize = 32;

/// Renderer creation or frame error.
#[derive(Clone, Debug)]
pub enum RenderError {
    /// No suitable wgpu adapter was found.
    NoAdapter(String),
    /// Device creation failed.
    Device(String),
    /// Surface creation or presentation failed.
    Surface(String),
    /// Invalid target/scene dimensions.
    InvalidSize(u32, u32),
    /// Offscreen readback failed.
    Readback(String),
    /// Operation is not valid for this renderer's target kind.
    Unsupported(&'static str),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RenderError::NoAdapter(m) => write!(f, "no GPU adapter available: {m}"),
            RenderError::Device(m) => write!(f, "GPU device error: {m}"),
            RenderError::Surface(m) => write!(f, "GPU surface error: {m}"),
            RenderError::InvalidSize(w, h) => write!(f, "invalid render size {w}x{h}"),
            RenderError::Readback(m) => write!(f, "readback failed: {m}"),
            RenderError::Unsupported(m) => write!(f, "unsupported operation: {m}"),
        }
    }
}

impl std::error::Error for RenderError {}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct FrameUniform {
    viewport: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct RectInstance {
    matrix: [f32; 4],
    translation: [f32; 2],
    size: [f32; 2],
    color: [f32; 4],
    clip: [f32; 4],
    aux: [f32; 4],
    grad0: [f32; 4],
    grad1: [f32; 4],
    stops: [[f32; 4]; 4],
    stop_pos: [f32; 4],
    border_color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct QuadInstance {
    matrix: [f32; 4],
    translation: [f32; 2],
    size: [f32; 2],
    color: [f32; 4],
    clip: [f32; 4],
    uv_rect: [f32; 4],
    flags: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct ShapeVertexGpu {
    position: [f32; 2],
    color: [f32; 4],
    clip: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct BlurParams {
    step: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct ShadowParams {
    offset_opacity: [f32; 4],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct CompositeParams {
    adjust: [f32; 4],
    colorization: [f32; 4],
    /// x shadow_present, y mask_present, z mask_invert, w operation kind
    flags: [f32; 4],
    /// minimumInput, maximumInput, minimumOutput, maximumOutput
    levels: [f32; 4],
    /// gamma, threshold, smoothness, displacement
    misc: [f32; 4],
    /// blend mode, zoom, radius/uv, angle/length
    misc2: [f32; 4],
    /// center/offset x, y, perspective grid, reserved
    misc3: [f32; 4],
    persp0: [f32; 4],
    persp1: [f32; 4],
}

impl Default for CompositeParams {
    fn default() -> Self {
        Self {
            adjust: [0.0, 0.0, 1.0, 0.0],
            colorization: [1.0, 1.0, 1.0, 1.0],
            flags: [0.0, 0.0, 0.0, 0.0],
            levels: [0.0, 1.0, 0.0, 1.0],
            misc: [1.0, 0.0, 0.0, 0.0],
            misc2: [0.0, 1.0, 0.0, 0.0],
            misc3: [0.5, 0.5, 0.0, 0.0],
            persp0: [1.0, 0.0, 0.0, 0.0],
            persp1: [0.0, 1.0, 0.0, 1.0],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct UserUniforms {
    transform: [f32; 4],
    translation_size: [f32; 4],
    viewport_opacity: [f32; 4],
    clip: [f32; 4],
    params: [[f32; 4]; MAX_USER_UNIFORM_VECTORS],
}

const RECT_ATTRS: [wgpu::VertexAttribute; 14] = wgpu::vertex_attr_array![
    0 => Float32x4,
    1 => Float32x2,
    2 => Float32x2,
    3 => Float32x4,
    4 => Float32x4,
    5 => Float32x4,
    6 => Float32x4,
    7 => Float32x4,
    8 => Float32x4,
    9 => Float32x4,
    10 => Float32x4,
    11 => Float32x4,
    12 => Float32x4,
    13 => Float32x4
];

const QUAD_ATTRS: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
    0 => Float32x4,
    1 => Float32x2,
    2 => Float32x2,
    3 => Float32x4,
    4 => Float32x4,
    5 => Float32x4,
    6 => Float32x4
];

const SHAPE_ATTRS: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![
    0 => Float32x2,
    1 => Float32x4,
    2 => Float32x4
];

/// Wrapper that lets wgpu own a surface target built from a shared handle.
struct WindowHolder<T>(Arc<T>);

impl<T: HasWindowHandle> HasWindowHandle for WindowHolder<T> {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.0.window_handle()
    }
}

impl<T: HasDisplayHandle> HasDisplayHandle for WindowHolder<T> {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        self.0.display_handle()
    }
}

struct OffscreenTarget {
    width: u32,
    height: u32,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

struct SurfaceState {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
}

struct GpuTexture {
    #[allow(dead_code)]
    texture: wgpu::Texture,
    #[allow(dead_code)]
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
    width: u32,
    height: u32,
    /// Total GPU bytes across the base level and its mip chain.
    bytes: u64,
    /// Frame counter of the last frame that referenced this texture.
    last_used_frame: u64,
    /// Monotonic generation unique per texture upload (generation safety for
    /// callers that keep their own references to key -> texture).
    generation: u64,
}

struct VideoTexture {
    gpu: GpuTexture,
    sequence: u64,
    last_used_frame: u64,
    /// Hash of the last uploaded tightly packed RGBA frame.
    frame_hash: u64,
}

struct CachedUserPipeline {
    pipeline: wgpu::RenderPipeline,
    last_used_tick: u64,
}

/// Runtime cache/limit configuration for [`Renderer`].
///
/// All limits are enforced lazily at insertion/eviction points. Defaults match
/// the historical renderer behavior except that GPU image textures, glyph CPU
/// cache and offscreen layer pools are now bounded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheConfig {
    /// CPU image cache byte/entry budget and GPU image texture byte budget.
    pub image_budget: CacheBudget,
    /// Decoded-image dimension/pixel caps and optional downscale box.
    pub image_decode_limits: ImageDecodeLimits,
    /// CPU glyph bitmap cache entry limit.
    pub glyph_cache_max_entries: usize,
    /// CPU glyph bitmap cache byte budget.
    pub glyph_cache_max_bytes: usize,
    /// Square glyph atlas dimension (clamped so allocation <= atlas_max_bytes).
    pub atlas_size: u32,
    /// Glyph atlas pixel byte budget.
    pub atlas_max_bytes: usize,
    /// Font style resolution cache entry limit.
    pub font_resolve_cache_limit: usize,
    /// Maximum cached user shader pipelines.
    pub user_pipeline_cache_max: usize,
    /// Maximum live video textures.
    pub video_texture_max: usize,
    /// Maximum pooled offscreen layers.
    pub layer_pool_max_layers: usize,
    /// Maximum pooled offscreen layer bytes.
    pub layer_pool_max_bytes: u64,
    /// Maximum offscreen layer width/height.
    pub max_layer_dimension: u32,
    /// Shader hot-reload poll interval in milliseconds.
    pub shader_poll_interval_ms: u64,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            image_budget: CacheBudget::default(),
            image_decode_limits: ImageDecodeLimits::default(),
            glyph_cache_max_entries: 4096,
            glyph_cache_max_bytes: crate::text::DEFAULT_GLYPH_CACHE_BYTES,
            atlas_size: ATLAS_SIZE,
            atlas_max_bytes: crate::text::DEFAULT_GLYPH_ATLAS_BYTES,
            font_resolve_cache_limit: crate::text::DEFAULT_FONT_RESOLVE_CACHE,
            user_pipeline_cache_max: DEFAULT_USER_PIPELINE_CACHE_MAX,
            video_texture_max: DEFAULT_VIDEO_TEXTURE_MAX,
            layer_pool_max_layers: DEFAULT_LAYER_POOL_MAX_LAYERS,
            layer_pool_max_bytes: DEFAULT_LAYER_POOL_MAX_BYTES,
            max_layer_dimension: DEFAULT_MAX_LAYER_DIMENSION,
            shader_poll_interval_ms: crate::hot::DEFAULT_SHADER_POLL_INTERVAL_MS,
        }
    }
}

/// Level of cache reclamation to perform on idle frames or hidden windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReclaimMode {
    /// Release GPU textures not touched by the last frame, trim the offscreen
    /// layer pool and drop the CPU glyph atlas allocation.
    Trim,
    /// Additionally clear the CPU image cache, glyph cache, video textures and
    /// the whole layer pool (used when a window is hidden/minimized).
    Hidden,
}

struct LayerTexture {
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

enum Pending {
    None,
    Rects(Vec<RectInstance>),
    Shapes(Vec<ShapeVertexGpu>),
    Quads {
        key: String,
        bind_group: wgpu::BindGroup,
        instances: Vec<QuadInstance>,
    },
}

enum Command {
    Rects {
        offset: u64,
        size: u64,
        count: u32,
    },
    Shapes {
        offset: u64,
        size: u64,
        count: u32,
    },
    Textured {
        offset: u64,
        size: u64,
        count: u32,
        bind_group: wgpu::BindGroup,
    },
    User {
        pipeline: wgpu::RenderPipeline,
        bind_group: wgpu::BindGroup,
    },
    Overlay {
        pipeline: wgpu::RenderPipeline,
        bind_groups: Vec<wgpu::BindGroup>,
    },
}

struct VertexArena {
    buffer: Option<wgpu::Buffer>,
    capacity: u64,
}

impl VertexArena {
    fn new() -> Self {
        Self {
            buffer: None,
            capacity: 0,
        }
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[u8]) -> wgpu::Buffer {
        let len = data.len() as u64;
        if self.buffer.is_none() || self.capacity < len {
            let capacity = len.next_power_of_two().max(4096);
            self.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("kani-render frame vertices"),
                size: capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.capacity = capacity;
        }
        let buffer = self.buffer.as_ref().expect("arena buffer allocated");
        queue.write_buffer(buffer, 0, data);
        buffer.clone()
    }

    fn clear(&mut self) {
        self.buffer = None;
        self.capacity = 0;
    }
}

struct UniformSlot {
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct LayoutCacheKey {
    text: String,
    family: String,
    font_size_bits: u32,
    weight: u16,
    italic: bool,
    letter_spacing_bits: u32,
    line_height_bits: Option<u32>,
    subpixel: bool,
    rich_text: bool,
    horizontal: u8,
    vertical: u8,
    wrap: u8,
    elide: u8,
    max_lines: Option<usize>,
    max_width_bits: Option<u32>,
}

const LAYOUT_CACHE_MAX: usize = 512;

fn layout_cache_key(
    style: &crate::text::TextStyle,
    text: &str,
    max_width: Option<f32>,
    max_lines: Option<usize>,
) -> LayoutCacheKey {
    LayoutCacheKey {
        text: text.to_string(),
        family: style.font_family.clone(),
        font_size_bits: style.font_size.to_bits(),
        weight: style.weight,
        italic: style.italic,
        letter_spacing_bits: style.letter_spacing.to_bits(),
        line_height_bits: style.line_height.map(f32::to_bits),
        subpixel: style.subpixel,
        rich_text: style.rich_text,
        horizontal: style.horizontal_alignment as u8,
        vertical: style.vertical_alignment as u8,
        wrap: style.wrap_mode as u8,
        elide: style.elide as u8,
        max_lines,
        max_width_bits: max_width.map(f32::to_bits),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PassTarget {
    Main,
    Layer(u64),
}

struct PassPlan {
    target: PassTarget,
    viewport: [u32; 2],
    commands: Vec<Command>,
    vertex_data: Vec<u8>,
    vertex_base: u64,
}

struct PreparedFrame {
    passes: Vec<PassPlan>,
    buffer_bytes: u64,
    effect_layers: Vec<LayerId>,
}

struct PassBuilder {
    commands: Vec<Command>,
    pending: Pending,
    vertex_data: Vec<u8>,
    buffer_bytes: u64,
}

impl PassBuilder {
    fn new() -> Self {
        Self {
            commands: Vec::new(),
            pending: Pending::None,
            vertex_data: Vec::new(),
            buffer_bytes: 0,
        }
    }
}

/// Offscreen layer handle returned by [`Renderer::acquire_offscreen_layer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LayerId(pub u64);

/// Configuration summary of a created surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SurfaceConfigInfo {
    pub width: u32,
    pub height: u32,
    pub format: wgpu::TextureFormat,
}

/// Shared GPU resources for multiple renderers/windows.
///
/// A process showing many windows should create one `GpuShared` and pass it to
/// [`Renderer::new_surface_with_shared`] / [`Renderer::new_headless_with_shared`]
/// for every window. All renderers then use the same `wgpu::Instance`, adapter,
/// device and queue, share compiled built-in shader pipelines per target
/// format, and share the parsed system font database. Surface swapchains and
/// per-window caches/counters remain independent.
#[derive(Clone)]
pub struct GpuShared {
    inner: Arc<GpuSharedInner>,
}

struct SharedAtlasState {
    atlas: GlyphAtlas,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    bind_groups: HashMap<wgpu::TextureFormat, wgpu::BindGroup>,
    overflowed: bool,
}

struct SharedLayerPool {
    layers: Vec<LayerTexture>,
    max_layers: usize,
    max_bytes: u64,
}

impl SharedLayerPool {
    fn new(max_layers: usize, max_bytes: u64) -> Self {
        Self {
            layers: Vec::new(),
            max_layers,
            max_bytes,
        }
    }

    fn bytes(&self) -> u64 {
        self.layers
            .iter()
            .map(|l| l.width as u64 * l.height as u64 * 4)
            .sum()
    }

    fn trim(&mut self) {
        while self.layers.len() > self.max_layers || self.bytes() > self.max_bytes {
            if self.layers.is_empty() {
                break;
            }
            self.layers.remove(0);
        }
    }

    fn acquire(
        &mut self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> (LayerTexture, bool) {
        if let Some(pos) = self
            .layers
            .iter()
            .position(|l| l.width == width && l.height == height && l.format == format)
        {
            return (self.layers.remove(pos), true);
        }
        (create_layer_texture(device, width, height, format), false)
    }

    fn release(&mut self, layer: LayerTexture) {
        let layer_bytes = layer.width as u64 * layer.height as u64 * 4;
        if self.max_layers > 0
            && self.layers.len() < self.max_layers
            && self.bytes() + layer_bytes <= self.max_bytes
        {
            self.layers.push(layer);
        }
    }
}

struct GpuSharedInner {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    adapter_info: wgpu::AdapterInfo,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipelines: Mutex<HashMap<wgpu::TextureFormat, Arc<GpuPipelines>>>,
    fonts: FontStore,
    sampler: wgpu::Sampler,
    atlas: Mutex<SharedAtlasState>,
    layers: Mutex<SharedLayerPool>,
}

struct GpuPipelines {
    frame_layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    user_layout: wgpu::BindGroupLayout,
    user_pipeline_layout: wgpu::PipelineLayout,
    effect_uniform_layout: wgpu::BindGroupLayout,
    rect_pipeline: wgpu::RenderPipeline,
    quad_pipeline: wgpu::RenderPipeline,
    shape_pipeline: wgpu::RenderPipeline,
    blur_pipeline: wgpu::RenderPipeline,
    shadow_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    /// 1x1 white texture bound to user shaders that sample `texture2D` when no
    /// explicit ShaderEffectSource texture is available.
    user_default_view: wgpu::TextureView,
    _user_default_texture: wgpu::Texture,
    user_default_sampler: wgpu::Sampler,
}

impl GpuPipelines {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        shared_sampler: &wgpu::Sampler,
    ) -> Self {
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("kani-render frame layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: std::num::NonZeroU64::new(
                        std::mem::size_of::<FrameUniform>() as u64,
                    ),
                },
                count: None,
            }],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("kani-render texture layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sampler = shared_sampler.clone();
        let mut user_entries = vec![wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(
                    std::mem::size_of::<UserUniforms>() as u64
                ),
            },
            count: None,
        }];
        for i in 0..MAX_USER_TEXTURES {
            user_entries.push(wgpu::BindGroupLayoutEntry {
                binding: (1 + 2 * i) as u32,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            });
            user_entries.push(wgpu::BindGroupLayoutEntry {
                binding: (2 + 2 * i) as u32,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            });
        }
        let user_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("kani-render user shader layout"),
            entries: &user_entries,
        });
        let user_default_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("kani-render user default texture"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &user_default_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[255, 255, 255, 255],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let user_default_view =
            user_default_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let user_default_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("kani-render user default sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let effect_uniform_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("kani-render effect uniform layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });
        let user_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("kani-render user pipeline layout"),
            bind_group_layouts: &[&user_layout],
            push_constant_ranges: &[],
        });

        let rect_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("kani-render rect pipeline layout"),
            bind_group_layouts: &[&frame_layout],
            push_constant_ranges: &[],
        });
        let quad_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("kani-render quad pipeline layout"),
            bind_group_layouts: &[&frame_layout, &texture_layout],
            push_constant_ranges: &[],
        });
        let effect_tex_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("kani-render effect texture pipeline layout"),
                bind_group_layouts: &[&effect_uniform_layout, &texture_layout],
                push_constant_ranges: &[],
            });
        let composite_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("kani-render composite pipeline layout"),
                bind_group_layouts: &[
                    &effect_uniform_layout,
                    &texture_layout,
                    &texture_layout,
                    &texture_layout,
                ],
                push_constant_ranges: &[],
            });

        let blend = Some(wgpu::BlendState::ALPHA_BLENDING);
        let color_target = wgpu::ColorTargetState {
            format,
            blend,
            write_mask: wgpu::ColorWrites::ALL,
        };
        let multisample = wgpu::MultisampleState::default();
        let primitive = wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        };

        let rect_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("kani-render rect shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(RECT_WGSL)),
        });
        let rect_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("kani-render rect pipeline"),
            layout: Some(&rect_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &rect_module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<RectInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &RECT_ATTRS,
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &rect_module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(color_target.clone())],
            }),
            primitive,
            depth_stencil: None,
            multisample,
            multiview: None,
            cache: None,
        });

        let quad_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("kani-render quad shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(QUAD_WGSL)),
        });
        let quad_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("kani-render quad pipeline"),
            layout: Some(&quad_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &quad_module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<QuadInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &QUAD_ATTRS,
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &quad_module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(color_target.clone())],
            }),
            primitive,
            depth_stencil: None,
            multisample,
            multiview: None,
            cache: None,
        });

        let shape_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("kani-render shape shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(SHAPE_WGSL)),
        });
        let shape_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("kani-render shape pipeline"),
            layout: Some(&rect_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shape_module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<ShapeVertexGpu>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &SHAPE_ATTRS,
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shape_module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample,
            multiview: None,
            cache: None,
        });

        let make_overlay_pipeline =
            |label: &str, wgsl: &str, layout: &wgpu::PipelineLayout| -> wgpu::RenderPipeline {
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(label),
                    source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(wgsl)),
                });
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(layout),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some("fs_main"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format,
                            blend,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleStrip,
                        front_face: wgpu::FrontFace::Ccw,
                        cull_mode: None,
                        ..Default::default()
                    },
                    depth_stencil: None,
                    multisample,
                    multiview: None,
                    cache: None,
                })
            };
        let blur_pipeline = make_overlay_pipeline(
            "kani-render blur pipeline",
            BLUR_WGSL,
            &effect_tex_pipeline_layout,
        );
        let shadow_pipeline = make_overlay_pipeline(
            "kani-render shadow pipeline",
            SHADOW_WGSL,
            &effect_tex_pipeline_layout,
        );
        let composite_pipeline = make_overlay_pipeline(
            "kani-render composite pipeline",
            COMPOSITE_WGSL,
            &composite_pipeline_layout,
        );

        Self {
            frame_layout,
            texture_layout,
            sampler,
            user_layout,
            user_pipeline_layout,
            effect_uniform_layout,
            rect_pipeline,
            quad_pipeline,
            shape_pipeline,
            blur_pipeline,
            shadow_pipeline,
            composite_pipeline,
            user_default_view,
            _user_default_texture: user_default_texture,
            user_default_sampler,
        }
    }
}

impl GpuShared {
    /// Creates shared GPU state using an adapter that needs no surface
    /// (suitable for headless/offscreen renderers).
    pub fn new() -> Result<Self, RenderError> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::from_env_or_default());
        let adapter = request_adapter(&instance, None)?;
        Self::from_instance_adapter(instance, adapter)
    }

    /// Creates shared GPU state after selecting an adapter compatible with
    /// `target`. A temporary probe surface is created only for adapter
    /// selection and dropped before returning.
    pub fn new_for_surface<T>(target: Arc<T>) -> Result<Self, RenderError>
    where
        T: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::from_env_or_default());
        let surface = create_surface(&instance, target)?;
        let adapter = request_adapter(&instance, Some(&surface))?;
        drop(surface);
        Self::from_instance_adapter(instance, adapter)
    }

    fn from_instance_adapter(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
    ) -> Result<Self, RenderError> {
        let adapter_info = adapter.get_info();
        let (device, queue) = request_device(&adapter)?;
        let fonts = FontStore::new();
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("kani-render shared sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let atlas = GlyphAtlas::with_budget(
            ATLAS_SIZE,
            ATLAS_SIZE,
            crate::text::DEFAULT_GLYPH_ATLAS_BYTES,
        );
        let texture = create_glyph_atlas_texture(&device, atlas.width(), atlas.height());
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Ok(Self {
            inner: Arc::new(GpuSharedInner {
                instance,
                adapter,
                adapter_info,
                device,
                queue,
                pipelines: Mutex::new(HashMap::new()),
                fonts,
                sampler,
                atlas: Mutex::new(SharedAtlasState {
                    atlas,
                    texture,
                    view,
                    bind_groups: HashMap::new(),
                    overflowed: false,
                }),
                layers: Mutex::new(SharedLayerPool::new(
                    DEFAULT_LAYER_POOL_MAX_LAYERS,
                    DEFAULT_LAYER_POOL_MAX_BYTES,
                )),
            }),
        })
    }

    pub fn instance(&self) -> &wgpu::Instance {
        &self.inner.instance
    }

    pub fn adapter(&self) -> &wgpu::Adapter {
        &self.inner.adapter
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.inner.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.inner.queue
    }

    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.inner.adapter_info
    }

    /// Shared system/in-memory font database (read-only view). Renderers get
    /// their own resolution cache over this shared database.
    pub fn fonts(&self) -> &FontStore {
        &self.inner.fonts
    }

    /// Creates a renderer-local `FontStore` sharing the shared font database.
    pub fn font_store(&self) -> FontStore {
        self.inner.fonts.shared()
    }

    /// Shared linear/clamp sampler used by all renderers of this context.
    pub fn sampler(&self) -> &wgpu::Sampler {
        &self.inner.sampler
    }

    /// Number of pooled (idle) offscreen layers shared by all windows.
    pub fn layer_pool_len(&self) -> usize {
        self.inner
            .layers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .layers
            .len()
    }

    /// Bytes held by pooled offscreen layers shared by all windows.
    pub fn layer_pool_bytes(&self) -> u64 {
        self.inner
            .layers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .bytes()
    }

    /// Updates the shared offscreen layer pool bounds and trims immediately.
    pub fn set_layer_pool_limits(&self, max_layers: usize, max_bytes: u64) {
        let mut pool = self
            .inner
            .layers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pool.max_layers = max_layers;
        pool.max_bytes = max_bytes;
        pool.trim();
    }

    /// Dimensions of the shared glyph atlas texture.
    pub fn atlas_size(&self) -> (u32, u32) {
        let atlas = self
            .inner
            .atlas
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (atlas.atlas.width(), atlas.atlas.height())
    }

    /// Number of distinct texture-format pipeline sets compiled so far.
    pub fn pipeline_set_count(&self) -> usize {
        self.inner
            .pipelines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    fn pipelines_for_format(&self, format: wgpu::TextureFormat) -> Arc<GpuPipelines> {
        let mut cache = self
            .inner
            .pipelines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = cache.get(&format) {
            return Arc::clone(existing);
        }
        let pipelines = Arc::new(GpuPipelines::new(
            &self.inner.device,
            &self.inner.queue,
            format,
            &self.inner.sampler,
        ));
        cache.insert(format, Arc::clone(&pipelines));
        pipelines
    }
}

/// The wgpu renderer. Create one with [`Renderer::new_headless`] or
/// [`Renderer::new_surface`]. To share one GPU device across windows use
/// [`GpuShared`] with [`Renderer::new_headless_with_shared`] or
/// [`Renderer::new_surface_with_shared`].
pub struct Renderer {
    shared: GpuShared,
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,

    frame_buffer: wgpu::Buffer,
    frame_bind_group: wgpu::BindGroup,
    frame_viewport_bags: HashMap<(u32, u32), wgpu::BindGroup>,
    vertex_arena: VertexArena,
    vertex_staging: Vec<u8>,
    effect_uniform_slots: Vec<UniformSlot>,
    effect_uniform_cursor: usize,
    user_uniform_slots: Vec<UniformSlot>,
    user_uniform_cursor: usize,
    layout_cache: HashMap<LayoutCacheKey, (Arc<crate::text::TextLayout>, u64)>,
    layout_order: VecDeque<LayoutCacheKey>,
    base: Arc<GpuPipelines>,
    user_pipelines: HashMap<u64, CachedUserPipeline>,
    user_pipeline_order: VecDeque<u64>,
    user_pipeline_cache_max: usize,
    user_pipeline_tick: u64,
    user_pipeline_evictions: u64,
    shader_registry: ShaderRegistry,

    fonts: FontStore,
    glyph_cache: GlyphCache,
    color_glyph_cache: ColorGlyphCache,
    shared_atlas_format: wgpu::TextureFormat,

    images: ImageCache,
    textures: HashMap<String, GpuTexture>,
    texture_max_bytes: u64,
    next_texture_generation: u64,
    texture_cache_evictions: u64,
    videos: HashMap<String, VideoTexture>,
    video_texture_max: usize,
    video_frames_uploaded: u64,
    video_frames_skipped: u64,
    video_textures_released: u64,
    texture_cache_hits: u64,
    texture_cache_misses: u64,
    frame_counter: u64,
    frame_dirty: bool,
    skipped_frames: u64,

    layers_active: HashMap<u64, LayerTexture>,
    layer_bind_groups: HashMap<u64, wgpu::BindGroup>,
    layer_pool_max_layers: usize,
    layer_pool_max_bytes: u64,
    max_layer_dimension: u32,
    next_layer_id: u64,
    layers_acquired: u64,
    layers_recycled: u64,
    frame_captures: HashMap<String, LayerId>,
    capture_stack: Vec<String>,

    offscreen: Option<OffscreenTarget>,
    surface: Option<SurfaceState>,
    clear_color: Color,
    diagnostics: Vec<String>,
    last_stats: RenderStats,
}

impl Renderer {
    /// Creates an offscreen renderer with an RGBA8 target of `width` x
    /// `height`. Returns [`RenderError::NoAdapter`] when no GPU adapter is
    /// available; callers (and tests) can skip rendering in that case.
    pub fn new_headless(width: u32, height: u32) -> Result<Self, RenderError> {
        let shared = GpuShared::new()?;
        Self::new_headless_with_shared(&shared, width, height)
    }

    /// Creates an offscreen renderer that shares its GPU instance/adapter/
    /// device/queue, built-in pipelines and system font database with other
    /// renderers created from the same [`GpuShared`]. Per-renderer targets,
    /// caches and statistics remain independent.
    pub fn new_headless_with_shared(
        shared: &GpuShared,
        width: u32,
        height: u32,
    ) -> Result<Self, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidSize(width, height));
        }
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let offscreen = create_offscreen_target(shared.device(), width, height, format);
        let mut renderer = Self::from_device(shared.clone(), format, None, Some(offscreen));
        renderer.set_clear_color(Color::TRANSPARENT);
        Ok(renderer)
    }

    /// Creates a renderer targeting a window/surface. `target` must provide
    /// `raw-window-handle 0.6` handles; the renderer keeps the `Arc` alive for
    /// the lifetime of the surface.
    pub fn new_surface<T>(target: Arc<T>, width: u32, height: u32) -> Result<Self, RenderError>
    where
        T: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidSize(width, height));
        }
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::from_env_or_default());
        let surface = create_surface(&instance, target)?;
        let adapter = request_adapter(&instance, Some(&surface))?;
        let shared = GpuShared::from_instance_adapter(instance, adapter)?;
        Self::from_surface_shared(shared, surface, width, height)
    }

    /// Creates a renderer targeting a window/surface while sharing the GPU
    /// instance/adapter/device/queue, built-in pipelines and system font
    /// database with all other renderers created from `shared`. The surface
    /// swapchain/configuration stays per-window.
    pub fn new_surface_with_shared<T>(
        shared: &GpuShared,
        target: Arc<T>,
        width: u32,
        height: u32,
    ) -> Result<Self, RenderError>
    where
        T: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidSize(width, height));
        }
        let surface = create_surface(shared.instance(), target)?;
        Self::from_surface_shared(shared.clone(), surface, width, height)
    }

    fn from_surface_shared(
        shared: GpuShared,
        surface: wgpu::Surface<'static>,
        width: u32,
        height: u32,
    ) -> Result<Self, RenderError> {
        let adapter = shared.adapter();
        let caps = surface.get_capabilities(adapter);
        if caps.formats.is_empty() {
            return Err(RenderError::Surface(
                "surface is not compatible with shared GPU adapter".into(),
            ));
        }
        let format = choose_surface_format(&caps.formats);
        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Fifo) {
            wgpu::PresentMode::Fifo
        } else if let Some(&mode) = caps.present_modes.first() {
            mode
        } else {
            wgpu::PresentMode::Fifo
        };
        let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            caps.alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Opaque)
        };
        let mut config = surface
            .get_default_config(adapter, width, height)
            .ok_or_else(|| RenderError::Surface("surface has no default config".into()))?;
        config.format = format;
        config.present_mode = present_mode;
        config.alpha_mode = alpha_mode;
        config.usage |= wgpu::TextureUsages::RENDER_ATTACHMENT;
        surface.configure(shared.device(), &config);
        let state = SurfaceState { surface, config };
        let mut renderer = Self::from_device(shared, format, Some(state), None);
        renderer.set_clear_color(Color::TRANSPARENT);
        Ok(renderer)
    }

    /// Returns the shared GPU state backing this renderer.
    pub fn gpu_shared(&self) -> GpuShared {
        self.shared.clone()
    }

    fn from_device(
        shared: GpuShared,
        format: wgpu::TextureFormat,
        surface: Option<SurfaceState>,
        offscreen: Option<OffscreenTarget>,
    ) -> Self {
        let device = shared.device().clone();
        let queue = shared.queue().clone();
        let base = shared.pipelines_for_format(format);
        let frame_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("kani-render frame uniform"),
            contents: bytemuck::bytes_of(&FrameUniform {
                viewport: [1.0, 1.0, 0.0, 0.0],
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let frame_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("kani-render frame bind group"),
            layout: &base.frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_buffer.as_entire_binding(),
            }],
        });
        let fonts = shared.font_store();

        Self {
            shared,
            device,
            queue,
            format,
            frame_buffer,
            frame_bind_group,
            frame_viewport_bags: HashMap::new(),
            vertex_arena: VertexArena::new(),
            vertex_staging: Vec::new(),
            effect_uniform_slots: Vec::new(),
            effect_uniform_cursor: 0,
            user_uniform_slots: Vec::new(),
            user_uniform_cursor: 0,
            layout_cache: HashMap::new(),
            layout_order: VecDeque::new(),
            base,
            user_pipelines: HashMap::new(),
            user_pipeline_order: VecDeque::new(),
            user_pipeline_cache_max: DEFAULT_USER_PIPELINE_CACHE_MAX,
            user_pipeline_tick: 0,
            user_pipeline_evictions: 0,
            shader_registry: ShaderRegistry::new(),
            fonts,
            glyph_cache: GlyphCache::default(),
            color_glyph_cache: ColorGlyphCache::default(),
            shared_atlas_format: format,
            images: ImageCache::default(),
            textures: HashMap::new(),
            texture_max_bytes: CacheBudget::default().max_texture_bytes,
            next_texture_generation: 1,
            texture_cache_evictions: 0,
            videos: HashMap::new(),
            video_texture_max: DEFAULT_VIDEO_TEXTURE_MAX,
            video_frames_uploaded: 0,
            video_frames_skipped: 0,
            video_textures_released: 0,
            texture_cache_hits: 0,
            texture_cache_misses: 0,
            frame_counter: 0,
            frame_dirty: true,
            skipped_frames: 0,
            layers_active: HashMap::new(),
            layer_bind_groups: HashMap::new(),
            layer_pool_max_layers: DEFAULT_LAYER_POOL_MAX_LAYERS,
            layer_pool_max_bytes: DEFAULT_LAYER_POOL_MAX_BYTES,
            max_layer_dimension: DEFAULT_MAX_LAYER_DIMENSION,
            next_layer_id: 1,
            layers_acquired: 0,
            layers_recycled: 0,
            frame_captures: HashMap::new(),
            capture_stack: Vec::new(),
            offscreen,
            surface,
            clear_color: Color::TRANSPARENT,
            diagnostics: Vec::new(),
            last_stats: RenderStats::default(),
        }
    }

    /// Adapter metadata (name, backend, device type).
    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        self.shared.adapter_info()
    }

    /// Output texture format used by the pipelines.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// Returns true if this renderer targets a surface.
    pub fn is_surface(&self) -> bool {
        self.surface.is_some()
    }

    /// Sets the color used to clear the target at the start of every frame.
    pub fn set_clear_color(&mut self, color: Color) {
        self.clear_color = color;
    }

    /// Size of the offscreen target, if any.
    pub fn size(&self) -> Option<(u32, u32)> {
        self.offscreen.as_ref().map(|o| (o.width, o.height))
    }

    /// Surface configuration summary, if this renderer targets a surface.
    pub fn surface_info(&self) -> Option<SurfaceConfigInfo> {
        self.surface.as_ref().map(|s| SurfaceConfigInfo {
            width: s.config.width,
            height: s.config.height,
            format: s.config.format,
        })
    }

    /// Resizes the offscreen target. Recreates the texture; no-op for surface
    /// renderers.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidSize(width, height));
        }
        if self.surface.is_some() {
            if let Some(s) = self.surface.as_mut() {
                s.config.width = width;
                s.config.height = height;
                s.surface.configure(&self.device, &s.config);
            }
            return Ok(());
        }
        self.offscreen = Some(create_offscreen_target(
            &self.device,
            width,
            height,
            self.format,
        ));
        Ok(())
    }

    /// Registers font bytes in the renderer's font store. Returns the face id.
    pub fn register_font_data(&mut self, data: Vec<u8>) -> Option<fontdb::ID> {
        self.layout_cache.clear();
        self.layout_order.clear();
        self.fonts.register_font_data(data)
    }

    /// Mutable access to the font store (for measurements in headless tests).
    pub fn fonts_mut(&mut self) -> &mut FontStore {
        &mut self.fonts
    }

    fn shared_atlas_bind_group(&self) -> wgpu::BindGroup {
        let mut state = self
            .shared
            .inner
            .atlas
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(bg) = state.bind_groups.get(&self.shared_atlas_format) {
            return bg.clone();
        }
        let bg = create_texture_bind_group(
            &self.device,
            &self.base.texture_layout,
            &self.base.sampler,
            &state.view,
            "kani-render shared glyph atlas bind group",
        );
        state
            .bind_groups
            .insert(self.shared_atlas_format, bg.clone());
        bg
    }

    fn frame_bind_group_for(&mut self, viewport: [u32; 2], main: [u32; 2]) -> wgpu::BindGroup {
        if viewport == main {
            return self.frame_bind_group.clone();
        }
        if let Some(bg) = self.frame_viewport_bags.get(&(viewport[0], viewport[1])) {
            return bg.clone();
        }
        let buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("kani-render frame viewport uniform"),
                contents: bytemuck::bytes_of(&FrameUniform {
                    viewport: [viewport[0] as f32, viewport[1] as f32, 0.0, 0.0],
                }),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("kani-render frame viewport bind group"),
            layout: &self.base.frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        self.frame_viewport_bags
            .insert((viewport[0], viewport[1]), bg.clone());
        bg
    }

    /// Returns a bind group for an acquired layer, caching it for the layer's
    /// lifetime so effect chains do not allocate bind groups every frame.
    fn layer_bind_group(&mut self, id: LayerId) -> Result<wgpu::BindGroup, RenderError> {
        if let Some(bg) = self.layer_bind_groups.get(&id.0) {
            return Ok(bg.clone());
        }
        let view = self.layer_view(id)?;
        let bg = create_texture_bind_group(
            &self.device,
            &self.base.texture_layout,
            &self.base.sampler,
            &view,
            "kani-render layer bind group",
        );
        self.layer_bind_groups.insert(id.0, bg.clone());
        Ok(bg)
    }

    /// Writes one effect uniform block into a persistent per-pass slot and
    /// returns its bind group. Slots are reused across frames; the cursor is
    /// reset at each frame boundary so slots referenced by a frame are never
    /// overwritten before submission.
    fn effect_uniform_bind_group(&mut self, bytes: &[u8]) -> wgpu::BindGroup {
        let index = self.effect_uniform_cursor;
        self.effect_uniform_cursor += 1;
        if index >= self.effect_uniform_slots.len() {
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("kani-render effect uniform"),
                size: 256,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("kani-render effect uniform bind group"),
                layout: &self.base.effect_uniform_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            self.effect_uniform_slots
                .push(UniformSlot { buffer, bind_group });
        }
        let slot = &self.effect_uniform_slots[index];
        self.queue.write_buffer(&slot.buffer, 0, bytes);
        slot.bind_group.clone()
    }

    /// Owns one reusable uniform buffer per user shader draw and builds a
    /// bind group binding up to `MAX_USER_TEXTURES` sampler2D inputs.
    fn user_uniform_bind_group(
        &mut self,
        bytes: &[u8],
        textures: &[(wgpu::TextureView, wgpu::Sampler)],
    ) -> wgpu::BindGroup {
        let index = self.user_uniform_cursor;
        self.user_uniform_cursor += 1;
        if index >= self.user_uniform_slots.len() {
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("kani-render user shader uniform"),
                size: std::mem::size_of::<UserUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let mut entries = vec![wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }];
            for i in 0..MAX_USER_TEXTURES {
                entries.push(wgpu::BindGroupEntry {
                    binding: (1 + 2 * i) as u32,
                    resource: wgpu::BindingResource::TextureView(&self.base.user_default_view),
                });
                entries.push(wgpu::BindGroupEntry {
                    binding: (2 + 2 * i) as u32,
                    resource: wgpu::BindingResource::Sampler(&self.base.user_default_sampler),
                });
            }
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("kani-render user shader bind group"),
                layout: &self.base.user_layout,
                entries: &entries,
            });
            self.user_uniform_slots
                .push(UniformSlot { buffer, bind_group });
        }
        let buffer = {
            let slot = &self.user_uniform_slots[index];
            self.queue.write_buffer(&slot.buffer, 0, bytes);
            slot.buffer.clone()
        };
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }];
        for i in 0..MAX_USER_TEXTURES {
            if let Some((view, sampler)) = textures.get(i) {
                entries.push(wgpu::BindGroupEntry {
                    binding: (1 + 2 * i) as u32,
                    resource: wgpu::BindingResource::TextureView(view),
                });
                entries.push(wgpu::BindGroupEntry {
                    binding: (2 + 2 * i) as u32,
                    resource: wgpu::BindingResource::Sampler(sampler),
                });
            } else {
                entries.push(wgpu::BindGroupEntry {
                    binding: (1 + 2 * i) as u32,
                    resource: wgpu::BindingResource::TextureView(&self.base.user_default_view),
                });
                entries.push(wgpu::BindGroupEntry {
                    binding: (2 + 2 * i) as u32,
                    resource: wgpu::BindingResource::Sampler(&self.base.user_default_sampler),
                });
            }
        }
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("kani-render user shader bind group"),
            layout: &self.base.user_layout,
            entries: &entries,
        })
    }

    /// Clears the CPU glyph cache and the shared glyph atlas. Existing atlas
    /// texture contents become stale and are cleared on the next upload.
    pub fn clear_glyph_cache(&mut self) {
        self.glyph_cache.clear();
        self.color_glyph_cache.clear();
        let mut state = self
            .shared
            .inner
            .atlas
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.atlas.clear();
        state.overflowed = false;
    }

    /// Reclaims glyph cache CPU memory: clears the bitmap cache, resets all
    /// atlas entries and frees the atlas pixel allocation. The GPU atlas
    /// texture is retained (16 MiB by default) and re-used after new glyphs
    /// repopulate the atlas.
    pub fn reclaim_glyph_cache(&mut self) -> u64 {
        let mut state = self
            .shared
            .inner
            .atlas
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let released = self.glyph_cache.cached_bytes() as u64
            + self.color_glyph_cache.cached_bytes() as u64
            + state.atlas.bytes() as u64;
        self.glyph_cache.clear();
        self.color_glyph_cache.clear();
        state.atlas.reclaim_memory();
        state.overflowed = false;
        released
    }

    /// Recreates the shared glyph atlas texture (dropping the previous GPU
    /// texture and bind groups) and clears all glyph caches. Useful after
    /// resizing or on aggressive hidden-window reclaim; never leaks the old
    /// texture.
    pub fn rebuild_glyph_atlas(&mut self) {
        let (width, height, max_bytes) = {
            let state = self
                .shared
                .inner
                .atlas
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (
                state.atlas.width(),
                state.atlas.height(),
                state.atlas.max_bytes(),
            )
        };
        self.rebuild_glyph_atlas_sized(width, height, max_bytes);
    }

    fn rebuild_glyph_atlas_sized(&mut self, width: u32, height: u32, max_bytes: usize) {
        self.glyph_cache.clear();
        self.color_glyph_cache.clear();
        let mut state = self
            .shared
            .inner
            .atlas
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.atlas = GlyphAtlas::with_budget(width, height, max_bytes);
        let texture =
            create_glyph_atlas_texture(&self.device, state.atlas.width(), state.atlas.height());
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        state.texture = texture;
        state.view = view;
        state.bind_groups.clear();
        state.overflowed = false;
    }

    /// Returns the active cache/limit configuration.
    pub fn cache_config(&self) -> CacheConfig {
        let (atlas_size, atlas_max_bytes) = {
            let state = self
                .shared
                .inner
                .atlas
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (state.atlas.width(), state.atlas.max_bytes())
        };
        let (shared_layers, shared_bytes) = {
            let pool = self
                .shared
                .inner
                .layers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (pool.max_layers, pool.max_bytes)
        };
        CacheConfig {
            image_budget: self.images.budget(),
            image_decode_limits: self.images.decode_limits(),
            glyph_cache_max_entries: self.glyph_cache.max_entries(),
            glyph_cache_max_bytes: self.glyph_cache.max_bytes(),
            atlas_size,
            atlas_max_bytes,
            font_resolve_cache_limit: self.fonts.resolve_cache_limit(),
            user_pipeline_cache_max: self.user_pipeline_cache_max,
            video_texture_max: self.video_texture_max,
            layer_pool_max_layers: shared_layers,
            layer_pool_max_bytes: shared_bytes,
            max_layer_dimension: self.max_layer_dimension,
            shader_poll_interval_ms: self.shader_registry.poll_interval_ms(),
        }
    }

    /// Applies cache/limit configuration, evicting entries that exceed the new
    /// bounds and recreating the glyph atlas when its size/budget changes.
    pub fn configure_caches(&mut self, config: CacheConfig) {
        self.images.set_budget(config.image_budget);
        self.images.set_decode_limits(config.image_decode_limits);
        self.glyph_cache
            .set_budget(config.glyph_cache_max_entries, config.glyph_cache_max_bytes);
        self.color_glyph_cache
            .set_budget(config.glyph_cache_max_entries, config.glyph_cache_max_bytes);
        self.fonts
            .set_resolve_cache_limit(config.font_resolve_cache_limit);
        self.texture_max_bytes = config.image_budget.max_texture_bytes;
        self.user_pipeline_cache_max = config.user_pipeline_cache_max.max(1);
        self.video_texture_max = config.video_texture_max.max(1);
        self.layer_pool_max_layers = config.layer_pool_max_layers;
        self.layer_pool_max_bytes = config.layer_pool_max_bytes;
        self.shared
            .set_layer_pool_limits(config.layer_pool_max_layers, config.layer_pool_max_bytes);
        self.max_layer_dimension = config.max_layer_dimension.max(1);
        self.shader_registry
            .set_poll_interval_ms(config.shader_poll_interval_ms);
        let clamped_side = atlas_side_for_budget(config.atlas_size, config.atlas_max_bytes);
        let (current_side, current_max) = {
            let state = self
                .shared
                .inner
                .atlas
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (state.atlas.width(), state.atlas.max_bytes())
        };
        if clamped_side != current_side || config.atlas_max_bytes != current_max {
            self.rebuild_glyph_atlas_sized(
                clamped_side,
                clamped_side,
                config.atlas_max_bytes.clamp(4, usize::MAX),
            );
        }
        self.trim_layer_pool();
        self.trim_user_pipelines();
        self.evict_textures_to_budget(None);
        self.evict_videos_to_limit(None);
    }

    /// Clears CPU and GPU image caches (and cached video textures), dropping
    /// the respective GPU textures. CPU decode hits/misses are preserved.
    pub fn clear_image_cache(&mut self) {
        self.images.clear();
        self.texture_cache_evictions += self.textures.len() as u64;
        self.textures.clear();
        self.video_textures_released += self.videos.len() as u64;
        self.videos.clear();
    }

    /// Drops one GPU image texture entry (the CPU image cache entry is kept).
    pub fn release_image_texture(&mut self, key: &str) -> bool {
        if self.textures.remove(key).is_some() {
            true
        } else {
            false
        }
    }

    /// Invalidates a cached image by its [`ImageSource::cache_key`] (or bytes
    /// key without the `bytes:` prefix), releasing both CPU and GPU copies so
    /// a changed file is decoded/uploaded on the next frame.
    pub fn invalidate_image(&mut self, key: &str) -> bool {
        let bare =
            !key.starts_with("path:") && !key.starts_with("bytes:") && !key.starts_with("url:");
        let mut removed = self.images.remove(key);
        if bare {
            removed |= self.images.remove(&format!("bytes:{key}"));
        }
        let mut gpu = self.textures.remove(key).is_some();
        if bare {
            gpu |= self.textures.remove(&format!("bytes:{key}")).is_some();
        }
        removed || gpu
    }

    /// Returns the generation of the currently cached GPU texture for `key`.
    /// Generations increase on every (re)upload so external references can
    /// detect stale textures.
    pub fn image_texture_generation(&self, key: &str) -> Option<u64> {
        self.textures.get(key).map(|t| t.generation)
    }

    pub fn image_texture_count(&self) -> usize {
        self.textures.len()
    }

    pub fn image_texture_bytes(&self) -> u64 {
        self.textures.values().map(|t| t.bytes).sum()
    }

    /// Installs the loader used for [`ImageSource::Url`] sources.
    pub fn set_image_loader(&mut self, loader: Arc<dyn ImageLoader>) {
        self.images.set_loader(loader);
    }

    pub fn image_cache(&self) -> &ImageCache {
        &self.images
    }

    pub fn image_cache_mut(&mut self) -> &mut ImageCache {
        &mut self.images
    }

    pub fn set_image_decode_limits(&mut self, limits: ImageDecodeLimits) {
        self.images.set_decode_limits(limits);
    }

    /// Releases cached GPU image/video textures that were not referenced by
    /// the most recent frame. Returns the number of textures dropped.
    pub fn release_unused_textures(&mut self) -> usize {
        let frame = self.frame_counter;
        let before = self.textures.len();
        let mut evicted = 0u64;
        self.textures.retain(|_, tex| {
            if tex.last_used_frame < frame {
                evicted += 1;
                false
            } else {
                true
            }
        });
        self.texture_cache_evictions += evicted;
        let mut videos_released = 0u64;
        self.videos.retain(|_, video| {
            if video.last_used_frame < frame {
                videos_released += 1;
                false
            } else {
                true
            }
        });
        self.video_textures_released += videos_released;
        before - self.textures.len() + videos_released as usize
    }

    /// Reclaims caches according to `mode`. `Trim` releases unused GPU
    /// textures/videos, trims the offscreen layer pool and frees the CPU glyph
    /// atlas allocation. `Hidden` additionally clears the CPU glyph/image
    /// caches, all GPU image/video textures and the layer pool.
    pub fn reclaim(&mut self, mode: ReclaimMode) -> u64 {
        let before = self.cached_bytes();
        self.release_unused_textures();
        self.trim_layer_pool();
        self.reclaim_glyph_cache();
        if mode == ReclaimMode::Hidden {
            self.clear_image_cache();
            self.clear_layer_pool();
            self.vertex_arena.clear();
            self.vertex_staging = Vec::new();
            self.effect_uniform_slots.clear();
            self.user_uniform_slots.clear();
            self.layer_bind_groups.clear();
            self.layout_cache.clear();
            self.layout_order.clear();
        }
        before.saturating_sub(self.cached_bytes())
    }

    /// Convenience hook for a window that became hidden/minimized: drops all
    /// cached image/video textures, glyph atlas CPU memory and pooled layers.
    pub fn on_hidden(&mut self) -> u64 {
        self.reclaim(ReclaimMode::Hidden)
    }

    /// Convenience hook for idle frames. Even one idle frame releases unused
    /// GPU textures and trims the pool; after several idle frames the CPU
    /// image cache is also dropped (re-decoded lazily if painting resumes).
    pub fn on_frame_idle(&mut self, idle_frames: u32) -> u64 {
        let before = self.cached_bytes();
        if idle_frames == 0 {
            return 0;
        }
        self.release_unused_textures();
        self.trim_layer_pool();
        self.reclaim_glyph_cache();
        if idle_frames >= 8 {
            self.clear_image_cache();
            self.clear_layer_pool();
        }
        before.saturating_sub(self.cached_bytes())
    }

    /// Estimated resident cache bytes (CPU image + glyph cache + atlas + GPU
    /// image/video textures + pooled layers + atlas texture).
    pub fn cached_bytes(&self) -> u64 {
        let (atlas_bytes, atlas_gpu) = {
            let state = self
                .shared
                .inner
                .atlas
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (
                state.atlas.bytes() as u64,
                state.atlas.width() as u64 * state.atlas.height() as u64 * 4,
            )
        };
        self.images.cached_bytes() as u64
            + self.glyph_cache.cached_bytes() as u64
            + self.color_glyph_cache.cached_bytes() as u64
            + atlas_bytes
            + atlas_gpu
            + self.image_texture_bytes()
            + self.videos.values().map(|v| v.gpu.bytes).sum::<u64>()
            + self.layer_pool_bytes()
            + self
                .offscreen
                .as_ref()
                .map(|o| o.width as u64 * o.height as u64 * 4)
                .unwrap_or(0)
    }

    // ---- shaders ----------------------------------------------------------

    pub fn shader_registry(&self) -> &ShaderRegistry {
        &self.shader_registry
    }

    pub fn shader_registry_mut(&mut self) -> &mut ShaderRegistry {
        &mut self.shader_registry
    }

    /// Reloads a shader file and validates it with `naga`. On success the next
    /// frame uses the new WGSL pipeline (cached by path+hash); on failure the
    /// last good source/pipeline stays active and the diagnostic is reported.
    pub fn reload_shader(&mut self, path: impl AsRef<std::path::Path>) -> ShaderReload {
        let outcome = self.shader_registry.reload_file(path);
        if let Some(diag) = &outcome.diagnostic {
            self.diagnostics
                .push(format!("shader reload {}: {diag}", outcome.path.display()));
        }
        outcome
    }

    /// Polls all tracked shader files (mtime + content hash) and returns the
    /// reload outcomes. Failed reloads keep the last good pipeline and report
    /// diagnostics.
    pub fn poll_shader_reloads(&mut self) -> Vec<ShaderReload> {
        let outcomes = self.shader_registry.poll();
        for outcome in &outcomes {
            if outcome.changed {
                if let Some(diag) = &outcome.diagnostic {
                    self.diagnostics
                        .push(format!("shader reload {}: {diag}", outcome.path.display()));
                }
            }
        }
        outcomes
    }

    pub fn shader_pipeline_count(&self) -> usize {
        self.user_pipelines.len()
    }

    pub fn clear_shader_pipelines(&mut self) {
        self.user_pipelines.clear();
        self.user_pipeline_order.clear();
    }

    /// Releases a cached video texture early. Returns `true` if it existed.
    pub fn release_video_texture(&mut self, key: &str) -> bool {
        if self.videos.remove(key).is_some() {
            self.video_textures_released += 1;
            true
        } else {
            false
        }
    }

    /// Number of live video textures currently cached.
    pub fn video_texture_count(&self) -> usize {
        self.videos.len()
    }

    /// Diagnostics collected during the last frame (invalid shader, missing
    /// image, atlas overflow, ...). Cleared at the beginning of each frame.
    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    /// Snapshot of the statistics from the last completed frame.
    pub fn stats(&self) -> &RenderStats {
        // `stats()` returns a reference to the latest snapshot stored inside
        // the renderer; recomputing on demand would need &mut self.
        &self.last_stats
    }

    pub fn layer_pool_bytes(&self) -> u64 {
        self.shared.layer_pool_bytes()
    }

    pub fn layer_pool_len(&self) -> usize {
        self.shared.layer_pool_len()
    }

    /// Drops pooled offscreen layer textures beyond the configured layer/byte
    /// limits. Active layers are unaffected. The pool is shared by all
    /// renderers created from the same [`GpuShared`].
    pub fn trim_layer_pool(&mut self) {
        let mut pool = self
            .shared
            .inner
            .layers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pool.trim();
    }

    /// Drops every pooled offscreen layer texture.
    pub fn clear_layer_pool(&mut self) {
        self.shared
            .inner
            .layers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .layers
            .clear();
    }

    /// Sets offscreen layer pool bounds and maximum acquirable layer size,
    /// trimming the pool immediately. The count/byte bounds apply to the
    /// shared pool across windows.
    pub fn set_layer_limits(&mut self, max_layers: usize, max_bytes: u64, max_dimension: u32) {
        self.layer_pool_max_layers = max_layers;
        self.layer_pool_max_bytes = max_bytes;
        self.max_layer_dimension = max_dimension.max(1);
        self.shared.set_layer_pool_limits(max_layers, max_bytes);
    }

    fn trim_user_pipelines(&mut self) {
        while self.user_pipelines.len() > self.user_pipeline_cache_max {
            let Some(old) = self.user_pipeline_order.pop_front() else {
                break;
            };
            if self.user_pipelines.remove(&old).is_some() {
                self.user_pipeline_evictions += 1;
            }
        }
    }

    fn evict_textures_to_budget(&mut self, keep: Option<&str>) {
        if self.texture_max_bytes == 0 {
            return;
        }
        loop {
            let total = self.image_texture_bytes();
            if total <= self.texture_max_bytes {
                return;
            }
            let current_frame = self.frame_counter;
            let victim = self
                .textures
                .iter()
                .filter(|(k, tex)| Some(k.as_str()) != keep && tex.last_used_frame < current_frame)
                .min_by_key(|(_, tex)| (tex.last_used_frame, tex.generation))
                .map(|(k, _)| k.clone())
                .or_else(|| {
                    self.textures
                        .iter()
                        .filter(|(k, _)| Some(k.as_str()) != keep)
                        .min_by_key(|(_, tex)| (tex.last_used_frame, tex.generation))
                        .map(|(k, _)| k.clone())
                });
            let Some(victim) = victim else {
                return;
            };
            self.textures.remove(&victim);
            self.texture_cache_evictions += 1;
        }
    }

    fn evict_videos_to_limit(&mut self, keep: Option<&str>) {
        while self.videos.len() > self.video_texture_max {
            let victim = self
                .videos
                .iter()
                .filter(|(k, _)| Some(k.as_str()) != keep)
                .min_by_key(|(_, v)| (v.last_used_frame, v.gpu.generation))
                .map(|(k, _)| k.clone());
            let Some(victim) = victim else {
                break;
            };
            if self.videos.remove(&victim).is_some() {
                self.video_textures_released += 1;
            }
        }
    }

    fn texture_accounting(&self) -> (usize, u64) {
        let (atlas_w, atlas_h) = {
            let state = self
                .shared
                .inner
                .atlas
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (state.atlas.width() as u64, state.atlas.height() as u64)
        };
        let mut count = 1usize; // shared glyph atlas
        let mut bytes = atlas_w * atlas_h * 4;
        for tex in self.textures.values() {
            count += 1;
            bytes += tex.bytes;
        }
        for tex in self.videos.values() {
            count += 1;
            bytes += tex.gpu.bytes;
        }
        for layer in self.layers_active.values() {
            count += 1;
            bytes += layer.width as u64 * layer.height as u64 * 4;
        }
        {
            let pool = self
                .shared
                .inner
                .layers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for layer in &pool.layers {
                count += 1;
                bytes += layer.width as u64 * layer.height as u64 * 4;
            }
        }
        if let Some(o) = &self.offscreen {
            count += 1;
            bytes += o.width as u64 * o.height as u64 * 4;
        }
        (count, bytes)
    }

    // ---- offscreen layers -------------------------------------------------

    /// Acquires an offscreen layer of `width` x `height`, reusing a pooled
    /// texture of the same size when available.
    pub fn acquire_offscreen_layer(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<LayerId, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidSize(width, height));
        }
        if width > self.max_layer_dimension || height > self.max_layer_dimension {
            return Err(RenderError::InvalidSize(width, height));
        }
        let (layer, recycled) = {
            let mut pool = self
                .shared
                .inner
                .layers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            pool.acquire(&self.device, width, height, self.format)
        };
        if recycled {
            self.layers_recycled += 1;
        }
        let id = LayerId(self.next_layer_id);
        self.next_layer_id += 1;
        self.layers_acquired += 1;
        self.layers_active.insert(id.0, layer);
        Ok(id)
    }

    /// Releases a layer back to the pool (bounded by the configured layer
    /// count and byte limits). Excess layers are dropped, freeing their GPU
    /// textures.
    pub fn release_offscreen_layer(&mut self, id: LayerId) -> bool {
        let Some(layer) = self.layers_active.remove(&id.0) else {
            return false;
        };
        self.layer_bind_groups.remove(&id.0);
        let mut pool = self
            .shared
            .inner
            .layers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pool.release(layer);
        true
    }

    /// Renders `scene` into an acquired offscreen layer.
    pub fn render_to_layer(
        &mut self,
        id: LayerId,
        scene: &Scene,
    ) -> Result<RenderStats, RenderError> {
        let (view, width, height) = {
            let layer = self
                .layers_active
                .get(&id.0)
                .ok_or(RenderError::Unsupported("unknown offscreen layer id"))?;
            (layer.view.clone(), layer.width, layer.height)
        };
        self.render_to_view(scene, &view, width, height)
    }

    /// Reads back an acquired layer as tightly packed RGBA8 pixels.
    pub fn read_layer_rgba(&mut self, id: LayerId) -> Result<Vec<u8>, RenderError> {
        let (texture, width, height) = {
            let layer = self
                .layers_active
                .get(&id.0)
                .ok_or(RenderError::Unsupported("unknown offscreen layer id"))?;
            (layer.texture.clone(), layer.width, layer.height)
        };
        self.read_texture_rgba(&texture, width, height)
    }

    // ---- rendering --------------------------------------------------------

    /// Renders `scene` into the offscreen target and returns the RGBA8 pixels
    /// (tightly packed, top-left origin).
    pub fn render_to_rgba(&mut self, scene: &Scene) -> Result<Vec<u8>, RenderError> {
        let (view, texture, width, height) = {
            let o = self
                .offscreen
                .as_ref()
                .ok_or(RenderError::Unsupported("renderer has no offscreen target"))?;
            (o.view.clone(), o.texture.clone(), o.width, o.height)
        };
        self.render_to_view(scene, &view, width, height)?;
        self.read_texture_rgba(&texture, width, height)
    }

    /// Renders `scene` into the offscreen target. The pixels remain in the
    /// target; use [`Renderer::render_to_rgba`] to read them back.
    pub fn render(&mut self, scene: &Scene) -> Result<RenderStats, RenderError> {
        let (view, width, height) = {
            let o = self
                .offscreen
                .as_ref()
                .ok_or(RenderError::Unsupported("renderer has no offscreen target"))?;
            (o.view.clone(), o.width, o.height)
        };
        self.render_to_view(scene, &view, width, height)
    }

    /// Marks the renderer as needing another frame.
    pub fn mark_frame_dirty(&mut self) {
        self.frame_dirty = true;
    }

    /// Clears the dirty flag (for example after a frame was presented).
    pub fn clear_frame_dirty(&mut self) {
        self.frame_dirty = false;
    }

    /// Whether the renderer has pending visual changes to upload/present.
    pub fn is_frame_dirty(&self) -> bool {
        self.frame_dirty
    }

    /// Number of frames skipped because [`Renderer::render_surface_if_dirty`]
    /// or [`Renderer::render_if_dirty`] was called while clean.
    pub fn skipped_frames(&self) -> u64 {
        self.skipped_frames
    }

    /// Renders and presents `scene` only when the renderer is dirty. Returns
    /// `Ok(None)` without acquiring a swapchain image or uploading when clean.
    pub fn render_surface_if_dirty(
        &mut self,
        scene: &Scene,
    ) -> Result<Option<RenderStats>, RenderError> {
        if !self.frame_dirty {
            self.skipped_frames += 1;
            return Ok(None);
        }
        let stats = self.render_surface(scene)?;
        self.frame_dirty = false;
        Ok(Some(stats))
    }

    /// Renders into the offscreen target only when dirty, skipping all GPU
    /// work (including texture uploads) when clean.
    pub fn render_if_dirty(&mut self, scene: &Scene) -> Result<Option<RenderStats>, RenderError> {
        if !self.frame_dirty {
            self.skipped_frames += 1;
            return Ok(None);
        }
        let stats = self.render(scene)?;
        self.frame_dirty = false;
        Ok(Some(stats))
    }

    /// Renders `scene` to the surface and presents the frame.
    pub fn render_surface(&mut self, scene: &Scene) -> Result<RenderStats, RenderError> {
        let mut state = self
            .surface
            .take()
            .ok_or(RenderError::Unsupported("renderer has no surface"))?;
        let result = self.render_surface_inner(&mut state, scene);
        self.surface = Some(state);
        result
    }

    fn render_surface_inner(
        &mut self,
        state: &mut SurfaceState,
        scene: &Scene,
    ) -> Result<RenderStats, RenderError> {
        let frame = match state.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                state.surface.configure(&self.device, &state.config);
                state
                    .surface
                    .get_current_texture()
                    .map_err(|e| RenderError::Surface(format!("get_current_texture: {e}")))?
            }
            Err(e) => return Err(RenderError::Surface(format!("get_current_texture: {e}"))),
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let width = state.config.width;
        let height = state.config.height;
        let stats = self.render_to_view(scene, &view, width, height)?;
        frame.present();
        Ok(stats)
    }

    fn render_to_view(
        &mut self,
        scene: &Scene,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Result<RenderStats, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidSize(width, height));
        }
        self.diagnostics.clear();
        self.frame_counter = self.frame_counter.wrapping_add(1);
        {
            let mut state = self
                .shared
                .inner
                .atlas
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if state.overflowed {
                // Reclaim the atlas at a frame boundary: all glyph quads from
                // the previous frame are done, so resetting the page cannot
                // corrupt in-flight UVs.
                state.atlas.clear();
                state.overflowed = false;
            }
        }
        let _ = self.poll_shader_reloads();
        self.effect_uniform_cursor = 0;
        self.user_uniform_cursor = 0;
        let resolved = scene.resolve();
        let mut prepared = self.prepare_frame(&resolved, width, height)?;

        // Pack every pass's vertex batches into one reusable GPU buffer and
        // upload it with a single write_buffer call per frame.
        let mut vertex_data = std::mem::take(&mut self.vertex_staging);
        vertex_data.clear();
        for pass in &mut prepared.passes {
            align4(&mut vertex_data);
            pass.vertex_base = vertex_data.len() as u64;
            vertex_data.extend_from_slice(&pass.vertex_data);
            pass.vertex_data.clear();
        }
        let vertex_buffer = if vertex_data.is_empty() {
            None
        } else {
            Some(
                self.vertex_arena
                    .upload(&self.device, &self.queue, &vertex_data),
            )
        };
        self.vertex_staging = vertex_data;

        // Upload shared glyph atlas if any new glyphs were packed.
        {
            let mut state = self
                .shared
                .inner
                .atlas
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let atlas_expected =
                (state.atlas.width() as usize) * (state.atlas.height() as usize) * 4;
            if state.atlas.is_dirty() && state.atlas.pixels().len() >= atlas_expected {
                let aw = state.atlas.width();
                let ah = state.atlas.height();
                if let Some((rx, ry, rw, rh)) = state.atlas.pending_dirty_bounds() {
                    if rw > 0 && rh > 0 {
                        let w = rw.min(aw);
                        let h = rh.min(ah);
                        let origin = wgpu::Origin3d {
                            x: rx.min(aw - 1),
                            y: ry.min(ah - 1),
                            z: 0,
                        };
                        let src = state.atlas.pixels();
                        if origin.x == 0 && origin.y == 0 && w == aw && h == ah {
                            self.queue.write_texture(
                                wgpu::TexelCopyTextureInfo {
                                    texture: &state.texture,
                                    mip_level: 0,
                                    origin,
                                    aspect: wgpu::TextureAspect::All,
                                },
                                src,
                                wgpu::TexelCopyBufferLayout {
                                    offset: 0,
                                    bytes_per_row: Some(aw * 4),
                                    rows_per_image: Some(ah),
                                },
                                wgpu::Extent3d {
                                    width: w,
                                    height: h,
                                    depth_or_array_layers: 1,
                                },
                            );
                        } else {
                            // Upload only the dirty sub-rectangle; crop rows
                            // into a compact staging buffer so bytes_per_row
                            // matches the write extent.
                            let mut cropped = Vec::with_capacity((w * h * 4) as usize);
                            let ox = origin.x as usize;
                            let oy = origin.y as usize;
                            for row in 0..h as usize {
                                let start = ((oy + row) * aw as usize + ox) * 4;
                                let end = start + w as usize * 4;
                                cropped.extend_from_slice(&src[start..end]);
                            }
                            self.queue.write_texture(
                                wgpu::TexelCopyTextureInfo {
                                    texture: &state.texture,
                                    mip_level: 0,
                                    origin,
                                    aspect: wgpu::TextureAspect::All,
                                },
                                &cropped,
                                wgpu::TexelCopyBufferLayout {
                                    offset: 0,
                                    bytes_per_row: Some(w * 4),
                                    rows_per_image: Some(h),
                                },
                                wgpu::Extent3d {
                                    width: w,
                                    height: h,
                                    depth_or_array_layers: 1,
                                },
                            );
                        }
                    }
                }
                state.atlas.mark_uploaded();
            }
        }

        // Update viewport uniform.
        let frame_uniform = FrameUniform {
            viewport: [width as f32, height as f32, 0.0, 0.0],
        };
        self.queue
            .write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame_uniform));

        let pass_frame_bgs: Vec<wgpu::BindGroup> = prepared
            .passes
            .iter()
            .map(|pass| self.frame_bind_group_for(pass.viewport, [width, height]))
            .collect();
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("kani-render frame encoder"),
            });
        let draw_calls: usize = prepared.passes.iter().map(|p| p.commands.len()).sum();
        for (pass_index, pass_plan) in prepared.passes.iter().enumerate() {
            let pass_frame_bg = &pass_frame_bgs[pass_index];
            let (target_view, clear) = match pass_plan.target {
                PassTarget::Main => (view.clone(), self.clear_color),
                PassTarget::Layer(id) => {
                    let layer = self
                        .layers_active
                        .get(&id)
                        .ok_or(RenderError::Unsupported("unknown effect layer id"))?;
                    (layer.view.clone(), Color::TRANSPARENT)
                }
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("kani-render pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: clear.r as f64,
                            g: clear.g as f64,
                            b: clear.b as f64,
                            a: clear.a as f64,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            let vertex_base = pass_plan.vertex_base;
            for command in &pass_plan.commands {
                let slice = |offset: u64, size: u64| {
                    let b = vertex_buffer
                        .as_ref()
                        .expect("vertex commands require arena buffer");
                    b.slice((vertex_base + offset)..(vertex_base + offset + size))
                };
                match command {
                    Command::Rects {
                        offset,
                        size,
                        count,
                    } => {
                        pass.set_pipeline(&self.base.rect_pipeline);
                        pass.set_bind_group(0, pass_frame_bg, &[]);
                        pass.set_vertex_buffer(0, slice(*offset, *size));
                        pass.draw(0..4, 0..*count);
                    }
                    Command::Shapes {
                        offset,
                        size,
                        count,
                    } => {
                        pass.set_pipeline(&self.base.shape_pipeline);
                        pass.set_bind_group(0, pass_frame_bg, &[]);
                        pass.set_vertex_buffer(0, slice(*offset, *size));
                        pass.draw(0..*count, 0..1);
                    }
                    Command::Textured {
                        offset,
                        size,
                        count,
                        bind_group,
                    } => {
                        pass.set_pipeline(&self.base.quad_pipeline);
                        pass.set_bind_group(0, pass_frame_bg, &[]);
                        pass.set_bind_group(1, bind_group, &[]);
                        pass.set_vertex_buffer(0, slice(*offset, *size));
                        pass.draw(0..4, 0..*count);
                    }
                    Command::User {
                        pipeline,
                        bind_group,
                    } => {
                        pass.set_pipeline(pipeline);
                        pass.set_bind_group(0, bind_group, &[]);
                        pass.draw(0..4, 0..1);
                    }
                    Command::Overlay {
                        pipeline,
                        bind_groups,
                    } => {
                        pass.set_pipeline(pipeline);
                        for (slot, group) in bind_groups.iter().enumerate() {
                            pass.set_bind_group(slot as u32, group, &[]);
                        }
                        pass.draw(0..4, 0..1);
                    }
                }
            }
        }
        self.queue.submit(Some(encoder.finish()));
        for layer in &prepared.effect_layers {
            self.release_offscreen_layer(*layer);
        }

        let (textures, texture_bytes) = self.texture_accounting();
        let vram_estimate_bytes =
            texture_bytes + prepared.buffer_bytes + std::mem::size_of::<FrameUniform>() as u64;
        let (atlas_entries, atlas_pages, atlas_bytes, atlas_peak, atlas_evictions, atlas_clears) = {
            let state = self
                .shared
                .inner
                .atlas
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (
                state.atlas.entries(),
                state.atlas.pages(),
                state.atlas.bytes() as u64,
                state.atlas.peak_bytes() as u64,
                state.atlas.evictions(),
                state.atlas.clears(),
            )
        };
        let stats = RenderStats {
            nodes: scene.len(),
            visible_nodes: resolved.len(),
            draw_calls,
            textures,
            texture_bytes,
            vram_estimate_bytes,
            glyph_cache_hits: self.glyph_cache.hits(),
            glyph_cache_misses: self.glyph_cache.misses(),
            glyph_cache_bytes: self.glyph_cache.cached_bytes() as u64,
            glyph_cache_peak_bytes: self.glyph_cache.peak_bytes() as u64,
            glyph_cache_evictions: self.glyph_cache.evictions(),
            glyph_atlas_entries: atlas_entries,
            glyph_atlas_pages: atlas_pages,
            glyph_atlas_bytes: atlas_bytes,
            glyph_atlas_peak_bytes: atlas_peak,
            glyph_atlas_evictions: atlas_evictions,
            glyph_atlas_clears: atlas_clears,
            image_cache_hits: self.images.hits(),
            image_cache_misses: self.images.misses(),
            image_cache_entries: self.images.len(),
            image_cache_bytes: self.images.cached_bytes() as u64,
            image_cache_peak_bytes: self.images.peak_bytes() as u64,
            image_cache_evictions: self.images.evictions(),
            texture_cache_hits: self.texture_cache_hits,
            texture_cache_misses: self.texture_cache_misses,
            texture_cache_bytes: self.image_texture_bytes(),
            texture_cache_entries: self.textures.len(),
            texture_cache_evictions: self.texture_cache_evictions,
            layers_acquired: self.layers_acquired,
            layers_recycled: self.layers_recycled,
            layer_pool_bytes: self.layer_pool_bytes(),
            video_frames_uploaded: self.video_frames_uploaded,
            video_frames_skipped: self.video_frames_skipped,
            video_textures_released: self.video_textures_released,
            font_resolve_cache_entries: self.fonts.resolve_cache_len(),
            font_resolve_cache_evictions: self.fonts.resolve_cache_evictions(),
            rss_bytes: current_rss_bytes(),
        };
        self.last_stats = stats.clone();
        self.frame_dirty = false;
        Ok(stats)
    }

    fn prepare_frame(
        &mut self,
        resolved: &[ResolvedNode<'_>],
        width: u32,
        height: u32,
    ) -> Result<PreparedFrame, RenderError> {
        let mut frame = PreparedFrame {
            passes: Vec::new(),
            buffer_bytes: 0,
            effect_layers: Vec::new(),
        };
        self.frame_captures.clear();
        self.capture_stack.clear();
        let capture_jobs = collect_capture_jobs(resolved);
        for (_, capture) in capture_jobs {
            if !self.frame_captures.contains_key(&capture.key) {
                self.render_capture_layer(&capture, &mut frame)?;
            }
        }
        let mut subtree_end = vec![resolved.len(); resolved.len()];
        let mut stack: Vec<usize> = Vec::new();
        for (index, node) in resolved.iter().enumerate() {
            while let Some(&top) = stack.last() {
                if resolved[top].depth >= node.depth {
                    subtree_end[top] = index;
                    stack.pop();
                } else {
                    break;
                }
            }
            stack.push(index);
        }
        let mut builder = PassBuilder::new();
        let mut index = 0usize;
        while index < resolved.len() {
            let end = subtree_end[index];
            self.emit_node(
                resolved,
                &subtree_end,
                index,
                end,
                width,
                height,
                &mut builder,
                &mut frame,
                1.0,
                [0.0, 0.0],
            )?;
            index = end;
        }
        flush_pending(
            &mut builder.pending,
            &mut builder.commands,
            &mut builder.buffer_bytes,
            &mut builder.vertex_data,
        );
        frame.buffer_bytes += builder.buffer_bytes;
        frame.passes.push(PassPlan {
            target: PassTarget::Main,
            viewport: [width, height],
            commands: builder.commands,
            vertex_data: builder.vertex_data,
            vertex_base: 0,
        });
        Ok(frame)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_node(
        &mut self,
        resolved: &[ResolvedNode<'_>],
        subtree_end: &[usize],
        index: usize,
        end: usize,
        width: u32,
        height: u32,
        builder: &mut PassBuilder,
        frame: &mut PreparedFrame,
        opacity_scale: f32,
        origin: [f32; 2],
    ) -> Result<(), RenderError> {
        let r = &resolved[index];
        let has_children = end > index + 1;
        let local_opacity = r.local_opacity.clamp(0.0, 1.0);
        let own_rounded_clip = r.own_rounded_clip && r.clip_radius > 0.5 && r.clip.is_some();
        // A captured ShaderEffectSource displays its offscreen capture instead
        // of the source subtree (the subtree remains in the scene for scene
        // introspection/compatibility).
        if let Some(capture) = r.capture {
            if let Some(&layer) = self.frame_captures.get(&capture.key) {
                let effective = (r.opacity * opacity_scale).clamp(0.0, 1.0);
                let quad = QuadInstance {
                    matrix: r.transform.linear(),
                    translation: [r.transform.tx - origin[0], r.transform.ty - origin[1]],
                    size: [r.size[0], r.size[1]],
                    color: [1.0, 1.0, 1.0, effective],
                    clip: encode_clip_offset(r, origin),
                    uv_rect: [0.0, 0.0, 1.0, 1.0],
                    flags: [0.0, 1.0, 1.0, 1.0],
                };
                let bg = self.layer_bind_group(layer)?;
                push_quad(
                    &mut builder.pending,
                    &mut builder.commands,
                    &mut builder.buffer_bytes,
                    &mut builder.vertex_data,
                    &format!("capture:{}", capture.key),
                    &bg,
                    quad,
                );
                return Ok(());
            }
        }
        if r.effect.is_some() || r.mask.is_some() {
            let effect = r.effect.copied().unwrap_or_default();
            return self.emit_effect_node(
                resolved,
                subtree_end,
                index,
                end,
                width,
                height,
                &effect,
                builder,
                frame,
                opacity_scale,
                origin,
            );
        }
        // An item with children and opacity < 1 must be composited as an
        // isolated group so overlapping children do not show through each
        // other. Rounded clips likewise render into a layer before applying a
        // rounded alpha mask.
        let opacity_group = has_children && local_opacity < 0.999;
        if opacity_group || own_rounded_clip {
            let (content_scale, output_alpha) = if local_opacity < 0.999 {
                (opacity_scale / local_opacity.max(1e-5), local_opacity)
            } else {
                (opacity_scale, 1.0)
            };
            let content_id = self.acquire_offscreen_layer(width, height)?;
            frame.effect_layers.push(content_id);
            let mut content_builder = PassBuilder::new();
            self.emit_paint(
                resolved,
                index,
                width,
                height,
                &mut content_builder,
                content_scale,
                origin,
            )?;
            let mut child = index + 1;
            while child < end {
                let child_end = subtree_end[child];
                self.emit_node(
                    resolved,
                    subtree_end,
                    child,
                    child_end,
                    width,
                    height,
                    &mut content_builder,
                    frame,
                    content_scale,
                    origin,
                )?;
                child = child_end;
            }
            flush_pending(
                &mut content_builder.pending,
                &mut content_builder.commands,
                &mut content_builder.buffer_bytes,
                &mut content_builder.vertex_data,
            );
            frame.buffer_bytes += content_builder.buffer_bytes;
            frame.passes.push(PassPlan {
                target: PassTarget::Layer(content_id.0),
                viewport: [width, height],
                commands: content_builder.commands,
                vertex_data: content_builder.vertex_data,
                vertex_base: 0,
            });
            let mut final_id = content_id;
            if own_rounded_clip {
                let clip = resolved[index].clip.unwrap_or(crate::scene::RectF {
                    x: 0.0,
                    y: 0.0,
                    width: width as f32,
                    height: height as f32,
                });
                final_id = self.apply_rounded_clip_mask(
                    frame,
                    final_id,
                    clip,
                    resolved[index].clip_radius,
                    width,
                    height,
                    origin,
                )?;
            }
            self.push_layer_quad(
                resolved,
                index,
                final_id,
                RectF {
                    x: origin[0],
                    y: origin[1],
                    width: width as f32,
                    height: height as f32,
                },
                origin,
                output_alpha,
                builder,
            )?;
            return Ok(());
        }
        self.emit_paint(
            resolved,
            index,
            width,
            height,
            builder,
            opacity_scale,
            origin,
        )?;
        let mut child = index + 1;
        while child < end {
            let child_end = subtree_end[child];
            self.emit_node(
                resolved,
                subtree_end,
                child,
                child_end,
                width,
                height,
                builder,
                frame,
                opacity_scale,
                origin,
            )?;
            child = child_end;
        }
        Ok(())
    }

    fn render_capture_layer(
        &mut self,
        capture: &CaptureDef,
        frame: &mut PreparedFrame,
    ) -> Result<(), RenderError> {
        if self.capture_stack.contains(&capture.key) {
            if self.diagnostics.len() < 64 {
                self.diagnostics.push(format!(
                    "ShaderEffectSource '{}' recursive capture cycle ignored",
                    capture.key
                ));
            }
            return Ok(());
        }
        if self.frame_captures.contains_key(&capture.key) {
            return Ok(());
        }
        let w = capture.texture_size[0].clamp(1, self.max_layer_dimension.max(1));
        let h = capture.texture_size[1].clamp(1, self.max_layer_dimension.max(1));
        let layer = self.acquire_offscreen_layer(w, h)?;
        frame.effect_layers.push(layer);
        self.frame_captures.insert(capture.key.clone(), layer);
        self.capture_stack.push(capture.key.clone());
        let resolved = capture.scene.resolve();
        let nested = collect_capture_jobs(&resolved);
        for (_, child) in nested {
            if child.key == capture.key || self.capture_stack.contains(&child.key) {
                if self.diagnostics.len() < 64 {
                    self.diagnostics.push(format!(
                        "ShaderEffectSource '{}' recursive capture cycle ignored",
                        child.key
                    ));
                }
                continue;
            }
            if !self.frame_captures.contains_key(&child.key) {
                self.render_capture_layer(&child, frame)?;
            }
        }
        let ends = compute_subtree_ends(&resolved);
        let mut builder = PassBuilder::new();
        let mut index = 0usize;
        while index < resolved.len() {
            let node_end = ends[index];
            self.emit_node(
                &resolved,
                &ends,
                index,
                node_end,
                w,
                h,
                &mut builder,
                frame,
                1.0,
                [0.0, 0.0],
            )?;
            index = node_end;
        }
        flush_pending(
            &mut builder.pending,
            &mut builder.commands,
            &mut builder.buffer_bytes,
            &mut builder.vertex_data,
        );
        frame.buffer_bytes += builder.buffer_bytes;
        frame.passes.push(PassPlan {
            target: PassTarget::Layer(layer.0),
            viewport: [w, h],
            commands: builder.commands,
            vertex_data: builder.vertex_data,
            vertex_base: 0,
        });
        self.capture_stack.pop();
        Ok(())
    }

    /// Renders an auxiliary effect scene (foreground/mask/displacement) into a
    /// region-sized layer using the same world coordinate origin as the effect.
    fn render_aux_scene(
        &mut self,
        scene: &Scene,
        region: RectF,
        frame: &mut PreparedFrame,
    ) -> Result<LayerId, RenderError> {
        let w = (region.width.round() as u32).max(1);
        let h = (region.height.round() as u32).max(1);
        let layer = self.acquire_offscreen_layer(w, h)?;
        frame.effect_layers.push(layer);
        let resolved = scene.resolve();
        let ends = compute_subtree_ends(&resolved);
        let mut builder = PassBuilder::new();
        let mut index = 0usize;
        while index < resolved.len() {
            let node_end = ends[index];
            self.emit_node(
                &resolved,
                &ends,
                index,
                node_end,
                w,
                h,
                &mut builder,
                frame,
                1.0,
                [region.x, region.y],
            )?;
            index = node_end;
        }
        flush_pending(
            &mut builder.pending,
            &mut builder.commands,
            &mut builder.buffer_bytes,
            &mut builder.vertex_data,
        );
        frame.buffer_bytes += builder.buffer_bytes;
        frame.passes.push(PassPlan {
            target: PassTarget::Layer(layer.0),
            viewport: [w, h],
            commands: builder.commands,
            vertex_data: builder.vertex_data,
            vertex_base: 0,
        });
        Ok(layer)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_effect_node(
        &mut self,
        resolved: &[ResolvedNode<'_>],
        subtree_end: &[usize],
        index: usize,
        end: usize,
        target_width: u32,
        target_height: u32,
        effect: &Effect,
        main_builder: &mut PassBuilder,
        frame: &mut PreparedFrame,
        opacity_scale: f32,
        parent_origin: [f32; 2],
    ) -> Result<(), RenderError> {
        let r = &resolved[index];
        let params = r
            .effect_params
            .cloned()
            .unwrap_or_else(EffectParams::default);
        let region = compute_effect_region(
            resolved,
            index,
            end,
            effect,
            &params,
            target_width,
            target_height,
            parent_origin,
        );
        if region.is_empty() {
            return Ok(());
        }
        let rw = (region.width.round() as u32).max(1);
        let rh = (region.height.round() as u32).max(1);
        let origin = [region.x, region.y];
        let local_opacity = r.local_opacity.clamp(0.0, 1.0);
        let (content_scale, output_alpha) = if local_opacity < 0.999 {
            (opacity_scale / local_opacity.max(1e-5), local_opacity)
        } else {
            (opacity_scale, 1.0)
        };
        let content_id = self.acquire_offscreen_layer(rw, rh)?;
        frame.effect_layers.push(content_id);
        let mut content_builder = PassBuilder::new();
        self.emit_paint(
            resolved,
            index,
            rw,
            rh,
            &mut content_builder,
            content_scale,
            origin,
        )?;
        let mut child = index + 1;
        while child < end {
            let child_end = subtree_end[child];
            self.emit_node(
                resolved,
                subtree_end,
                child,
                child_end,
                rw,
                rh,
                &mut content_builder,
                frame,
                content_scale,
                origin,
            )?;
            child = child_end;
        }
        flush_pending(
            &mut content_builder.pending,
            &mut content_builder.commands,
            &mut content_builder.buffer_bytes,
            &mut content_builder.vertex_data,
        );
        frame.buffer_bytes += content_builder.buffer_bytes;
        frame.passes.push(PassPlan {
            target: PassTarget::Layer(content_id.0),
            viewport: [rw, rh],
            commands: content_builder.commands,
            vertex_data: content_builder.vertex_data,
            vertex_base: 0,
        });

        let mut current_id = content_id;
        // Render an attached alpha mask scene and apply it to the content
        // before blur/shadow/color adjustments so effects derive from the
        // masked silhouette (Qt MultiEffect semantics).
        if let Some(mask_def) = r.mask {
            let mask_invert = mask_def.invert;
            let mask_layer = self.render_aux_scene(&mask_def.scene, region, frame)?;
            let masked_layer = self.acquire_offscreen_layer(rw, rh)?;
            frame.effect_layers.push(masked_layer);
            let content_bg = self.layer_bind_group(current_id)?;
            let mask_bg = self.layer_bind_group(mask_layer)?;
            let params = CompositeParams {
                flags: [0.0, 1.0, if mask_invert { 1.0 } else { 0.0 }, 0.0],
                ..Default::default()
            };
            let uniform_bg = self.effect_uniform_bind_group(bytemuck::bytes_of(&params));
            frame.buffer_bytes += std::mem::size_of::<CompositeParams>() as u64;
            frame.passes.push(PassPlan {
                target: PassTarget::Layer(masked_layer.0),
                viewport: [rw, rh],
                commands: vec![Command::Overlay {
                    pipeline: self.base.composite_pipeline.clone(),
                    bind_groups: vec![uniform_bg, content_bg.clone(), content_bg.clone(), mask_bg],
                }],
                vertex_data: Vec::new(),
                vertex_base: 0,
            });
            current_id = masked_layer;
        }
        let blur_radius = effect.blur_radius_px();
        match params.blur_mode {
            BlurMode::Isotropic if blur_radius > 0.05 => {
                let scratch_id = self.acquire_offscreen_layer(rw, rh)?;
                frame.effect_layers.push(scratch_id);
                self.push_blur_pass(
                    frame,
                    current_id,
                    scratch_id,
                    [blur_radius / 8.0 / rw as f32, 0.0, 0.0, 0.0],
                )?;
                self.push_blur_pass(
                    frame,
                    scratch_id,
                    current_id,
                    [0.0, blur_radius / 8.0 / rh as f32, 0.0, 0.0],
                )?;
            }
            BlurMode::Directional if blur_radius > 0.05 => {
                let scratch_id = self.acquire_offscreen_layer(rw, rh)?;
                frame.effect_layers.push(scratch_id);
                let dx = params.direction_angle.cos();
                let dy = params.direction_angle.sin();
                self.push_blur_pass(
                    frame,
                    current_id,
                    scratch_id,
                    [
                        dx * blur_radius / 8.0 / rw as f32,
                        dy * blur_radius / 8.0 / rh as f32,
                        0.0,
                        0.0,
                    ],
                )?;
                current_id = scratch_id;
            }
            BlurMode::Zoom | BlurMode::Radial | BlurMode::Masked => {
                // Computed through the composite pipeline below as an
                // advanced op (7/8/9). Nothing to do here.
            }
            _ => {}
        }

        let mut aux_layer: Option<LayerId> = None;
        if let Some(aux) = &params.aux_scene {
            if matches!(params.op, 1 | 2 | 6 | 9) {
                aux_layer = Some(self.render_aux_scene(aux, region, frame)?);
            }
        }

        let mut shadow_id: Option<LayerId> = None;
        let shadow_active =
            effect.shadow_enabled && effect.shadow_opacity > 0.0 && effect.shadow_color.a > 0.0;
        if shadow_active {
            let shadow_layer = self.acquire_offscreen_layer(rw, rh)?;
            frame.effect_layers.push(shadow_layer);
            let input_bg = self.layer_bind_group(current_id)?;
            let shadow_params = ShadowParams {
                offset_opacity: [
                    effect.shadow_offset[0] / rw as f32,
                    effect.shadow_offset[1] / rh as f32,
                    effect.shadow_opacity,
                    0.0,
                ],
                color: effect.shadow_color.to_array(),
            };
            let uniform_bg = self.effect_uniform_bind_group(bytemuck::bytes_of(&shadow_params));
            frame.buffer_bytes += std::mem::size_of::<ShadowParams>() as u64;
            frame.passes.push(PassPlan {
                target: PassTarget::Layer(shadow_layer.0),
                viewport: [rw, rh],
                commands: vec![Command::Overlay {
                    pipeline: self.base.shadow_pipeline.clone(),
                    bind_groups: vec![uniform_bg, input_bg],
                }],
                vertex_data: Vec::new(),
                vertex_base: 0,
            });
            let shadow_radius = effect.shadow_blur_radius_px();
            if shadow_radius > 0.05 {
                let scratch_id = self.acquire_offscreen_layer(rw, rh)?;
                frame.effect_layers.push(scratch_id);
                self.push_blur_pass(
                    frame,
                    shadow_layer,
                    scratch_id,
                    [shadow_radius / 8.0 / rw as f32, 0.0, 0.0, 0.0],
                )?;
                self.push_blur_pass(
                    frame,
                    scratch_id,
                    shadow_layer,
                    [0.0, shadow_radius / 8.0 / rh as f32, 0.0, 0.0],
                )?;
            }
            shadow_id = Some(shadow_layer);
        }

        // Advanced blur ops (zoom/radial/masked blur) produce a new content
        // layer through the composite pipeline before shadow/color passes.
        if matches!(params.op, 7 | 8 | 9) {
            let blur_layer = self.acquire_offscreen_layer(rw, rh)?;
            frame.effect_layers.push(blur_layer);
            let content_bg = self.layer_bind_group(current_id)?;
            let aux_bg = match aux_layer {
                Some(id) => self.layer_bind_group(id)?,
                None => content_bg.clone(),
            };
            let mut cp = CompositeParams::default();
            cp.flags = [0.0, 0.0, 0.0, params.op as f32];
            cp.misc[0] = params.gamma;
            cp.misc2[0] = params.blend_mode as f32;
            let zoom_px = params
                .zoom_length
                .max(if params.op == 7 { blur_radius } else { 0.0 });
            cp.misc2[1] = if params.op == 7 {
                zoom_px / rw.max(rh) as f32
            } else {
                0.0
            };
            let mask_radius = if params.op == 9 {
                params.mask_blur_radius.max(blur_radius)
            } else {
                0.0
            };
            cp.misc2[2] = mask_radius / rw.max(rh) as f32;
            cp.misc2[3] = if params.op == 8 {
                params.radial_angle.to_radians()
            } else {
                0.0
            };
            cp.misc3[0] = params.zoom_offset[0] / rw as f32;
            cp.misc3[1] = params.zoom_offset[1] / rh as f32;
            let uniform_bg = self.effect_uniform_bind_group(bytemuck::bytes_of(&cp));
            frame.buffer_bytes += std::mem::size_of::<CompositeParams>() as u64;
            frame.passes.push(PassPlan {
                target: PassTarget::Layer(blur_layer.0),
                viewport: [rw, rh],
                commands: vec![Command::Overlay {
                    pipeline: self.base.composite_pipeline.clone(),
                    bind_groups: vec![uniform_bg, content_bg.clone(), content_bg.clone(), aux_bg],
                }],
                vertex_data: Vec::new(),
                vertex_base: 0,
            });
            current_id = blur_layer;
        }

        let op_kind = if matches!(params.op, 7 | 8 | 9) {
            0u8
        } else {
            params.op
        };
        let needs_composite =
            shadow_id.is_some() || effect.has_color_adjustments() || params.is_advanced();
        let mut final_id = if needs_composite {
            let final_layer = self.acquire_offscreen_layer(rw, rh)?;
            frame.effect_layers.push(final_layer);
            let content_bg = self.layer_bind_group(current_id)?;
            let shadow_bg = if let Some(shadow_id) = shadow_id {
                self.layer_bind_group(shadow_id)?
            } else if let Some(aux_id) = aux_layer {
                self.layer_bind_group(aux_id)?
            } else {
                content_bg.clone()
            };
            let mask_bg = if let Some(aux_id) = aux_layer {
                if op_kind == 9 || matches!(params.op, 1 | 2 | 6) {
                    self.layer_bind_group(aux_id)?
                } else {
                    content_bg.clone()
                }
            } else {
                content_bg.clone()
            };
            let perspective = params.perspective;
            let cp = CompositeParams {
                adjust: [
                    effect.brightness,
                    effect.contrast,
                    effect.saturation,
                    effect.colorization,
                ],
                colorization: effect.colorization_color.to_array(),
                flags: [
                    if shadow_id.is_some() && op_kind == 0 {
                        1.0
                    } else {
                        0.0
                    },
                    0.0,
                    0.0,
                    op_kind as f32,
                ],
                levels: params.levels,
                misc: [
                    params.gamma,
                    params.threshold,
                    params.threshold_smoothness,
                    params.displacement,
                ],
                misc2: [
                    params.blend_mode as f32,
                    params.magnifier_zoom.max(0.01),
                    params.magnifier_radius / rw.max(rh) as f32,
                    if op_kind == 6 {
                        if aux_layer.is_some() { 1.0 } else { 0.0 }
                    } else {
                        params.radial_angle.to_radians()
                    },
                ],
                misc3: [
                    0.0,
                    0.0,
                    perspective[8],
                    if params.perspective_grid { 1.0 } else { 0.0 },
                ],
                persp0: [
                    perspective[0],
                    perspective[1],
                    perspective[2],
                    perspective[3],
                ],
                persp1: [
                    perspective[4],
                    perspective[5],
                    perspective[6],
                    perspective[7],
                ],
            };
            let uniform_bg = self.effect_uniform_bind_group(bytemuck::bytes_of(&cp));
            frame.buffer_bytes += std::mem::size_of::<CompositeParams>() as u64;
            frame.passes.push(PassPlan {
                target: PassTarget::Layer(final_layer.0),
                viewport: [rw, rh],
                commands: vec![Command::Overlay {
                    pipeline: self.base.composite_pipeline.clone(),
                    bind_groups: vec![uniform_bg, content_bg, shadow_bg, mask_bg],
                }],
                vertex_data: Vec::new(),
                vertex_base: 0,
            });
            final_layer
        } else {
            current_id
        };
        if r.own_rounded_clip && r.clip_radius > 0.5 {
            if let Some(clip) = r.clip {
                final_id = self.apply_rounded_clip_mask(
                    frame,
                    final_id,
                    clip,
                    r.clip_radius,
                    rw,
                    rh,
                    origin,
                )?;
            }
        }
        self.push_layer_quad(
            resolved,
            index,
            final_id,
            region,
            parent_origin,
            output_alpha,
            main_builder,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_rounded_clip_mask(
        &mut self,
        frame: &mut PreparedFrame,
        content_id: LayerId,
        clip: RectF,
        radius: f32,
        width: u32,
        height: u32,
        origin: [f32; 2],
    ) -> Result<LayerId, RenderError> {
        let mask_layer = self.acquire_offscreen_layer(width, height)?;
        frame.effect_layers.push(mask_layer);
        let mask_instance = RectInstance {
            matrix: [1.0, 0.0, 0.0, 1.0],
            translation: [clip.x - origin[0], clip.y - origin[1]],
            size: [clip.width.max(0.0), clip.height.max(0.0)],
            color: [1.0, 1.0, 1.0, 1.0],
            clip: [-1.0, -1.0, width as f32 + 2.0, height as f32 + 2.0],
            aux: [radius.max(0.0), 0.0, 0.0, 0.0],
            grad0: [0.0; 4],
            grad1: [0.0; 4],
            stops: [[0.0; 4]; 4],
            stop_pos: [0.0; 4],
            border_color: [0.0; 4],
        };
        let mut mask_builder = PassBuilder::new();
        mask_builder.pending = Pending::Rects(vec![mask_instance]);
        flush_pending(
            &mut mask_builder.pending,
            &mut mask_builder.commands,
            &mut mask_builder.buffer_bytes,
            &mut mask_builder.vertex_data,
        );
        frame.buffer_bytes += mask_builder.buffer_bytes;
        frame.passes.push(PassPlan {
            target: PassTarget::Layer(mask_layer.0),
            viewport: [width, height],
            commands: mask_builder.commands,
            vertex_data: mask_builder.vertex_data,
            vertex_base: 0,
        });
        let masked_layer = self.acquire_offscreen_layer(width, height)?;
        frame.effect_layers.push(masked_layer);
        let content_bg = self.layer_bind_group(content_id)?;
        let mask_bg = self.layer_bind_group(mask_layer)?;
        let params = CompositeParams {
            flags: [0.0, 1.0, 0.0, 0.0],
            ..Default::default()
        };
        let uniform_bg = self.effect_uniform_bind_group(bytemuck::bytes_of(&params));
        frame.buffer_bytes += std::mem::size_of::<CompositeParams>() as u64;
        frame.passes.push(PassPlan {
            target: PassTarget::Layer(masked_layer.0),
            viewport: [width, height],
            commands: vec![Command::Overlay {
                pipeline: self.base.composite_pipeline.clone(),
                bind_groups: vec![uniform_bg, content_bg.clone(), content_bg, mask_bg],
            }],
            vertex_data: Vec::new(),
            vertex_base: 0,
        });
        Ok(masked_layer)
    }

    #[allow(clippy::too_many_arguments)]
    fn push_layer_quad(
        &mut self,
        resolved: &[ResolvedNode<'_>],
        index: usize,
        layer: LayerId,
        region: RectF,
        origin: [f32; 2],
        opacity: f32,
        builder: &mut PassBuilder,
    ) -> Result<(), RenderError> {
        let final_bg = self.layer_bind_group(layer)?;
        let r = &resolved[index];
        let quad = QuadInstance {
            matrix: [1.0, 0.0, 0.0, 1.0],
            translation: [region.x - origin[0], region.y - origin[1]],
            size: [region.width.max(1.0), region.height.max(1.0)],
            color: [1.0, 1.0, 1.0, opacity.clamp(0.0, 1.0)],
            clip: encode_clip_offset(r, origin),
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            flags: [0.0, 1.0, 1.0, 1.0],
        };
        push_quad(
            &mut builder.pending,
            &mut builder.commands,
            &mut builder.buffer_bytes,
            &mut builder.vertex_data,
            &format!("layer:{}", layer.0),
            &final_bg,
            quad,
        );
        Ok(())
    }

    fn layer_view(&self, id: LayerId) -> Result<wgpu::TextureView, RenderError> {
        self.layers_active
            .get(&id.0)
            .map(|layer| layer.view.clone())
            .ok_or(RenderError::Unsupported("unknown offscreen layer id"))
    }

    fn push_blur_pass(
        &mut self,
        frame: &mut PreparedFrame,
        input: LayerId,
        target: LayerId,
        step: [f32; 4],
    ) -> Result<(), RenderError> {
        let input_bg = self.layer_bind_group(input)?;
        let viewport = self
            .layers_active
            .get(&target.0)
            .map(|layer| [layer.width, layer.height])
            .unwrap_or([1, 1]);
        let params = BlurParams { step };
        let uniform_bg = self.effect_uniform_bind_group(bytemuck::bytes_of(&params));
        frame.buffer_bytes += std::mem::size_of::<BlurParams>() as u64;
        frame.passes.push(PassPlan {
            target: PassTarget::Layer(target.0),
            viewport,
            commands: vec![Command::Overlay {
                pipeline: self.base.blur_pipeline.clone(),
                bind_groups: vec![uniform_bg, input_bg],
            }],
            vertex_data: Vec::new(),
            vertex_base: 0,
        });
        Ok(())
    }

    fn emit_paint(
        &mut self,
        resolved: &[ResolvedNode<'_>],
        index: usize,
        width: u32,
        height: u32,
        builder: &mut PassBuilder,
        opacity_scale: f32,
        origin: [f32; 2],
    ) -> Result<(), RenderError> {
        let r = &resolved[index];
        let clip = encode_clip_offset(r, origin);
        let effective_opacity = (r.opacity * opacity_scale).clamp(0.0, 1.0);
        let world_point = |p: [f32; 2]| -> [f32; 2] {
            let w = r.transform.transform_point(p);
            [w[0] - origin[0], w[1] - origin[1]]
        };
        let atlas_bg = self.shared_atlas_bind_group();
        match r.kind {
            NodeKind::Group => {}
            NodeKind::Rect {
                color,
                radius,
                border,
                gradient,
            } => {
                let mut instance = build_rect_instance(
                    r,
                    *color,
                    *radius,
                    border.as_ref(),
                    gradient.as_ref(),
                    clip,
                    effective_opacity,
                );
                instance.translation[0] -= origin[0];
                instance.translation[1] -= origin[1];
                match &mut builder.pending {
                    Pending::Rects(v) => v.push(instance),
                    _ => {
                        flush_pending(
                            &mut builder.pending,
                            &mut builder.commands,
                            &mut builder.buffer_bytes,
                            &mut builder.vertex_data,
                        );
                        builder.pending = Pending::Rects(vec![instance]);
                    }
                }
            }
            NodeKind::Text { text, style, color } => {
                if text.is_empty() {
                    return Ok(());
                }
                let constrained = style.wrap_mode != crate::text::TextWrapMode::NoWrap
                    || style.elide != crate::text::TextElideMode::None;
                let max_width = if constrained && r.size[0] > 0.0 {
                    Some(r.size[0])
                } else {
                    None
                };
                let layout_key = layout_cache_key(style, text, max_width, style.max_lines);
                let layout = if let Some((layout, used)) = self.layout_cache.get_mut(&layout_key) {
                    *used = self.frame_counter;
                    Arc::clone(layout)
                } else {
                    let shaped = Arc::new(self.fonts.layout_with_options(
                        style,
                        text,
                        max_width,
                        style.max_lines,
                    ));
                    if self.layout_cache.len() >= LAYOUT_CACHE_MAX {
                        if let Some(old) = self.layout_order.pop_front() {
                            self.layout_cache.remove(&old);
                        }
                    }
                    self.layout_cache.insert(
                        layout_key.clone(),
                        (Arc::clone(&shaped), self.frame_counter),
                    );
                    self.layout_order.push_back(layout_key);
                    shaped
                };
                if layout.glyphs.is_empty() {
                    return Ok(());
                }
                let offset_y = match style.vertical_alignment {
                    VerticalAlignment::Top => 0.0,
                    VerticalAlignment::Center => (r.size[1] - layout.height) * 0.5,
                    VerticalAlignment::Bottom => r.size[1] - layout.height,
                };
                let line_offset_x = |g: &PositionedGlyph| -> f32 {
                    let line_index = g.line_index.min(layout.line_widths.len().saturating_sub(1));
                    let line_width = layout
                        .line_widths
                        .get(line_index)
                        .copied()
                        .unwrap_or(layout.width);
                    let align = layout
                        .line_alignments
                        .get(line_index)
                        .copied()
                        .unwrap_or(style.horizontal_alignment);
                    match align {
                        HorizontalAlignment::Left => 0.0,
                        HorizontalAlignment::Center => (r.size[0] - line_width) * 0.5,
                        HorizontalAlignment::Right => r.size[0] - line_width,
                    }
                };
                let make_text_rect = |local_x: f32,
                                      local_y: f32,
                                      width: f32,
                                      height: f32,
                                      color: Color|
                 -> RectInstance {
                    let world = r.transform.transform_point([local_x, local_y]);
                    RectInstance {
                        matrix: r.transform.linear(),
                        translation: world,
                        size: [width, height],
                        color: color.with_alpha(effective_opacity).to_array(),
                        clip,
                        aux: [0.0; 4],
                        grad0: [0.0; 4],
                        grad1: [0.0; 4],
                        stops: [[0.0; 4]; 4],
                        stop_pos: [0.0; 4],
                        border_color: [0.0; 4],
                    }
                };
                let mut backgrounds: Vec<RectInstance> = Vec::new();
                for g in &layout.glyphs {
                    if let Some(bg) = g.background {
                        let size = if g.font_size > 0.0 {
                            g.font_size
                        } else {
                            style.font_size
                        };
                        let local_x = g.x + line_offset_x(g);
                        let local_y = g.y + offset_y - size * 0.85;
                        backgrounds.push(make_text_rect(
                            local_x,
                            local_y,
                            g.advance.max(1.0) + style.letter_spacing.max(0.0),
                            size * 1.15,
                            bg,
                        ));
                    }
                }
                if !backgrounds.is_empty() {
                    match &mut builder.pending {
                        Pending::Rects(existing) => existing.extend(backgrounds),
                        _ => {
                            flush_pending(
                                &mut builder.pending,
                                &mut builder.commands,
                                &mut builder.buffer_bytes,
                                &mut builder.vertex_data,
                            );
                            builder.pending = Pending::Rects(backgrounds);
                        }
                    }
                }
                let mut underlines: Vec<RectInstance> = Vec::new();
                for g in &layout.glyphs {
                    let size = if g.font_size > 0.0 {
                        g.font_size
                    } else {
                        style.font_size
                    };
                    let offset_x = line_offset_x(g);
                    let (base_x, sub_x) = if style.subpixel {
                        let q = ((g.x + offset_x) * 4.0).round() as i32;
                        let base_q = q - q.rem_euclid(4);
                        (base_q as f32 / 4.0, (q - base_q) as u8)
                    } else {
                        (g.x + offset_x, 0u8)
                    };
                    let key = GlyphCacheKey::new(g.font, g.glyph_id, size, sub_x, 0);
                    let offset = key.subpixel_offset();
                    let glyph_color = g.color.unwrap_or(*color);
                    let text_color = glyph_color.with_alpha(effective_opacity).to_array();
                    let is_color = self.fonts.is_color_face(g.font);
                    if is_color {
                        let color_bitmap = {
                            let fonts = &self.fonts;
                            let cache = &mut self.color_glyph_cache;
                            cache.get_or_insert_with(key, || {
                                rasterize_color_glyph(
                                    fonts,
                                    g.font,
                                    g.glyph_id,
                                    key.size(),
                                    offset,
                                    g.advance,
                                )
                            })
                        };
                        let Some(bitmap) = color_bitmap else {
                            continue;
                        };
                        if bitmap.width == 0 || bitmap.height == 0 {
                            continue;
                        }
                        let inserted = {
                            let mut state = self
                                .shared
                                .inner
                                .atlas
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            let region = state.atlas.insert_color(key, &bitmap);
                            if region.is_none() {
                                state.overflowed = true;
                            }
                            region
                        };
                        let Some(region) = inserted else {
                            self.diagnostics.push(
                                "glyph atlas is full; it will be reclaimed on the next frame"
                                    .into(),
                            );
                            continue;
                        };
                        let local_x = base_x + bitmap.left as f32;
                        let local_y = g.y + offset_y - bitmap.top as f32;
                        let quad = QuadInstance {
                            matrix: r.transform.linear(),
                            translation: world_point([local_x, local_y]),
                            size: [bitmap.width as f32, bitmap.height as f32],
                            color: [1.0, 1.0, 1.0, effective_opacity],
                            clip,
                            uv_rect: region.uv,
                            flags: [0.0, 1.0, 1.0, 0.0],
                        };
                        push_quad(
                            &mut builder.pending,
                            &mut builder.commands,
                            &mut builder.buffer_bytes,
                            &mut builder.vertex_data,
                            ATLAS_KEY,
                            &atlas_bg,
                            quad,
                        );
                    } else {
                        let glyph_opt = {
                            let fonts = &self.fonts;
                            let cache = &mut self.glyph_cache;
                            cache.get_or_insert_with(key, || {
                                rasterize_glyph(
                                    fonts,
                                    g.font,
                                    g.glyph_id,
                                    key.size(),
                                    offset,
                                    g.advance,
                                )
                            })
                        };
                        let Some(bitmap) = glyph_opt else {
                            continue;
                        };
                        if bitmap.width == 0 || bitmap.height == 0 {
                            continue;
                        }
                        let inserted = {
                            let mut state = self
                                .shared
                                .inner
                                .atlas
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            let region = state.atlas.insert(key, &bitmap);
                            if region.is_none() {
                                state.overflowed = true;
                            }
                            region
                        };
                        let Some(region) = inserted else {
                            // Do not reset mid-frame: quads already queued may
                            // reference existing atlas regions. The atlas is
                            // reclaimed at the start of the next frame.
                            self.diagnostics.push(
                                "glyph atlas is full; it will be reclaimed on the next frame"
                                    .into(),
                            );
                            continue;
                        };
                        let local_x = base_x + bitmap.left as f32;
                        let local_y = g.y + offset_y - bitmap.top as f32;
                        let quad = QuadInstance {
                            matrix: r.transform.linear(),
                            translation: world_point([local_x, local_y]),
                            size: [bitmap.width as f32, bitmap.height as f32],
                            color: text_color,
                            clip,
                            uv_rect: region.uv,
                            flags: [0.0, 1.0, 1.0, 0.0],
                        };
                        push_quad(
                            &mut builder.pending,
                            &mut builder.commands,
                            &mut builder.buffer_bytes,
                            &mut builder.vertex_data,
                            ATLAS_KEY,
                            &atlas_bg,
                            quad,
                        );
                    }
                    if g.underline {
                        let thickness = (size * 0.06).max(1.0);
                        let underline_y = g.y + offset_y + size * 0.12;
                        underlines.push(make_text_rect(
                            base_x,
                            underline_y,
                            g.advance.max(1.0),
                            thickness,
                            glyph_color,
                        ));
                    }
                    if g.strike {
                        let thickness = (size * 0.06).max(1.0);
                        let strike_y = g.y + offset_y - size * 0.3;
                        underlines.push(make_text_rect(
                            base_x,
                            strike_y,
                            g.advance.max(1.0),
                            thickness,
                            glyph_color,
                        ));
                    }
                }
                if !underlines.is_empty() {
                    match &mut builder.pending {
                        Pending::Rects(existing) => existing.extend(underlines),
                        _ => {
                            flush_pending(
                                &mut builder.pending,
                                &mut builder.commands,
                                &mut builder.buffer_bytes,
                                &mut builder.vertex_data,
                            );
                            builder.pending = Pending::Rects(underlines);
                        }
                    }
                }
            }
            NodeKind::Image { source, fit } => {
                let Some((key, bind_group, img_w, img_h)) = self.ensure_image_texture(source)
                else {
                    return Ok(());
                };
                let Some((dx, dy, dw, dh, uv_rect, tile)) =
                    compute_image_quad(r.size, (img_w as f32, img_h as f32), *fit)
                else {
                    return Ok(());
                };
                let quad = QuadInstance {
                    matrix: r.transform.linear(),
                    translation: world_point([dx, dy]),
                    size: [dw, dh],
                    color: [1.0, 1.0, 1.0, effective_opacity],
                    clip,
                    uv_rect,
                    flags: [if tile { 1.0 } else { 0.0 }, 1.0, 1.0, 0.0],
                };
                push_quad(
                    &mut builder.pending,
                    &mut builder.commands,
                    &mut builder.buffer_bytes,
                    &mut builder.vertex_data,
                    &key,
                    &bind_group,
                    quad,
                );
            }
            NodeKind::Video {
                key,
                frame,
                sequence,
                fit,
            } => {
                let Some(frame) = frame else {
                    return Ok(());
                };
                let Some((bind_key, bind_group, vid_w, vid_h)) =
                    self.ensure_video_texture(key, frame, *sequence)
                else {
                    return Ok(());
                };
                let Some((dx, dy, dw, dh, uv_rect, tile)) =
                    compute_image_quad(r.size, (vid_w as f32, vid_h as f32), *fit)
                else {
                    return Ok(());
                };
                let quad = QuadInstance {
                    matrix: r.transform.linear(),
                    translation: world_point([dx, dy]),
                    size: [dw, dh],
                    color: [1.0, 1.0, 1.0, effective_opacity],
                    clip,
                    uv_rect,
                    flags: [if tile { 1.0 } else { 0.0 }, 1.0, 1.0, 0.0],
                };
                push_quad(
                    &mut builder.pending,
                    &mut builder.commands,
                    &mut builder.buffer_bytes,
                    &mut builder.vertex_data,
                    &bind_key,
                    &bind_group,
                    quad,
                );
            }
            NodeKind::Shape { paths } => {
                let mut vertices: Vec<ShapeVertexGpu> = Vec::new();
                for path in paths {
                    let local = tessellate(path, effective_opacity);
                    for TriVertex { position, color } in local {
                        let world = world_point(position);
                        vertices.push(ShapeVertexGpu {
                            position: world,
                            color,
                            clip,
                        });
                    }
                }
                if vertices.is_empty() {
                    return Ok(());
                }
                match &mut builder.pending {
                    Pending::Shapes(existing) => existing.extend(vertices),
                    _ => {
                        flush_pending(
                            &mut builder.pending,
                            &mut builder.commands,
                            &mut builder.buffer_bytes,
                            &mut builder.vertex_data,
                        );
                        builder.pending = Pending::Shapes(vertices);
                    }
                }
            }
            NodeKind::Shader { wgsl, uniforms } => {
                let resolved_wgsl = if let Some(path) = parse_shader_file_ref(wgsl) {
                    match self
                        .shader_registry
                        .resolve_file(std::path::Path::new(path))
                    {
                        Ok(source) => source,
                        Err(err) => {
                            self.diagnostics
                                .push(format!("user shader file {path}: {err}"));
                            return Ok(());
                        }
                    }
                } else {
                    wgsl.clone()
                };
                let Some(pipeline) = self.ensure_user_pipeline(&resolved_wgsl) else {
                    return Ok(());
                };
                flush_pending(
                    &mut builder.pending,
                    &mut builder.commands,
                    &mut builder.buffer_bytes,
                    &mut builder.vertex_data,
                );
                let mut params = [[0.0f32; 4]; MAX_USER_UNIFORM_VECTORS];
                let max = MAX_USER_UNIFORMS.min(uniforms.len());
                for (i, value) in uniforms[..max].iter().enumerate() {
                    params[i / 4][i % 4] = *value;
                }
                let translation = [r.transform.tx - origin[0], r.transform.ty - origin[1]];
                let u = UserUniforms {
                    transform: r.transform.linear(),
                    translation_size: [translation[0], translation[1], r.size[0], r.size[1]],
                    viewport_opacity: [width as f32, height as f32, effective_opacity, 0.0],
                    clip,
                    params,
                };
                let mut textures: Vec<(wgpu::TextureView, wgpu::Sampler)> = Vec::new();
                for binding in r.shader_textures.iter().take(MAX_USER_TEXTURES) {
                    match &binding.source {
                        ShaderTextureSource::Capture(capture) => {
                            if let Some(&layer) = self.frame_captures.get(&capture.key) {
                                let view = self.layer_view(layer)?;
                                textures.push((view, self.base.sampler.clone()));
                            } else {
                                textures.push((
                                    self.base.user_default_view.clone(),
                                    self.base.user_default_sampler.clone(),
                                ));
                            }
                        }
                        ShaderTextureSource::Image(source) => {
                            if let Some((key, _, _, _)) = self.ensure_image_texture(source) {
                                if let Some(tex) = self.textures.get(&key) {
                                    textures.push((tex.view.clone(), self.base.sampler.clone()));
                                } else {
                                    textures.push((
                                        self.base.user_default_view.clone(),
                                        self.base.user_default_sampler.clone(),
                                    ));
                                }
                            } else {
                                textures.push((
                                    self.base.user_default_view.clone(),
                                    self.base.user_default_sampler.clone(),
                                ));
                            }
                        }
                    }
                }
                builder.buffer_bytes += std::mem::size_of::<UserUniforms>() as u64;
                let bind_group = self.user_uniform_bind_group(bytemuck::bytes_of(&u), &textures);
                builder.commands.push(Command::User {
                    pipeline,
                    bind_group,
                });
            }
        }
        Ok(())
    }

    fn ensure_image_texture(
        &mut self,
        source: &ImageSource,
    ) -> Option<(String, wgpu::BindGroup, u32, u32)> {
        let key = source.cache_key();
        let frame = self.frame_counter;
        if let Some(tex) = self.textures.get_mut(&key) {
            tex.last_used_frame = frame;
            self.texture_cache_hits += 1;
            return Some((key, tex.bind_group.clone(), tex.width, tex.height));
        }
        self.texture_cache_misses += 1;
        let data = match self.images.load_source(source) {
            Ok((data, _)) => data,
            Err(e) => {
                self.diagnostics.push(format!("image {}: {e}", key));
                return None;
            }
        };
        if let Err(err) = data.validate() {
            self.diagnostics.push(format!("image {}: {err}", key));
            return None;
        }
        let mut tex = self.create_image_texture(&key, &data, true);
        tex.last_used_frame = frame;
        tex.generation = self.next_texture_generation;
        self.next_texture_generation = self.next_texture_generation.wrapping_add(1);
        let bg = tex.bind_group.clone();
        let (width, height) = (tex.width, tex.height);
        self.textures.insert(key.clone(), tex);
        self.evict_textures_to_budget(Some(&key));
        Some((key, bg, width, height))
    }

    fn ensure_video_texture(
        &mut self,
        key: &str,
        frame: &ImageData,
        sequence: u64,
    ) -> Option<(String, wgpu::BindGroup, u32, u32)> {
        if let Err(err) = frame.validate() {
            self.diagnostics.push(format!("video {key}: {err}"));
            return None;
        }
        let width = frame.width.max(1);
        let height = frame.height.max(1);
        let current = self.frame_counter;
        if let Some(existing) = self.videos.get_mut(key) {
            if existing.gpu.width == width
                && existing.gpu.height == height
                && existing.sequence == sequence
            {
                existing.last_used_frame = current;
                existing.gpu.last_used_frame = current;
                self.texture_cache_hits += 1;
                return Some((
                    format!("video:{key}"),
                    existing.gpu.bind_group.clone(),
                    width,
                    height,
                ));
            }
            if existing.gpu.width == width && existing.gpu.height == height {
                let hash = hash_rgba_frame(width, height, &frame.rgba);
                if existing.frame_hash == hash {
                    // The compositor delivered a new sequence id for identical
                    // pixels: keep the existing texture binding and skip the
                    // full-frame upload.
                    existing.sequence = sequence;
                    existing.last_used_frame = current;
                    existing.gpu.last_used_frame = current;
                    self.video_frames_skipped += 1;
                    self.texture_cache_hits += 1;
                    return Some((
                        format!("video:{key}"),
                        existing.gpu.bind_group.clone(),
                        width,
                        height,
                    ));
                }
                if frame.width > 0 && frame.height > 0 {
                    // Reuse the existing texture and upload directly into it;
                    // no intermediate full-frame staging copy or reallocation.
                    self.queue.write_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &existing.gpu.texture,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        &frame.rgba,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(width * 4),
                            rows_per_image: Some(height),
                        },
                        wgpu::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: 1,
                        },
                    );
                }
                existing.sequence = sequence;
                existing.frame_hash = hash;
                existing.last_used_frame = current;
                existing.gpu.last_used_frame = current;
                self.video_frames_uploaded += 1;
                return Some((
                    format!("video:{key}"),
                    existing.gpu.bind_group.clone(),
                    width,
                    height,
                ));
            }
        }
        let frame_hash = hash_rgba_frame(width, height, &frame.rgba);
        let mut gpu = self.create_image_texture(&format!("video:{key}"), frame, false);
        gpu.last_used_frame = current;
        gpu.generation = self.next_texture_generation;
        self.next_texture_generation = self.next_texture_generation.wrapping_add(1);
        let bg = gpu.bind_group.clone();
        let (w, h) = (gpu.width, gpu.height);
        if self
            .videos
            .insert(
                key.to_string(),
                VideoTexture {
                    gpu,
                    sequence,
                    last_used_frame: current,
                    frame_hash,
                },
            )
            .is_some()
        {
            self.video_textures_released += 1;
        }
        self.evict_videos_to_limit(Some(key));
        self.video_frames_uploaded += 1;
        Some((format!("video:{key}"), bg, w, h))
    }

    fn create_image_texture(&self, key: &str, data: &ImageData, mipmapped: bool) -> GpuTexture {
        let width = data.width.max(1);
        let height = data.height.max(1);
        let mut mips = if mipmapped && data.width > 0 && data.height > 0 {
            generate_mip_chain(data)
        } else {
            Vec::new()
        };
        if self.texture_max_bytes > 0 {
            let base_bytes = width as u64 * height as u64 * 4;
            let mip_bytes: u64 = mips
                .iter()
                .map(|mip| mip.width as u64 * mip.height as u64 * 4)
                .sum();
            if base_bytes + mip_bytes > self.texture_max_bytes {
                mips.clear();
            }
        }
        let mip_level_count = (mips.len() + 1) as u32;
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("kani-render image texture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut bytes = 0u64;
        if data.width > 0 && data.height > 0 {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &data.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            bytes += width as u64 * height as u64 * 4;
        }
        for (index, mip) in mips.iter().enumerate() {
            let level = index as u32 + 1;
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &mip.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(mip.width * 4),
                    rows_per_image: Some(mip.height),
                },
                wgpu::Extent3d {
                    width: mip.width,
                    height: mip.height,
                    depth_or_array_layers: 1,
                },
            );
            bytes += mip.width as u64 * mip.height as u64 * 4;
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = create_texture_bind_group(
            &self.device,
            &self.base.texture_layout,
            &self.base.sampler,
            &view,
            key,
        );
        GpuTexture {
            texture,
            view,
            bind_group,
            width,
            height,
            bytes,
            last_used_frame: 0,
            generation: 0,
        }
    }

    fn ensure_user_pipeline(&mut self, wgsl: &str) -> Option<wgpu::RenderPipeline> {
        let mut hasher = DefaultHasher::new();
        wgsl.hash(&mut hasher);
        self.format.hash(&mut hasher);
        let key = hasher.finish();
        if let Some(cached) = self.user_pipelines.get_mut(&key) {
            self.user_pipeline_tick = self.user_pipeline_tick.wrapping_add(1);
            cached.last_used_tick = self.user_pipeline_tick;
            let pipeline = cached.pipeline.clone();
            if let Some(pos) = self.user_pipeline_order.iter().position(|k| *k == key) {
                if let Some(k) = self.user_pipeline_order.remove(pos) {
                    self.user_pipeline_order.push_back(k);
                }
            }
            return Some(pipeline);
        }
        if let Err(err) = validate_user_shader(wgsl) {
            self.diagnostics.push(format!("user shader: {err}"));
            return None;
        }
        let module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("kani-render user shader"),
                source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(wgsl)),
            });
        self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("kani-render user pipeline"),
                layout: Some(&self.base.user_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: self.format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });
        if let Some(err) = pollster::block_on(self.device.pop_error_scope()) {
            self.diagnostics
                .push(format!("user shader pipeline validation: {err}"));
            return None;
        }
        while self.user_pipelines.len() >= self.user_pipeline_cache_max.max(1) {
            let Some(old) = self.user_pipeline_order.pop_front() else {
                break;
            };
            if self.user_pipelines.remove(&old).is_some() {
                self.user_pipeline_evictions += 1;
            }
        }
        self.user_pipeline_tick = self.user_pipeline_tick.wrapping_add(1);
        let tick = self.user_pipeline_tick;
        self.user_pipelines.insert(
            key,
            CachedUserPipeline {
                pipeline: pipeline.clone(),
                last_used_tick: tick,
            },
        );
        self.user_pipeline_order.push_back(key);
        Some(pipeline)
    }

    fn read_texture_rgba(
        &mut self,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, RenderError> {
        let unpadded = width * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = unpadded.div_ceil(align) * align;
        let buffer_size = padded as u64 * height as u64;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kani-render readback buffer"),
            size: buffer_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("kani-render readback encoder"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));
        let (tx, rx) = mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            let _ = tx.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| RenderError::Readback(format!("poll: {e}")))?;
        match rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(RenderError::Readback(format!("map_async: {e}"))),
            Err(_) => return Err(RenderError::Readback("map callback dropped".into())),
        }
        let mapped = buffer.get_mapped_range(..);
        let mut out = Vec::with_capacity((unpadded * height) as usize);
        for row in 0..height {
            let start = (row * padded) as usize;
            out.extend_from_slice(&mapped[start..start + unpadded as usize]);
        }
        drop(mapped);
        buffer.unmap();
        Ok(out)
    }
}

fn collect_capture_jobs(resolved: &[ResolvedNode<'_>]) -> Vec<(String, CaptureDef)> {
    let mut out = Vec::new();
    for node in resolved {
        if let Some(capture) = node.capture {
            out.push((capture.key.clone(), capture.clone()));
        }
        for binding in node.shader_textures {
            if let ShaderTextureSource::Capture(capture) = &binding.source {
                out.push((capture.key.clone(), (**capture).clone()));
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn compute_effect_region(
    resolved: &[ResolvedNode<'_>],
    index: usize,
    end: usize,
    effect: &Effect,
    params: &EffectParams,
    target_width: u32,
    target_height: u32,
    origin: [f32; 2],
) -> RectF {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for node in &resolved[index..end] {
        let bounds = node.world_bounds();
        if bounds.width <= 0.0 && bounds.height <= 0.0 {
            continue;
        }
        min_x = min_x.min(bounds.x);
        min_y = min_y.min(bounds.y);
        max_x = max_x.max(bounds.right());
        max_y = max_y.max(bounds.bottom());
    }
    if !min_x.is_finite() || !min_y.is_finite() {
        let bounds = resolved[index].world_bounds();
        min_x = bounds.x;
        min_y = bounds.y;
        max_x = bounds.right();
        max_y = bounds.bottom();
    }
    if let Some(rect) = params.padding_rect {
        let p = resolved[index]
            .transform
            .transform_rect(rect[0], rect[1], rect[2], rect[3]);
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.right());
        max_y = max_y.max(p.bottom());
    }
    if params.auto_padding {
        let blur_radius = match params.blur_mode {
            BlurMode::Masked => params.mask_blur_radius.max(effect.blur_radius_px()),
            BlurMode::Zoom => effect.blur_radius_px().max(params.zoom_length.max(0.0)),
            _ => effect.blur_radius_px(),
        };
        let pad = if blur_radius > 0.0 {
            (blur_radius * 1.25).ceil() + 1.0
        } else {
            0.0
        };
        min_x -= pad;
        min_y -= pad;
        max_x += pad;
        max_y += pad;
        if effect.shadow_enabled {
            let srad = effect.shadow_blur_radius_px();
            let spad = if srad > 0.0 {
                (srad * 1.25).ceil() + 1.0
            } else {
                0.0
            };
            let dx = effect.shadow_offset[0];
            let dy = effect.shadow_offset[1];
            let left = (-dx + spad).max(0.0);
            let right = (dx + spad).max(0.0);
            let top = (-dy + spad).max(0.0);
            let bottom = (dy + spad).max(0.0);
            min_x -= left;
            max_x += right;
            min_y -= top;
            max_y += bottom;
        }
        if params.displacement.abs() > 1e-4 {
            let d = params.displacement.abs() * 0.5 * (max_x - min_x).min(max_y - min_y);
            min_x -= d;
            min_y -= d;
            max_x += d;
            max_y += d;
        }
    }
    let target = RectF {
        x: origin[0],
        y: origin[1],
        width: target_width as f32,
        height: target_height as f32,
    };
    let mut region = RectF {
        x: min_x.floor(),
        y: min_y.floor(),
        width: (max_x.ceil() - min_x.floor()).max(1.0),
        height: (max_y.ceil() - min_y.floor()).max(1.0),
    };
    // Clamp to the parent render target; if the effect is entirely outside
    // keep a 1x1 degenerate region clamped so pass targets stay valid.
    let cx0 = region.x.max(target.x);
    let cy0 = region.y.max(target.y);
    let cx1 = region.right().min(target.right());
    let cy1 = region.bottom().min(target.bottom());
    region = RectF {
        x: cx0,
        y: cy0,
        width: (cx1 - cx0).max(0.0),
        height: (cy1 - cy0).max(0.0),
    };
    if region.width < 1.0 || region.height < 1.0 {
        let base = resolved[index].world_bounds();
        let x = base
            .x
            .max(target.x)
            .min((target.right() - 1.0).max(target.x))
            .floor();
        let y = base
            .y
            .max(target.y)
            .min((target.bottom() - 1.0).max(target.y))
            .floor();
        return RectF {
            x,
            y,
            width: 1.0,
            height: 1.0,
        };
    }
    region
}

fn encode_clip_offset(r: &ResolvedNode<'_>, origin: [f32; 2]) -> [f32; 4] {
    let mut clip = encode_clip(r);
    clip[0] -= origin[0];
    clip[1] -= origin[1];
    clip
}

fn compute_subtree_ends(resolved: &[ResolvedNode<'_>]) -> Vec<usize> {
    let mut subtree_end = vec![resolved.len(); resolved.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (index, node) in resolved.iter().enumerate() {
        while let Some(&top) = stack.last() {
            if resolved[top].depth >= node.depth {
                subtree_end[top] = index;
                stack.pop();
            } else {
                break;
            }
        }
        stack.push(index);
    }
    subtree_end
}

fn create_surface<T>(
    instance: &wgpu::Instance,
    target: Arc<T>,
) -> Result<wgpu::Surface<'static>, RenderError>
where
    T: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
{
    instance
        .create_surface(WindowHolder(target))
        .map_err(|e| RenderError::Surface(format!("create_surface: {e}")))
}

fn request_adapter(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'static>>,
) -> Result<wgpu::Adapter, RenderError> {
    let primary = wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        force_fallback_adapter: false,
        compatible_surface: surface,
    };
    match pollster::block_on(instance.request_adapter(&primary)) {
        Ok(adapter) => Ok(adapter),
        Err(first) => {
            let fallback = wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                force_fallback_adapter: true,
                compatible_surface: surface,
            };
            pollster::block_on(instance.request_adapter(&fallback))
                .map_err(|_| RenderError::NoAdapter(first.to_string()))
        }
    }
}

fn request_device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue), RenderError> {
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("kani-render device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::default(),
        ..Default::default()
    }))
    .map_err(|e| RenderError::Device(e.to_string()))
}

fn choose_surface_format(formats: &[wgpu::TextureFormat]) -> wgpu::TextureFormat {
    use wgpu::TextureFormat::*;
    for pref in [Rgba8Unorm, Bgra8Unorm, Rgba8UnormSrgb, Bgra8UnormSrgb] {
        if formats.contains(&pref) {
            return pref;
        }
    }
    formats.first().copied().unwrap_or(Rgba8Unorm)
}

fn create_offscreen_target(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
) -> OffscreenTarget {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("kani-render offscreen target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    OffscreenTarget {
        width,
        height,
        texture,
        view,
    }
}

fn create_layer_texture(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
) -> LayerTexture {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("kani-render offscreen layer"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    LayerTexture {
        width,
        height,
        format,
        texture,
        view,
    }
}

fn create_glyph_atlas_texture(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("kani-render glyph atlas"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// Largest square power-of-two-ish atlas side that fits `max_bytes`, capped
/// by the requested side. Keeps at least 16x16.
fn atlas_side_for_budget(requested: u32, max_bytes: usize) -> u32 {
    let mut side = requested.max(16);
    while side > 16 && (side as usize) * (side as usize) * 4 > max_bytes {
        side = (side / 2).max(16);
    }
    side
}

fn create_texture_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    view: &wgpu::TextureView,
    label: &str,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn encode_clip(r: &ResolvedNode<'_>) -> [f32; 4] {
    match r.clip {
        Some(c) => [c.x, c.y, c.width, c.height],
        None => [-1.0e7, -1.0e7, 2.0e7, 2.0e7],
    }
}

fn build_rect_instance(
    r: &ResolvedNode<'_>,
    color: Color,
    radius: f32,
    border: Option<&crate::scene::Border>,
    gradient: Option<&Gradient>,
    clip: [f32; 4],
    opacity: f32,
) -> RectInstance {
    let opacity = opacity.clamp(0.0, 1.0);
    let mut aux = [radius.max(0.0), 0.0, 0.0, 0.0];
    let mut border_color = [0.0f32; 4];
    if let Some(b) = border {
        aux[1] = b.width.max(0.0);
        border_color = b.color.with_alpha(opacity).to_array();
    }
    let mut grad0 = [0.0f32; 4];
    let mut grad1 = [0.0f32; 4];
    let mut stops = [[0.0f32; 4]; 4];
    let mut stop_pos = [0.0f32; 4];
    if let Some(g) = gradient {
        match g {
            Gradient::Linear { start, end, .. } => {
                aux[2] = 1.0;
                grad0 = [start[0], start[1], end[0], end[1]];
            }
            Gradient::Radial { center, radius, .. } => {
                aux[2] = 2.0;
                grad1 = [center[0], center[1], radius.max(0.0), 0.0];
            } // Focal/elliptical radials take the ellipse branch below only in
              // the CPU SVG rasterizer; the GPU shader stays circular (legacy
              // fields above still apply via the same arm).
        }
        let resampled = g.resample(4);
        for (i, stop) in resampled.iter().enumerate().take(4) {
            stops[i] = stop.color.with_alpha(opacity).to_array();
            stop_pos[i] = stop.offset;
        }
        // Ensure monotonic stop positions for the shader.
        stop_pos[0] = 0.0;
        stop_pos[1] = 1.0 / 3.0;
        stop_pos[2] = 2.0 / 3.0;
        stop_pos[3] = 1.0;
    }
    RectInstance {
        matrix: r.transform.linear(),
        translation: [r.transform.tx, r.transform.ty],
        size: [r.size[0].max(0.0), r.size[1].max(0.0)],
        color: color.with_alpha(opacity).to_array(),
        clip,
        aux,
        grad0,
        grad1,
        stops,
        stop_pos,
        border_color,
    }
}

/// Cheap non-cryptographic content hash used to skip redundant video frame
/// uploads when a new sequence carries identical RGBA pixels.
fn hash_rgba_frame(width: u32, height: u32, rgba: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    width.hash(&mut hasher);
    height.hash(&mut hasher);
    // Process in chunks to avoid per-byte virtual call overhead while staying
    // allocation-free.
    for chunk in rgba.chunks(8) {
        let mut word = [0u8; 8];
        word[..chunk.len()].copy_from_slice(chunk);
        u64::from_ne_bytes(word).hash(&mut hasher);
    }
    hasher.finish()
}

/// Computes destination rectangle and UV rectangle for an image fit.
/// Returns `(dx, dy, dw, dh, uv_rect, tile)` in node-local pixels.
fn compute_image_quad(
    node_size: [f32; 2],
    image_size: (f32, f32),
    fit: ImageFit,
) -> Option<(f32, f32, f32, f32, [f32; 4], bool)> {
    let (nw, nh) = (node_size[0], node_size[1]);
    let (iw, ih) = image_size;
    if nw <= 0.0 || nh <= 0.0 || iw <= 0.0 || ih <= 0.0 {
        return None;
    }
    Some(match fit {
        ImageFit::Fill => (0.0, 0.0, nw, nh, [0.0, 0.0, 1.0, 1.0], false),
        ImageFit::Contain => {
            let s = (nw / iw).min(nh / ih);
            let (dw, dh) = (iw * s, ih * s);
            (
                (nw - dw) * 0.5,
                (nh - dh) * 0.5,
                dw,
                dh,
                [0.0, 0.0, 1.0, 1.0],
                false,
            )
        }
        ImageFit::Cover => {
            let s = (nw / iw).max(nh / ih);
            let frac_x = (nw / (iw * s)).clamp(0.0, 1.0);
            let frac_y = (nh / (ih * s)).clamp(0.0, 1.0);
            let u0 = (1.0 - frac_x) * 0.5;
            let v0 = (1.0 - frac_y) * 0.5;
            (0.0, 0.0, nw, nh, [u0, v0, 1.0 - u0, 1.0 - v0], false)
        }
        ImageFit::None => (0.0, 0.0, iw, ih, [0.0, 0.0, 1.0, 1.0], false),
        ImageFit::ScaleDown => {
            let s = (nw / iw).min(nh / ih).min(1.0);
            let (dw, dh) = (iw * s, ih * s);
            (
                (nw - dw) * 0.5,
                (nh - dh) * 0.5,
                dw,
                dh,
                [0.0, 0.0, 1.0, 1.0],
                false,
            )
        }
        ImageFit::Tile => (0.0, 0.0, nw, nh, [0.0, 0.0, nw / iw, nh / ih], true),
    })
}

fn align4(arena: &mut Vec<u8>) {
    while arena.len() % 4 != 0 {
        arena.push(0);
    }
}

fn flush_pending(
    pending: &mut Pending,
    commands: &mut Vec<Command>,
    buffer_bytes: &mut u64,
    arena: &mut Vec<u8>,
) {
    match std::mem::replace(pending, Pending::None) {
        Pending::None => {}
        Pending::Rects(instances) => {
            if instances.is_empty() {
                return;
            }
            let bytes: &[u8] = bytemuck::cast_slice(&instances);
            align4(arena);
            let offset = arena.len() as u64;
            arena.extend_from_slice(bytes);
            *buffer_bytes += bytes.len() as u64;
            commands.push(Command::Rects {
                offset,
                size: bytes.len() as u64,
                count: instances.len() as u32,
            });
        }
        Pending::Shapes(vertices) => {
            if vertices.is_empty() {
                return;
            }
            let bytes: &[u8] = bytemuck::cast_slice(&vertices);
            align4(arena);
            let offset = arena.len() as u64;
            arena.extend_from_slice(bytes);
            *buffer_bytes += bytes.len() as u64;
            commands.push(Command::Shapes {
                offset,
                size: bytes.len() as u64,
                count: vertices.len() as u32,
            });
        }
        Pending::Quads {
            key: _,
            bind_group,
            instances,
        } => {
            if instances.is_empty() {
                return;
            }
            let bytes: &[u8] = bytemuck::cast_slice(&instances);
            align4(arena);
            let offset = arena.len() as u64;
            arena.extend_from_slice(bytes);
            *buffer_bytes += bytes.len() as u64;
            commands.push(Command::Textured {
                offset,
                size: bytes.len() as u64,
                count: instances.len() as u32,
                bind_group,
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_quad(
    pending: &mut Pending,
    commands: &mut Vec<Command>,
    buffer_bytes: &mut u64,
    arena: &mut Vec<u8>,
    key: &str,
    bind_group: &wgpu::BindGroup,
    quad: QuadInstance,
) {
    match pending {
        Pending::Quads {
            key: current,
            instances,
            ..
        } if current == key => {
            instances.push(quad);
        }
        _ => {
            flush_pending(pending, commands, buffer_bytes, arena);
            *pending = Pending::Quads {
                key: key.to_string(),
                bind_group: bind_group.clone(),
                instances: vec![quad],
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Border, ClipRect, NodeKind, Transform};
    use crate::shader::USER_SHADER_TEMPLATE;
    use crate::text::{GlyphBitmap, TextStyle};
    use std::sync::Mutex;
    use std::sync::MutexGuard;

    // Software GPU backends (llvmpipe) can deadlock when several devices are
    // created concurrently, so GPU tests run one at a time.
    static GPU_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn headless(width: u32, height: u32) -> Option<(MutexGuard<'static, ()>, Renderer)> {
        let guard = GPU_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match Renderer::new_headless(width, height) {
            Ok(r) => Some((guard, r)),
            Err(e) => {
                eprintln!("kani-render: skipping GPU test (no adapter/display): {e}");
                None
            }
        }
    }

    fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * width + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    }

    fn approx(a: u8, b: u8, tol: u8) -> bool {
        a.abs_diff(b) <= tol
    }

    struct DummySurface;
    impl HasWindowHandle for DummySurface {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            Err(HandleError::Unavailable)
        }
    }
    impl HasDisplayHandle for DummySurface {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Err(HandleError::Unavailable)
        }
    }

    #[test]
    fn surface_api_rejects_invalid_handle_gracefully() {
        let result = Renderer::new_surface(Arc::new(DummySurface), 64, 64);
        match result {
            Err(RenderError::Surface(_)) | Err(RenderError::NoAdapter(_)) => {}
            Err(other) => panic!("unexpected error: {other}"),
            Ok(_) => panic!("dummy handle must not create a surface"),
        }
        match GpuShared::new_for_surface(Arc::new(DummySurface)) {
            Err(RenderError::Surface(_)) | Err(RenderError::NoAdapter(_)) => {}
            Err(other) => panic!("unexpected shared probe error: {other}"),
            Ok(_) => panic!("dummy handle must not create a shared GPU state"),
        }
        if let Ok(shared) = GpuShared::new() {
            let result = Renderer::new_surface_with_shared(&shared, Arc::new(DummySurface), 64, 64);
            match result {
                Err(RenderError::Surface(_)) => {}
                Err(other) => panic!("unexpected error: {other}"),
                Ok(_) => panic!("dummy handle must not create a shared surface"),
            }
        }
    }

    #[test]
    fn shared_gpu_reuses_device_pipelines_and_font_database() {
        let guard = GPU_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let shared = match GpuShared::new() {
            Ok(shared) => shared,
            Err(e) => {
                eprintln!("kani-render: skipping shared GPU test (no adapter/display): {e}");
                return;
            }
        };
        let mut a = Renderer::new_headless_with_shared(&shared, 64, 64).unwrap();
        let mut b = Renderer::new_headless_with_shared(&shared, 64, 64).unwrap();
        assert_eq!(a.gpu_shared().device(), shared.device());
        assert_eq!(b.gpu_shared().device(), shared.device());
        assert_eq!(a.gpu_shared().device(), b.gpu_shared().device());
        assert_eq!(shared.pipeline_set_count(), 1);
        // Both renderers share the font database but own independent counters.
        assert!(shared.fonts().shares_database_with(&a.fonts));
        assert!(shared.fonts().shares_database_with(&b.fonts));
        assert!(a.fonts.shares_database_with(&b.fonts));

        let mut scene_a = Scene::new();
        let red = scene_a.push_node(
            None,
            NodeKind::Rect {
                color: Color::rgb(255, 0, 0),
                radius: 0.0,
                border: None,
                gradient: None,
            },
        );
        scene_a.set_size(red, 32.0, 32.0);
        let mut scene_b = Scene::new();
        let blue = scene_b.push_node(
            None,
            NodeKind::Rect {
                color: Color::rgb(0, 0, 255),
                radius: 0.0,
                border: None,
                gradient: None,
            },
        );
        scene_b.set_translation(blue, 16.0, 16.0);
        scene_b.set_size(blue, 32.0, 32.0);

        let pa = a.render_to_rgba(&scene_a).unwrap();
        let pb = b.render_to_rgba(&scene_b).unwrap();
        let ra = pixel(&pa, 64, 8, 8);
        let ba = pixel(&pb, 64, 24, 24);
        assert!(ra[0] > 240 && ra[2] < 10, "renderer a: {ra:?}");
        assert!(ba[2] > 240 && ba[0] < 10, "renderer b: {ba:?}");
        // Second frames after the first still work with shared pipelines.
        let pa2 = a.render_to_rgba(&scene_a).unwrap();
        let ra2 = pixel(&pa2, 64, 8, 8);
        assert!(
            ra2[0] > 240 && ra2[2] < 10,
            "renderer a second frame: {ra2:?}"
        );
        assert_eq!(shared.pipeline_set_count(), 1);
        assert!(a.render_to_rgba(&scene_a).is_ok());
        assert_eq!(b.stats().nodes, 1);
        drop(guard);
    }

    #[test]
    fn headless_render_rect_and_stats() {
        let Some((_guard, mut renderer)) = headless(64, 64) else {
            return;
        };
        renderer.set_clear_color(Color::TRANSPARENT);
        let mut scene = Scene::new();
        let rect = scene.push_node(
            None,
            NodeKind::Rect {
                color: Color::rgb(255, 0, 0),
                radius: 0.0,
                border: None,
                gradient: None,
            },
        );
        scene.set_translation(rect, 8.0, 8.0);
        scene.set_size(rect, 32.0, 32.0);

        let pixels = renderer.render_to_rgba(&scene).unwrap();
        assert_eq!(pixels.len(), 64 * 64 * 4);
        let center = pixel(&pixels, 64, 20, 20);
        assert!(
            approx(center[0], 255, 2) && center[1] <= 2 && center[2] <= 2 && center[3] >= 253,
            "center pixel {center:?}"
        );
        let corner = pixel(&pixels, 64, 0, 0);
        assert_eq!(corner, [0, 0, 0, 0], "clear color should be transparent");

        let stats = renderer.stats().clone();
        assert_eq!(stats.nodes, 1);
        assert_eq!(stats.visible_nodes, 1);
        assert_eq!(stats.draw_calls, 1);
        assert!(stats.textures >= 2, "atlas + target: {}", stats.textures);
        assert!(stats.texture_bytes > 0);
        assert!(stats.vram_estimate_bytes >= stats.texture_bytes);
        assert!(stats.rss_bytes > 0 || !cfg!(target_os = "linux"));
    }

    #[test]
    fn headless_render_gradient_border_clip_and_z() {
        let Some((_guard, mut renderer)) = headless(64, 64) else {
            return;
        };
        let mut scene = Scene::new();
        let root = scene.push_group(None);
        scene.set_size(root, 64.0, 64.0);
        scene.set_clip(root, Some(ClipRect::new(0.0, 0.0, 32.0, 64.0)));

        // Linear gradient red -> blue.
        let grad = scene.push_node(
            Some(root),
            NodeKind::Rect {
                color: Color::WHITE,
                radius: 0.0,
                border: Some(Border::new(2.0, Color::rgb(0, 255, 0))),
                gradient: Some(Gradient::Linear {
                    start: [0.0, 0.0],
                    end: [32.0, 0.0],
                    stops: vec![
                        crate::color::GradientStop::new(0.0, Color::rgb(255, 0, 0)),
                        crate::color::GradientStop::new(1.0, Color::rgb(0, 0, 255)),
                    ],
                }),
            },
        );
        scene.set_size(grad, 32.0, 32.0);
        // Blue square painted on top with higher z, outside the clip.
        let top = scene.push_node(
            Some(root),
            NodeKind::Rect {
                color: Color::rgb(0, 0, 255),
                radius: 0.0,
                border: None,
                gradient: None,
            },
        );
        scene.set_size(top, 64.0, 64.0);
        scene.set_z(top, 5);

        let pixels = renderer.render_to_rgba(&scene).unwrap();
        // Inside clipped root (x<32): blue top rect wins.
        let inside = pixel(&pixels, 64, 10, 10);
        assert!(
            inside[2] >= 250 && inside[0] <= 5 && inside[3] >= 250,
            "clipped inside should be blue, got {inside:?}"
        );
        // Outside root clip: nothing painted.
        let outside = pixel(&pixels, 64, 48, 10);
        assert_eq!(outside, [0, 0, 0, 0], "outside clip must stay transparent");

        // Now hide the top rect and check gradient + border + radius edges.
        scene.set_visible(top, false);
        let pixels = renderer.render_to_rgba(&scene).unwrap();
        let left_border = pixel(&pixels, 64, 1, 16);
        assert!(
            left_border[1] >= 250 && left_border[3] >= 250,
            "border should be green, got {left_border:?}"
        );
        let mid = pixel(&pixels, 64, 15, 16);
        assert!(
            mid[0] > 80 && mid[2] > 80 && mid[0] < 200 && mid[2] < 200,
            "gradient midpoint should blend red/blue, got {mid:?}"
        );

        // Radial gradient: white center, black edge.
        scene.clear();
        let radial = scene.push_node(
            None,
            NodeKind::Rect {
                color: Color::WHITE,
                radius: 0.0,
                border: None,
                gradient: Some(Gradient::radial(
                    [32.0, 32.0],
                    32.0,
                    vec![
                        crate::color::GradientStop::new(0.0, Color::WHITE),
                        crate::color::GradientStop::new(1.0, Color::BLACK),
                    ],
                )),
            },
        );
        scene.set_size(radial, 64.0, 64.0);
        let pixels = renderer.render_to_rgba(&scene).unwrap();
        let center = pixel(&pixels, 64, 32, 32);
        let edge = pixel(&pixels, 64, 2, 2);
        assert!(
            center[0] > 200 && center[3] >= 250,
            "radial center should be bright, got {center:?}"
        );
        assert!(
            edge[0] < center[0] && edge[3] >= 250,
            "radial edge should be darker than center, got {edge:?} vs {center:?}"
        );
    }

    #[test]
    fn headless_render_text_image_and_bad_image_diagnostics() {
        let Some((_guard, mut renderer)) = headless(128, 64) else {
            return;
        };
        let mut scene = Scene::new();
        let text = scene.push_node(
            None,
            NodeKind::Text {
                text: "Kani".to_string(),
                style: TextStyle::new(24.0),
                color: Color::WHITE,
            },
        );
        scene.set_translation(text, 4.0, 4.0);

        let image_bytes = {
            use image::{ImageFormat, RgbaImage};
            let img = RgbaImage::from_pixel(2, 2, image::Rgba([255, 255, 0, 255]));
            let mut out = Vec::new();
            img.write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png)
                .unwrap();
            out
        };
        let img_node = scene.push_node(
            None,
            NodeKind::Image {
                source: ImageSource::from_bytes("test-yellow", image_bytes),
                fit: ImageFit::Fill,
            },
        );
        scene.set_translation(img_node, 90.0, 10.0);
        scene.set_size(img_node, 24.0, 24.0);

        let bad = scene.push_node(
            None,
            NodeKind::Image {
                source: ImageSource::from_bytes("broken", b"not-an-image".to_vec()),
                fit: ImageFit::Fill,
            },
        );
        scene.set_size(bad, 10.0, 10.0);

        let pixels = renderer.render_to_rgba(&scene).unwrap();
        // Yellow image pixel.
        let img_px = pixel(&pixels, 128, 100, 20);
        assert!(
            img_px[0] >= 250 && img_px[1] >= 250 && img_px[2] <= 5,
            "image pixel {img_px:?}"
        );
        // Some glyph coverage should exist in the top-left region.
        let mut text_pixels = 0u32;
        for y in 0..40 {
            for x in 0..80 {
                if pixel(&pixels, 128, x, y)[3] > 32 {
                    text_pixels += 1;
                }
            }
        }
        if renderer.fonts_mut().is_empty() {
            eprintln!("kani-render: no system fonts, skipping text pixel assertion");
        } else {
            assert!(text_pixels > 20, "expected text pixels, got {text_pixels}");
        }
        assert!(
            renderer.diagnostics().iter().any(|d| d.contains("broken")),
            "expected broken image diagnostic, got {:?}",
            renderer.diagnostics()
        );
        let stats = renderer.stats().clone();
        // Rects/glyph batches and image draws; at least 2 draw calls.
        assert!(stats.draw_calls >= 2, "draw calls {}", stats.draw_calls);
        assert!(stats.texture_cache_misses >= 1);
        // Second render should hit both glyph and image caches.
        let _ = renderer.render_to_rgba(&scene).unwrap();
        let stats2 = renderer.stats().clone();
        assert!(stats2.glyph_cache_hits > 0 || renderer.fonts_mut().is_empty());
        assert!(stats2.texture_cache_hits >= 1);
    }

    #[test]
    fn headless_render_user_shader_and_invalid_shader() {
        let Some((_guard, mut renderer)) = headless(64, 64) else {
            return;
        };
        let mut scene = Scene::new();
        let shader = scene.push_node(
            None,
            NodeKind::Shader {
                wgsl: USER_SHADER_TEMPLATE.to_string(),
                uniforms: vec![1.0, 0.0, 0.0, 1.0],
            },
        );
        scene.set_size(shader, 64.0, 64.0);
        let bad = scene.push_node(
            None,
            NodeKind::Shader {
                wgsl: "this is not wgsl".to_string(),
                uniforms: vec![],
            },
        );
        scene.set_size(bad, 10.0, 10.0);
        let pixels = renderer.render_to_rgba(&scene).unwrap();
        assert!(
            renderer
                .diagnostics()
                .iter()
                .any(|d| d.contains("user shader")),
            "diagnostics: {:?}",
            renderer.diagnostics()
        );
        let lit = pixel(&pixels, 64, 32, 32);
        assert!(lit[3] > 100 || lit[0] > 100, "user shader produced {lit:?}");
        assert_eq!(renderer.stats().draw_calls, 1);
    }

    #[test]
    fn headless_render_shape_fill_stroke_and_gradient() {
        let Some((_guard, mut renderer)) = headless(96, 96) else {
            return;
        };
        let mut scene = Scene::new();
        let shape = scene.push_node(
            None,
            NodeKind::Shape {
                paths: vec![
                    crate::shape::ShapePath::new([8.0, 8.0])
                        .line_to([80.0, 8.0])
                        .line_to([8.0, 80.0])
                        .close()
                        .fill_gradient(Gradient::Linear {
                            start: [8.0, 8.0],
                            end: [80.0, 8.0],
                            stops: vec![
                                crate::color::GradientStop::new(0.0, Color::rgb(255, 0, 0)),
                                crate::color::GradientStop::new(1.0, Color::rgb(0, 0, 255)),
                            ],
                        }),
                ],
            },
        );
        scene.set_size(shape, 96.0, 96.0);
        let stroke = scene.push_node(
            None,
            NodeKind::Shape {
                paths: vec![
                    crate::shape::ShapePath::new([10.0, 90.0])
                        .line_to([90.0, 90.0])
                        .stroke(crate::shape::Stroke::new(6.0, Color::rgb(0, 255, 0))),
                ],
            },
        );
        scene.set_size(stroke, 96.0, 96.0);
        let pixels = renderer.render_to_rgba(&scene).unwrap();
        let empty = pixel(&pixels, 96, 90, 10);
        assert_eq!(
            empty,
            [0, 0, 0, 0],
            "outside triangle should be transparent"
        );
        let left = pixel(&pixels, 96, 20, 20);
        assert!(
            left[0] > 100 && left[0] > left[2] && left[3] >= 200,
            "left side should be red-ish: {left:?}"
        );
        let right = pixel(&pixels, 96, 45, 20);
        assert!(
            right[2] > 100 && right[2] > right[0] && right[3] >= 200,
            "right side should be blue-ish: {right:?}"
        );
        let line = pixel(&pixels, 96, 50, 90);
        assert!(
            line[1] > 200 && line[3] >= 200,
            "stroke should be green: {line:?}"
        );
        assert!(
            renderer.diagnostics().is_empty(),
            "{:?}",
            renderer.diagnostics()
        );
    }

    #[test]
    fn headless_render_effect_shadow_and_blur() {
        let Some((_guard, mut renderer)) = headless(96, 96) else {
            return;
        };
        let mut scene = Scene::new();
        let rect = scene.push_node(
            None,
            NodeKind::Rect {
                color: Color::rgb(255, 0, 0),
                radius: 0.0,
                border: None,
                gradient: None,
            },
        );
        scene.set_translation(rect, 24.0, 24.0);
        scene.set_size(rect, 24.0, 24.0);
        scene.set_effect(
            rect,
            Some(crate::scene::Effect {
                blur_enabled: false,
                shadow_enabled: true,
                shadow_color: Color::rgb(0, 0, 255),
                shadow_opacity: 0.8,
                shadow_offset: [16.0, 16.0],
                shadow_blur: 0.0,
                ..Default::default()
            }),
        );
        let pixels = renderer.render_to_rgba(&scene).unwrap();
        let body = pixel(&pixels, 96, 36, 36);
        assert!(
            body[0] > 200 && body[2] < 40 && body[3] > 200,
            "effect content should stay red: {body:?}"
        );
        let shadow_px = pixel(&pixels, 96, 56, 56);
        assert!(
            shadow_px[2] > 120 && shadow_px[0] < 60 && shadow_px[3] > 120,
            "offset shadow should be blue: {shadow_px:?}"
        );
        assert!(renderer.stats().layers_acquired >= 2);

        // Blur spreads the content alpha outside the sharp rectangle.
        let blurred = scene.push_node(
            None,
            NodeKind::Rect {
                color: Color::rgb(0, 255, 0),
                radius: 0.0,
                border: None,
                gradient: None,
            },
        );
        scene.set_translation(blurred, 60.0, 8.0);
        scene.set_size(blurred, 16.0, 16.0);
        scene.set_effect(
            blurred,
            Some(crate::scene::Effect {
                blur_enabled: true,
                blur: 0.5,
                blur_max: 8.0,
                ..Default::default()
            }),
        );
        let pixels = renderer.render_to_rgba(&scene).unwrap();
        let core = pixel(&pixels, 96, 68, 16);
        assert!(core[1] > 180 && core[3] > 180, "blur core {core:?}");
        let fringe = pixel(&pixels, 96, 58, 16);
        assert!(
            fringe[1] > 5 && fringe[3] > 5 && fringe[3] < core[3],
            "blur should bleed alpha left of the rect: {fringe:?}"
        );
    }

    #[test]
    fn headless_video_frame_update_and_release() {
        let Some((_guard, mut renderer)) = headless(48, 48) else {
            return;
        };
        let make = |r: u8, g: u8, b: u8| ImageData {
            width: 2,
            height: 2,
            rgba: Arc::from(vec![r, g, b, 255].repeat(4).into_boxed_slice()),
        };
        let mut scene = Scene::new();
        let video = scene.push_node(
            None,
            NodeKind::Video {
                key: "clip".to_string(),
                frame: Some(make(255, 0, 0)),
                sequence: 1,
                fit: ImageFit::Fill,
            },
        );
        scene.set_size(video, 48.0, 48.0);
        let pixels = renderer.render_to_rgba(&scene).unwrap();
        let px = pixel(&pixels, 48, 24, 24);
        assert!(px[0] > 240 && px[1] < 10, "first frame red: {px:?}");
        assert_eq!(renderer.stats().video_frames_uploaded, 1);
        assert_eq!(renderer.video_texture_count(), 1);

        // Same sequence must reuse the texture, new sequence uploads in place.
        scene.set_video_frame(video, Some(make(0, 255, 0)), 2);
        let pixels = renderer.render_to_rgba(&scene).unwrap();
        let px = pixel(&pixels, 48, 24, 24);
        assert!(px[1] > 240 && px[0] < 10, "updated frame green: {px:?}");
        assert_eq!(renderer.stats().video_frames_uploaded, 2);
        let _ = renderer.render_to_rgba(&scene).unwrap();
        assert_eq!(renderer.stats().video_frames_uploaded, 2);
        assert!(renderer.release_video_texture("clip"));
        assert!(!renderer.release_video_texture("clip"));
        assert_eq!(renderer.video_texture_count(), 0);
        let _ = renderer.render_to_rgba(&Scene::new()).unwrap();
        assert_eq!(renderer.stats().video_textures_released, 1);
    }

    #[test]
    fn headless_text_alignment_offsets_glyphs() {
        let Some((_guard, mut renderer)) = headless(120, 48) else {
            return;
        };
        if renderer.fonts_mut().is_empty() {
            eprintln!("kani-render: no system fonts, skipping text alignment test");
            return;
        }
        let mut scene = Scene::new();
        let mut style = TextStyle::new(16.0);
        style.horizontal_alignment = HorizontalAlignment::Center;
        style.vertical_alignment = VerticalAlignment::Center;
        let text = scene.push_node(
            None,
            NodeKind::Text {
                text: "X".to_string(),
                style,
                color: Color::WHITE,
            },
        );
        scene.set_size(text, 120.0, 48.0);
        let pixels = renderer.render_to_rgba(&scene).unwrap();
        let mut min_x = 120u32;
        let mut max_x = 0u32;
        for y in 0..48 {
            for x in 0..120 {
                if pixel(&pixels, 120, x, y)[3] > 32 {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                }
            }
        }
        assert!(min_x < max_x, "expected glyph pixels");
        let center = (min_x + max_x) as f32 / 2.0;
        assert!(
            (center - 60.0).abs() < 12.0,
            "centered glyph should sit near x=60, got {min_x}..{max_x}"
        );
    }

    fn png_pixel(color: [u8; 4]) -> Vec<u8> {
        use image::{ImageFormat, RgbaImage};
        let img = RgbaImage::from_pixel(2, 2, image::Rgba(color));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png)
            .unwrap();
        out
    }

    fn file_shader(color: &str) -> String {
        USER_SHADER_TEMPLATE.replace(
            "return vec4<f32>(base.rgb * pulse, base.a * u.viewport_opacity.z);",
            &format!("return vec4<f32>({color} * pulse, base.a * u.viewport_opacity.z);"),
        )
    }

    struct MemLoader;
    impl crate::image::ImageLoader for MemLoader {
        fn load(&self, source: &ImageSource) -> Result<ImageData, crate::image::ImageError> {
            match source {
                ImageSource::Url(url) if url == "mem://blue" => Ok(ImageData {
                    width: 1,
                    height: 1,
                    rgba: Arc::from(vec![0, 0, 255, 255].into_boxed_slice()),
                }),
                ImageSource::Url(url) if url == "mem://invalid" => Ok(ImageData {
                    width: 2,
                    height: 2,
                    rgba: Arc::from(vec![0; 3].into_boxed_slice()),
                }),
                ImageSource::Url(url) => {
                    Err(crate::image::ImageError::new(format!("unknown url {url}")))
                }
                _ => Err(crate::image::ImageError::new("unsupported")),
            }
        }
    }

    #[test]
    fn cache_eviction_hidden_reclaim_and_atlas_rebuild() {
        let Some((_guard, mut renderer)) = headless(64, 64) else {
            return;
        };
        let mut config = renderer.cache_config();
        config.image_budget = CacheBudget {
            max_bytes: 16,
            max_entries: 2,
            max_texture_bytes: 16,
        };
        config.glyph_cache_max_entries = 8;
        config.glyph_cache_max_bytes = 1024;
        config.atlas_size = 128;
        config.atlas_max_bytes = 128 * 128 * 4;
        renderer.configure_caches(config.clone());
        let active = renderer.cache_config();
        assert_eq!(active.atlas_size, 128);
        assert_eq!(active.atlas_max_bytes, 128 * 128 * 4);
        assert_eq!(active.image_budget.max_texture_bytes, 16);

        let a = png_pixel([255, 0, 0, 255]);
        let b = png_pixel([0, 255, 0, 255]);
        let mut scene = Scene::new();
        let node = scene.push_node(
            None,
            NodeKind::Image {
                source: ImageSource::from_bytes("a", a),
                fit: ImageFit::Fill,
            },
        );
        scene.set_size(node, 16.0, 16.0);
        let _ = renderer.render_to_rgba(&scene).unwrap();
        assert_eq!(renderer.image_texture_count(), 1);
        let gen_a = renderer.image_texture_generation("bytes:a").unwrap();
        assert_eq!(renderer.image_cache().len(), 1);

        // Second image across a new frame: CPU cache and GPU texture budgets
        // evict the least-recently-used first image.
        scene.set_image_source(node, ImageSource::from_bytes("b", b));
        let _ = renderer.render_to_rgba(&scene).unwrap();
        let stats = renderer.stats().clone();
        assert_eq!(renderer.image_texture_count(), 1);
        assert!(stats.texture_cache_bytes <= 16, "{stats:?}");
        assert!(stats.texture_cache_evictions >= 1, "{stats:?}");
        assert!(stats.image_cache_entries <= 2);
        assert!(stats.image_cache_bytes <= 16, "{stats:?}");
        let gen_b = renderer.image_texture_generation("bytes:b").unwrap();
        assert!(gen_b > gen_a);

        // Hidden-window reclaim drops GPU textures, CPU caches and atlas CPU
        // memory; painting again works and re-uploads a fresh texture.
        let before = renderer.cached_bytes();
        let freed = renderer.on_hidden();
        assert!(freed > 0, "expected hidden reclaim to free bytes");
        assert!(renderer.cached_bytes() < before);
        assert_eq!(renderer.image_texture_count(), 0);
        assert!(renderer.image_cache().is_empty());
        let pixels = renderer.render_to_rgba(&scene).unwrap();
        let px = pixel(&pixels, 64, 4, 4);
        assert!(px[1] > 200, "re-uploaded image should be green: {px:?}");
        assert_eq!(renderer.image_texture_count(), 1);
        let gen_b2 = renderer.image_texture_generation("bytes:b").unwrap();
        assert!(gen_b2 > gen_b, "recreated texture must bump generation");

        // Clear/recreate must not leak GPU texture accounting.
        let textures_before = renderer.stats().textures;
        renderer.clear_image_cache();
        assert_eq!(renderer.image_texture_count(), 0);
        let _ = renderer.render_to_rgba(&scene).unwrap();
        let stats = renderer.stats().clone();
        assert_eq!(renderer.image_texture_count(), 1);
        assert!(stats.textures <= textures_before.max(3), "{stats:?}");

        // Idle-frame hooks trim unused GPU textures and pooled layers.
        let idle = renderer.on_frame_idle(1);
        let _ = idle;
        let _ = renderer.render_to_rgba(&Scene::new()).unwrap();
        let _ = renderer.on_frame_idle(8);
        assert_eq!(renderer.image_texture_count(), 0);

        // Rebuild atlas texture and confirm texture accounting stays bounded.
        renderer.rebuild_glyph_atlas();
        let _ = renderer.render_to_rgba(&Scene::new()).unwrap();
        let stats = renderer.stats().clone();
        assert!(stats.textures >= 2);
        assert_eq!(stats.glyph_atlas_pages, 1);
        assert!(stats.glyph_atlas_bytes as usize <= 128 * 128 * 4);
        assert!(stats.glyph_cache_bytes <= 1024);
    }

    #[test]
    fn url_loader_hook_and_invalid_source_diagnostics() {
        let Some((_guard, mut renderer)) = headless(48, 48) else {
            return;
        };
        let mut scene = Scene::new();
        let good = scene.push_node(
            None,
            NodeKind::Image {
                source: ImageSource::from_url("mem://blue"),
                fit: ImageFit::Fill,
            },
        );
        scene.set_size(good, 16.0, 16.0);
        // No loader installed by default: diagnostic, no panic, no network.
        let _ = renderer.render_to_rgba(&scene).unwrap();
        assert_eq!(renderer.image_texture_count(), 0);
        assert!(
            renderer
                .diagnostics()
                .iter()
                .any(|d| d.contains("no ImageLoader")),
            "diagnostics: {:?}",
            renderer.diagnostics()
        );
        renderer.set_image_loader(Arc::new(MemLoader));
        let pixels = renderer.render_to_rgba(&scene).unwrap();
        let px = pixel(&pixels, 48, 4, 4);
        assert!(px[2] > 200 && px[0] < 10, "blue image pixel {px:?}");
        assert_eq!(renderer.image_texture_count(), 1);

        let bad = scene.push_node(
            None,
            NodeKind::Image {
                source: ImageSource::from_url("http://example.invalid/bad.png"),
                fit: ImageFit::Fill,
            },
        );
        scene.set_translation(bad, 20.0, 20.0);
        scene.set_size(bad, 16.0, 16.0);
        let _ = renderer.render_to_rgba(&scene).unwrap();
        assert!(
            renderer
                .diagnostics()
                .iter()
                .any(|d| d.contains("unknown url")),
            "diagnostics: {:?}",
            renderer.diagnostics()
        );

        // Malformed loader output is rejected with a diagnostic, never a panic.
        scene.set_image_source(bad, ImageSource::from_url("mem://invalid"));
        let _ = renderer.render_to_rgba(&scene).unwrap();
        assert!(
            renderer
                .diagnostics()
                .iter()
                .any(|d| d.contains("RGBA buffer length")),
            "diagnostics: {:?}",
            renderer.diagnostics()
        );
    }

    #[test]
    fn hot_reload_shader_file_keeps_last_good_on_error() {
        let Some((_guard, mut renderer)) = headless(64, 64) else {
            return;
        };
        let dir = std::env::temp_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("kani-render-gpu-hot-{}.wgsl", std::process::id()));
        std::fs::write(&path, file_shader("vec3<f32>(1.0, 0.0, 0.0)")).unwrap();

        let mut scene = Scene::new();
        let shader = scene.push_node(
            None,
            NodeKind::Shader {
                wgsl: format!("@file:{}", path.display()),
                uniforms: vec![1.0, 0.0, 0.0, 1.0],
            },
        );
        scene.set_size(shader, 64.0, 64.0);
        let pixels = renderer.render_to_rgba(&scene).unwrap();
        let red = pixel(&pixels, 64, 32, 32);
        assert!(red[0] > 120 && red[1] < 60, "expected red shader: {red:?}");
        assert!(
            renderer.diagnostics().is_empty(),
            "{:?}",
            renderer.diagnostics()
        );
        assert_eq!(renderer.shader_registry().generation(&path), 1);

        // Valid file edit + reload switches the existing node to green.
        std::fs::write(&path, file_shader("vec3<f32>(0.0, 1.0, 0.0)")).unwrap();
        let reload = renderer.reload_shader(&path);
        assert!(reload.accepted && reload.changed, "{reload:?}");
        let pixels = renderer.render_to_rgba(&scene).unwrap();
        let green = pixel(&pixels, 64, 32, 32);
        assert!(
            green[1] > 120 && green[0] < 60,
            "expected green shader: {green:?}"
        );
        assert_eq!(renderer.shader_registry().generation(&path), 2);

        // Invalid edit is rejected, diagnostic reported, last good pipeline
        // remains active and keeps painting green.
        std::fs::write(&path, "fn broken( -> {").unwrap();
        let reload = renderer.reload_shader(&path);
        assert!(!reload.accepted);
        assert!(reload.diagnostic.is_some());
        assert!(
            renderer
                .diagnostics()
                .iter()
                .any(|d| d.contains("shader reload")),
            "diagnostics: {:?}",
            renderer.diagnostics()
        );
        assert!(renderer.shader_registry().last_error(&path).is_some());
        let pixels = renderer.render_to_rgba(&scene).unwrap();
        let still_green = pixel(&pixels, 64, 32, 32);
        assert!(
            still_green[1] > 120 && still_green[0] < 60,
            "last good shader must stay active: {still_green:?}"
        );
        assert_eq!(renderer.shader_registry().generation(&path), 2);
        assert!(renderer.shader_pipeline_count() >= 1);

        // Missing file for a @file: node is a diagnostic, not a panic.
        let _ = std::fs::remove_file(&path);
        renderer.shader_registry_mut().clear();
        let _ = renderer.render_to_rgba(&scene).unwrap();
        assert!(
            renderer
                .diagnostics()
                .iter()
                .any(|d| d.contains("user shader file"))
        );
    }

    #[test]
    fn offscreen_layer_caps_and_pool_trim() {
        let Some((_guard, mut renderer)) = headless(32, 32) else {
            return;
        };
        let max_layer_bytes = 2 * 32 * 32 * 4;
        renderer.set_layer_limits(2, max_layer_bytes as u64, 64);
        let l1 = renderer.acquire_offscreen_layer(32, 32).unwrap();
        let l2 = renderer.acquire_offscreen_layer(32, 32).unwrap();
        let l3 = renderer.acquire_offscreen_layer(32, 32).unwrap();
        assert!(renderer.release_offscreen_layer(l1));
        assert!(renderer.release_offscreen_layer(l2));
        assert!(renderer.release_offscreen_layer(l3));
        assert_eq!(renderer.layer_pool_len(), 2);
        assert!(renderer.layer_pool_bytes() <= max_layer_bytes as u64);

        // Oversized layer requests are rejected before allocation.
        assert!(matches!(
            renderer.acquire_offscreen_layer(65, 16),
            Err(RenderError::InvalidSize(65, 16))
        ));
        // Tightening limits trims already pooled textures.
        renderer.set_layer_limits(1, 32 * 32 * 4, 64);
        assert!(renderer.layer_pool_len() <= 1);
        assert!(renderer.layer_pool_bytes() <= 32 * 32 * 4);
        renderer.clear_layer_pool();
        assert_eq!(renderer.layer_pool_len(), 0);
        assert_eq!(renderer.layer_pool_bytes(), 0);
    }

    #[test]
    fn cache_types_are_thread_safe() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<ImageCache>();
        assert_send_sync::<GlyphCache>();
        assert_send_sync::<GlyphAtlas>();
        assert_send_sync::<ShaderRegistry>();
        assert_send_sync::<FontStore>();
        assert_send_sync::<GpuShared>();
        let handle = std::thread::spawn(|| {
            let mut images = ImageCache::new(2);
            images.insert(
                "x",
                ImageData {
                    width: 1,
                    height: 1,
                    rgba: Arc::from(vec![0; 4].into_boxed_slice()),
                },
            );
            let mut glyphs = GlyphCache::with_budget(2, 16);
            let key = GlyphCacheKey::new(fontdb::ID::default(), 1, 16.0, 0, 0);
            glyphs.get_or_insert_with(key, || {
                Some(GlyphBitmap {
                    width: 2,
                    height: 2,
                    left: 0,
                    top: 0,
                    advance: 2.0,
                    alpha: vec![1; 4],
                })
            });
            let mut atlas = GlyphAtlas::with_budget(16, 16, 1024);
            let _ = atlas.insert(key, &glyphs.get(&key).unwrap());
            atlas.reclaim_memory();
            let mut registry = ShaderRegistry::new();
            let _ = registry.poll();
            images.clear();
            glyphs.clear();
            atlas.clear();
            registry.clear();
            true
        });
        assert!(handle.join().unwrap());
    }

    #[test]
    fn offscreen_layers_are_pooled_and_recycled() {
        let Some((_guard, mut renderer)) = headless(32, 32) else {
            return;
        };
        let mut scene = Scene::new();
        let rect = scene.push_node(
            None,
            NodeKind::Rect {
                color: Color::rgb(0, 255, 0),
                radius: 0.0,
                border: None,
                gradient: None,
            },
        );
        scene.set_size(rect, 16.0, 16.0);
        scene.set_transform(rect, Transform::identity().translation(4.0, 4.0));

        let layer = renderer.acquire_offscreen_layer(32, 32).unwrap();
        let stats = renderer.render_to_layer(layer, &scene).unwrap();
        assert_eq!(stats.nodes, 1);
        let pixels = renderer.read_layer_rgba(layer).unwrap();
        let px = pixel(&pixels, 32, 8, 8);
        assert!(px[1] >= 250 && px[3] >= 250, "layer pixel {px:?}");
        assert!(renderer.release_offscreen_layer(layer));
        assert!(!renderer.release_offscreen_layer(layer));

        let layer2 = renderer.acquire_offscreen_layer(32, 32).unwrap();
        assert_ne!(layer, layer2);
        renderer.render_to_layer(layer2, &scene).unwrap();
        assert_eq!(renderer.stats().layers_acquired, 2);
        assert_eq!(renderer.stats().layers_recycled, 1);
    }
}
