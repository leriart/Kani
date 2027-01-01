// SPDX-License-Identifier: AGPL-3.0-only
//! Image decoding and CPU cache built on the `image` crate.
//!
//! Decoded images are stored as RGBA8 (`width * height * 4` bytes). The cache
//! is keyed by [`ImageSource::cache_key`] and bounded by an entry count and a
//! byte budget ([`CacheBudget`]); eviction is least-recently-used. The wgpu
//! renderer keeps its own GPU texture cache keyed by the same string and
//! reuses entries from this CPU cache to avoid re-decoding.
//!
//! Remote or otherwise custom sources are supported through the injectable
//! [`ImageLoader`] trait: [`ImageSource::Url`] sources are only fetched when a
//! loader is installed on the cache/renderer (no network is performed by
//! default). Loading stays lazy per painted image, so a scene with many
//! images never decodes them all at once.

use crate::color::Color;
use crate::scene::ImageSource;
use crate::shape::{LineCap, LineJoin, PathCommand, ShapePath, Stroke, parse_svg_path, tessellate};
use image::AnimationDecoder;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

/// Decoded RGBA8 image.
#[derive(Clone, PartialEq, Eq)]
pub struct ImageData {
    pub width: u32,
    pub height: u32,
    /// Tightly packed RGBA8 pixels, `width * height * 4` bytes.
    ///
    /// `Arc`-shared so scene builders can pass a decoded frame by
    /// reference-count bump instead of copying megabytes of pixels on
    /// every frame (a 1080p frame is ~8MB). Construct via
    /// [`ImageData::new`] or `into()` from `Vec<u8>`; direct `Arc::new`
    /// works too. Derefs to `[u8]` for reads.
    pub rgba: Arc<[u8]>,
}

impl ImageData {
    /// Wrap an owned pixel buffer without copying.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        Self {
            width,
            height,
            rgba: Arc::from(rgba.into_boxed_slice()),
        }
    }

    /// Shared pixel buffer (cheap clone — no pixel copy).
    pub fn pixels(&self) -> Arc<[u8]> {
        self.rgba.clone()
    }
}

impl From<Vec<u8>> for ImageData {
    /// Square/unknown-dimension convenience: use [`ImageData::new`] in
    /// production paths; this exists so `rgba: vec![...].into()` in
    /// literals keeps working with 0x0 dimensions overridden by callers.
    fn from(rgba: Vec<u8>) -> Self {
        Self {
            width: 0,
            height: 0,
            rgba: Arc::from(rgba.into_boxed_slice()),
        }
    }
}

impl fmt::Debug for ImageData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageData")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bytes", &self.rgba.len())
            .finish()
    }
}

impl ImageData {
    pub fn byte_len(&self) -> usize {
        self.rgba.len()
    }

    /// Validates dimensions and tightly packed RGBA buffer length.
    pub fn validate(&self) -> Result<(), ImageError> {
        if self.width == 0 || self.height == 0 {
            return Err(ImageError::new(format!(
                "invalid image dimensions {}x{}",
                self.width, self.height
            )));
        }
        let expected = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|p| p.checked_mul(4))
            .ok_or_else(|| ImageError::new("image dimensions overflow"))?;
        if self.rgba.len() != expected {
            return Err(ImageError::new(format!(
                "RGBA buffer length {} does not match {}x{}x4={}",
                self.rgba.len(),
                self.width,
                self.height,
                expected
            )));
        }
        Ok(())
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = ((y * self.width + x) * 4) as usize;
        Some([
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ])
    }
}

/// Image load/decode error.
#[derive(Clone, Debug)]
pub struct ImageError {
    message: String,
}

impl ImageError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "image error: {}", self.message)
    }
}

impl std::error::Error for ImageError {}

/// Decode-time safety limits and optional downscale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageDecodeLimits {
    /// Maximum width/height accepted before decoding (0 = unlimited).
    pub max_dimension: u32,
    /// Maximum total pixels (`width * height`) accepted before decoding
    /// (0 = unlimited).
    pub max_pixels: u64,
    /// Optional target box; larger images are downscaled preserving aspect
    /// ratio before being cached/uploaded (0/0 or `None` disables).
    pub downscale_max: Option<(u32, u32)>,
}

impl Default for ImageDecodeLimits {
    fn default() -> Self {
        Self {
            max_dimension: 8192,
            max_pixels: 64 * 1024 * 1024,
            downscale_max: None,
        }
    }
}

/// Decodes encoded image bytes (PNG, JPEG, WebP, BMP, GIF) into RGBA8 with
/// default safety limits.
pub fn decode_image_bytes(bytes: &[u8]) -> Result<ImageData, ImageError> {
    decode_image_bytes_with_limits(bytes, &ImageDecodeLimits::default())
}

/// Decodes encoded image bytes with explicit dimension/pixel caps and optional
/// downscale. Headers are inspected before the full pixel buffer is decoded so
/// oversized images are rejected cheaply.
pub fn decode_image_bytes_with_limits(
    bytes: &[u8],
    limits: &ImageDecodeLimits,
) -> Result<ImageData, ImageError> {
    if is_svg_bytes(bytes) {
        return decode_svg_bytes_with_limits(bytes, limits);
    }
    let format =
        image::guess_format(bytes).map_err(|e| ImageError::new(format!("decode failed: {e}")))?;
    let reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let (width, height) = reader
        .into_dimensions()
        .map_err(|e| ImageError::new(format!("decode failed: {e}")))?;
    if width == 0 || height == 0 {
        return Err(ImageError::new("decode failed: empty image dimensions"));
    }
    if limits.max_dimension > 0 && (width > limits.max_dimension || height > limits.max_dimension) {
        return Err(ImageError::new(format!(
            "image dimensions {}x{} exceed max dimension {}",
            width, height, limits.max_dimension
        )));
    }
    let pixels = width as u64 * height as u64;
    if limits.max_pixels > 0 && pixels > limits.max_pixels {
        return Err(ImageError::new(format!(
            "image pixel count {} exceeds max pixels {}",
            pixels, limits.max_pixels
        )));
    }
    let img = image::load_from_memory_with_format(bytes, format)
        .map_err(|e| ImageError::new(format!("decode failed: {e}")))?;
    let rgba = img.to_rgba8();
    if let Some((max_w, max_h)) = limits.downscale_max {
        let (max_w, max_h) = (max_w.max(1), max_h.max(1));
        if rgba.width() > max_w || rgba.height() > max_h {
            let scale =
                (max_w as f64 / rgba.width() as f64).min(max_h as f64 / rgba.height() as f64);
            let new_w = ((rgba.width() as f64 * scale).round() as u32).max(1);
            let new_h = ((rgba.height() as f64 * scale).round() as u32).max(1);
            let resized =
                image::imageops::resize(&rgba, new_w, new_h, image::imageops::FilterType::Triangle);
            return Ok(ImageData {
                width: new_w,
                height: new_h,
                rgba: Arc::from(resized.into_raw().into_boxed_slice()),
            });
        }
    }
    Ok(ImageData {
        width: rgba.width(),
        height: rgba.height(),
        rgba: Arc::from(rgba.into_raw().into_boxed_slice()),
    })
}

/// Loads and decodes an image file with default limits.
pub fn load_image_file(path: &Path) -> Result<ImageData, ImageError> {
    load_image_file_with_limits(path, &ImageDecodeLimits::default())
}

/// Loads and decodes an image file with explicit limits.
pub fn load_image_file_with_limits(
    path: &Path,
    limits: &ImageDecodeLimits,
) -> Result<ImageData, ImageError> {
    let bytes = std::fs::read(path)
        .map_err(|e| ImageError::new(format!("read {}: {e}", path.display())))?;
    decode_image_bytes_with_limits(&bytes, limits)
        .map_err(|e| ImageError::new(format!("{}: {}", path.display(), e)))
}

/// Injectable loader hook for remote or custom image sources.
///
/// Implementations must be thread-safe. The renderer calls [`ImageLoader::load`]
/// lazily the first time a node referencing the source is painted and caches
/// the result as [`ImageData`] (and as a GPU texture). Returning an error is
/// reported in renderer diagnostics; it never panics.
pub trait ImageLoader: Send + Sync {
    fn load(&self, source: &ImageSource) -> Result<ImageData, ImageError>;
}

/// Cache limits shared between CPU image data and GPU image textures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheBudget {
    /// Maximum total RGBA bytes held by the CPU image cache.
    pub max_bytes: usize,
    /// Maximum number of CPU image cache entries.
    pub max_entries: usize,
    /// Maximum total RGBA bytes held by GPU image textures (0 = unlimited).
    pub max_texture_bytes: u64,
}

impl Default for CacheBudget {
    fn default() -> Self {
        Self {
            max_bytes: 64 * 1024 * 1024,
            max_entries: 128,
            max_texture_bytes: 64 * 1024 * 1024,
        }
    }
}

impl CacheBudget {
    /// Budget with an explicit entry cap and the default byte budgets.
    pub fn with_entries(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            ..Self::default()
        }
    }
}

/// Bounded CPU image cache with LRU eviction and optional loader hook.
pub struct ImageCache {
    entries: HashMap<String, Arc<ImageData>>,
    order: VecDeque<String>,
    budget: CacheBudget,
    limits: ImageDecodeLimits,
    loader: Option<Arc<dyn ImageLoader>>,
    hits: u64,
    misses: u64,
    evictions: u64,
    bytes: usize,
    peak_bytes: usize,
}

impl Default for ImageCache {
    fn default() -> Self {
        Self::new(128)
    }
}

impl fmt::Debug for ImageCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageCache")
            .field("entries", &self.entries.len())
            .field("budget", &self.budget)
            .field("bytes", &self.bytes)
            .field("hits", &self.hits)
            .field("misses", &self.misses)
            .field("evictions", &self.evictions)
            .finish()
    }
}

impl ImageCache {
    pub fn new(max_entries: usize) -> Self {
        Self::with_budget(CacheBudget::with_entries(max_entries))
    }

    pub fn with_budget(budget: CacheBudget) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            budget,
            limits: ImageDecodeLimits::default(),
            loader: None,
            hits: 0,
            misses: 0,
            evictions: 0,
            bytes: 0,
            peak_bytes: 0,
        }
    }

    pub fn budget(&self) -> CacheBudget {
        self.budget
    }

    pub fn set_budget(&mut self, budget: CacheBudget) {
        self.budget = CacheBudget {
            max_bytes: budget.max_bytes,
            max_entries: budget.max_entries.max(1),
            max_texture_bytes: budget.max_texture_bytes,
        };
        self.evict_to_fit(0);
    }

    pub fn decode_limits(&self) -> ImageDecodeLimits {
        self.limits
    }

    pub fn set_decode_limits(&mut self, limits: ImageDecodeLimits) {
        self.limits = limits;
    }

    /// Installs the loader used for [`ImageSource::Url`] sources.
    pub fn set_loader(&mut self, loader: Arc<dyn ImageLoader>) {
        self.loader = Some(loader);
    }

    pub fn clear_loader(&mut self) {
        self.loader = None;
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn hits(&self) -> u64 {
        self.hits
    }

    pub fn misses(&self) -> u64 {
        self.misses
    }

    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    /// Total RGBA bytes currently held by the cache.
    pub fn cached_bytes(&self) -> usize {
        self.bytes
    }

    pub fn peak_bytes(&self) -> usize {
        self.peak_bytes
    }

    fn touch(&mut self, key: &str) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            if let Some(k) = self.order.remove(pos) {
                self.order.push_back(k);
            }
        }
    }

    fn evict_to_fit(&mut self, incoming: usize) {
        while !self.entries.is_empty()
            && (self.entries.len() >= self.budget.max_entries
                || self.bytes + incoming > self.budget.max_bytes)
        {
            let Some(victim) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&victim) {
                self.bytes = self.bytes.saturating_sub(removed.byte_len());
                self.evictions += 1;
            }
        }
    }

    /// Inserts decoded data under `key`, evicting LRU entries to stay within
    /// the configured entry/byte budgets. Entries larger than the whole byte
    /// budget are returned without being cached.
    pub fn insert(&mut self, key: impl Into<String>, data: ImageData) -> Arc<ImageData> {
        let key = key.into();
        if let Err(err) = data.validate() {
            // Never retain malformed decoded data; callers get the Arc but no
            // indexing panic can happen downstream.
            let _ = err;
            return Arc::new(data);
        }
        let data = Arc::new(data);
        if let Some(prev) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(prev.byte_len());
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
        }
        let size = data.byte_len();
        if size > self.budget.max_bytes {
            return data;
        }
        self.evict_to_fit(size);
        self.bytes += size;
        self.peak_bytes = self.peak_bytes.max(self.bytes);
        self.order.push_back(key.clone());
        self.entries.insert(key, data.clone());
        data
    }

    /// Looks up an entry without changing LRU order or hit/miss counters.
    pub fn peek(&self, key: &str) -> Option<Arc<ImageData>> {
        self.entries.get(key).cloned()
    }

    /// Looks up an entry, updating LRU order and hit/miss counters.
    pub fn get(&mut self, key: &str) -> Option<Arc<ImageData>> {
        if let Some(data) = self.entries.get(key) {
            self.hits += 1;
            let data = data.clone();
            self.touch(key);
            Some(data)
        } else {
            self.misses += 1;
            None
        }
    }

    /// Removes one cached entry. Returns `true` if it existed.
    pub fn remove(&mut self, key: &str) -> bool {
        if let Some(removed) = self.entries.remove(key) {
            self.bytes = self.bytes.saturating_sub(removed.byte_len());
            if let Some(pos) = self.order.iter().position(|k| k == key) {
                self.order.remove(pos);
            }
            true
        } else {
            false
        }
    }

    /// Returns cached data for `source` or loads/decodes it and inserts it.
    /// The second tuple element is `true` on a cache hit.
    pub fn load_source(
        &mut self,
        source: &ImageSource,
    ) -> Result<(Arc<ImageData>, bool), ImageError> {
        let key = source.cache_key();
        if let Some(data) = self.get(&key) {
            return Ok((data, true));
        }
        let decoded = match source {
            ImageSource::Path(path) => load_image_file_with_limits(path, &self.limits)?,
            ImageSource::Bytes { data, .. } => decode_image_bytes_with_limits(data, &self.limits)?,
            ImageSource::Url(_) => match &self.loader {
                Some(loader) => loader.load(source)?,
                None => {
                    return Err(ImageError::new(format!(
                        "no ImageLoader configured for {}",
                        key
                    )));
                }
            },
        };
        Ok((self.insert(key, decoded), false))
    }

    /// Loads from a file path, using the cache.
    pub fn load_path(&mut self, path: impl AsRef<Path>) -> Result<Arc<ImageData>, ImageError> {
        let source = ImageSource::from_path(path.as_ref());
        self.load_source(&source).map(|(data, _)| data)
    }

    /// Decodes from memory under `key`, using the cache.
    pub fn load_bytes(&mut self, key: &str, bytes: &[u8]) -> Result<Arc<ImageData>, ImageError> {
        let full_key = format!("bytes:{key}");
        if let Some(data) = self.get(&full_key) {
            return Ok(data);
        }
        let decoded = decode_image_bytes_with_limits(bytes, &self.limits)?;
        Ok(self.insert(full_key, decoded))
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }
}

/// Returns true when `bytes` look like an SVG document.
pub fn is_svg_bytes(bytes: &[u8]) -> bool {
    let trimmed = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let head_len = trimmed.len().min(2048);
    let Ok(head) = std::str::from_utf8(&trimmed[..head_len]) else {
        // Truncated UTF-8 head: fall back to lossy prefix check.
        let lossy = String::from_utf8_lossy(&trimmed[..head_len]);
        let head = lossy.trim_start();
        return head.starts_with("<svg") || (head.starts_with("<?xml") && head.contains("<svg"));
    };
    let head = head.trim_start();
    head.starts_with("<svg") || (head.starts_with("<?xml") && head.contains("<svg"))
}

/// A single decoded animation frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimationFrame {
    pub image: ImageData,
    pub delay_ms: u32,
}

/// Decoded GIF/APNG/WebP animation (or a single-frame static image), with
/// playback helpers usable by `AnimatedImage` integration code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameAnimation {
    pub frames: Vec<AnimationFrame>,
    pub width: u32,
    pub height: u32,
    pub looping: bool,
    position_ms: u64,
    elapsed_ms: u64,
}

/// Alias for [`FrameAnimation`] matching QML `AnimatedImage` terminology.
pub type AnimatedImage = FrameAnimation;

impl FrameAnimation {
    pub fn from_frames(frames: Vec<AnimationFrame>, width: u32, height: u32) -> Self {
        Self {
            frames,
            width,
            height,
            looping: true,
            position_ms: 0,
            elapsed_ms: 0,
        }
    }

    pub fn is_animated(&self) -> bool {
        self.frames.len() > 1
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    pub fn delays_ms(&self) -> Vec<u32> {
        self.frames.iter().map(|f| f.delay_ms).collect()
    }

    pub fn total_duration_ms(&self) -> u64 {
        self.frames.iter().map(|f| f.delay_ms as u64).sum()
    }

    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    pub fn set_position_ms(&mut self, position_ms: u64) {
        self.position_ms = position_ms;
    }

    pub fn position_ms(&self) -> u64 {
        self.position_ms
    }

    pub fn frame_index_at(&self, position_ms: u64) -> Option<usize> {
        if self.frames.is_empty() {
            return None;
        }
        if self.frames.len() == 1 {
            return Some(0);
        }
        let total = self.total_duration_ms();
        let mut pos = position_ms;
        if total > 0 {
            if self.looping {
                pos %= total;
            } else if pos >= total {
                pos = total.saturating_sub(1);
            }
        }
        let mut start = 0u64;
        for (index, frame) in self.frames.iter().enumerate() {
            let delay = frame.delay_ms.max(1) as u64;
            if pos < start + delay {
                return Some(index);
            }
            start += delay;
        }
        Some(self.frames.len() - 1)
    }

    pub fn frame_at(&self, position_ms: u64) -> Option<&ImageData> {
        self.frame_index_at(position_ms)
            .and_then(|index| self.frames.get(index))
            .map(|frame| &frame.image)
    }

    pub fn current_frame(&self) -> Option<&ImageData> {
        self.frame_at(self.position_ms)
    }

    /// Advances playback by `dt_ms`; returns the new frame index.
    pub fn advance(&mut self, dt_ms: u64) -> usize {
        self.elapsed_ms = self.elapsed_ms.saturating_add(dt_ms);
        self.position_ms = self.elapsed_ms;
        self.frame_index_at(self.position_ms).unwrap_or(0)
    }

    pub fn reset(&mut self) {
        self.position_ms = 0;
        self.elapsed_ms = 0;
    }
}

/// Decodes an animated image (GIF/APNG/WebP) or a static image into a
/// [`FrameAnimation`]. Zero frame delays use the 100 ms browser fallback.
pub fn decode_animation_bytes(
    bytes: &[u8],
    limits: &ImageDecodeLimits,
) -> Result<FrameAnimation, ImageError> {
    if is_svg_bytes(bytes) {
        let image = decode_svg_bytes_with_limits(bytes, limits)?;
        let (w, h) = (image.width, image.height);
        return Ok(FrameAnimation::from_frames(
            vec![AnimationFrame { image, delay_ms: 0 }],
            w,
            h,
        ));
    }
    let format =
        image::guess_format(bytes).map_err(|e| ImageError::new(format!("decode failed: {e}")))?;
    let is_animated_format = matches!(
        format,
        image::ImageFormat::Gif | image::ImageFormat::Png | image::ImageFormat::WebP
    );
    if is_animated_format {
        let reader = image::ImageReader::with_format(Cursor::new(bytes), format);
        let (fw, fh) = reader
            .into_dimensions()
            .map_err(|e| ImageError::new(format!("decode failed: {e}")))?;
        check_svg_or_image_limits(fw, fh, limits)?;
        if format == image::ImageFormat::Png {
            let decoder = image::codecs::png::PngDecoder::new(Cursor::new(bytes))
                .map_err(|e| ImageError::new(format!("PNG decode failed: {e}")))?;
            let is_apng = decoder
                .is_apng()
                .map_err(|e| ImageError::new(format!("PNG decode failed: {e}")))?;
            if is_apng {
                let decoder = image::codecs::png::PngDecoder::new(Cursor::new(bytes))
                    .map_err(|e| ImageError::new(format!("APNG decode failed: {e}")))?;
                let apng = decoder
                    .apng()
                    .map_err(|e| ImageError::new(format!("APNG decode failed: {e}")))?;
                return decode_frame_iterator(apng.into_frames(), fw, fh, limits);
            }
        } else if format == image::ImageFormat::Gif {
            let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes))
                .map_err(|e| ImageError::new(format!("GIF decode failed: {e}")))?;
            return decode_frame_iterator(decoder.into_frames(), fw, fh, limits);
        } else if format == image::ImageFormat::WebP {
            let decoder = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))
                .map_err(|e| ImageError::new(format!("WebP decode failed: {e}")))?;
            if decoder.has_animation() {
                return decode_frame_iterator(decoder.into_frames(), fw, fh, limits);
            }
        }
    }
    let image = decode_image_bytes_with_limits(bytes, limits)?;
    let (w, h) = (image.width, image.height);
    Ok(FrameAnimation::from_frames(
        vec![AnimationFrame { image, delay_ms: 0 }],
        w,
        h,
    ))
}

/// Loads an animated image file into a [`FrameAnimation`].
pub fn load_animation_file(
    path: &Path,
    limits: &ImageDecodeLimits,
) -> Result<FrameAnimation, ImageError> {
    let bytes = std::fs::read(path)
        .map_err(|e| ImageError::new(format!("read {}: {e}", path.display())))?;
    decode_animation_bytes(&bytes, limits)
        .map_err(|e| ImageError::new(format!("{}: {}", path.display(), e)))
}

fn check_svg_or_image_limits(
    width: u32,
    height: u32,
    limits: &ImageDecodeLimits,
) -> Result<(), ImageError> {
    if width == 0 || height == 0 {
        return Err(ImageError::new("decode failed: empty image dimensions"));
    }
    if limits.max_dimension > 0 && (width > limits.max_dimension || height > limits.max_dimension) {
        return Err(ImageError::new(format!(
            "image dimensions {}x{} exceed max dimension {}",
            width, height, limits.max_dimension
        )));
    }
    let pixels = width as u64 * height as u64;
    if limits.max_pixels > 0 && pixels > limits.max_pixels {
        return Err(ImageError::new(format!(
            "image pixel count {} exceeds max pixels {}",
            pixels, limits.max_pixels
        )));
    }
    Ok(())
}

fn decode_frame_iterator(
    frames: image::Frames<'_>,
    width: u32,
    height: u32,
    limits: &ImageDecodeLimits,
) -> Result<FrameAnimation, ImageError> {
    const MAX_FRAMES: usize = 10_000;
    const MAX_TOTAL_BYTES: usize = 512 * 1024 * 1024;
    check_svg_or_image_limits(width, height, limits)?;
    let mut out: Vec<AnimationFrame> = Vec::new();
    let mut total_bytes = 0usize;
    for (index, frame) in frames.enumerate() {
        if index >= MAX_FRAMES {
            return Err(ImageError::new("animated image has too many frames"));
        }
        let frame = frame
            .map_err(|e| ImageError::new(format!("animation frame {index} decode failed: {e}")))?;
        let delay: std::time::Duration = frame.delay().into();
        let mut delay_ms = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX);
        if delay_ms == 0 {
            delay_ms = 100;
        }
        let buffer = frame.into_buffer();
        let (w, h) = buffer.dimensions();
        if (w, h) != (width, height) {
            return Err(ImageError::new(
                "animated image changed dimensions between frames",
            ));
        }
        let mut image = ImageData {
            width: w,
            height: h,
            rgba: Arc::from(buffer.into_raw().into_boxed_slice()),
        };
        if let Some((max_w, max_h)) = limits.downscale_max {
            let (max_w, max_h) = (max_w.max(1), max_h.max(1));
            if image.width > max_w || image.height > max_h {
                let scale =
                    (max_w as f64 / image.width as f64).min(max_h as f64 / image.height as f64);
                let nw = ((image.width as f64 * scale).round() as u32).max(1);
                let nh = ((image.height as f64 * scale).round() as u32).max(1);
                image = resize_rgba(&image, nw, nh)?;
            }
        }
        total_bytes = total_bytes.saturating_add(image.byte_len());
        if total_bytes > MAX_TOTAL_BYTES {
            return Err(ImageError::new(
                "animated image exceeds decoded memory limit",
            ));
        }
        out.push(AnimationFrame {
            image,
            delay_ms: delay_ms.min(u32::MAX as u64) as u32,
        });
    }
    if out.is_empty() {
        return Err(ImageError::new("animated image contains no frames"));
    }
    let (out_w, out_h) = if out.len() == 1 && limits.downscale_max.is_some() {
        (out[0].image.width, out[0].image.height)
    } else {
        (width, height)
    };
    if out.len() == 1 {
        out[0].delay_ms = 0;
    }
    Ok(FrameAnimation::from_frames(out, out_w, out_h))
}

/// Resizes RGBA image data preserving aspect/unchecked dimensions.
pub fn resize_rgba(data: &ImageData, width: u32, height: u32) -> Result<ImageData, ImageError> {
    data.validate()?;
    let width = width.max(1);
    let height = height.max(1);
    if width == data.width && height == data.height {
        return Ok(data.clone());
    }
    let src = image::RgbaImage::from_raw(data.width, data.height, data.rgba.to_vec())
        .ok_or_else(|| ImageError::new("invalid source RGBA buffer"))?;
    let resized =
        image::imageops::resize(&src, width, height, image::imageops::FilterType::Triangle);
    Ok(ImageData {
        width,
        height,
        rgba: Arc::from(resized.into_raw().into_boxed_slice()),
    })
}

fn downsample_half(data: &ImageData) -> ImageData {
    let nw = (data.width / 2).max(1);
    let nh = (data.height / 2).max(1);
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    let w = data.width as usize;
    let wm1 = data.width.saturating_sub(1);
    let hm1 = data.height.saturating_sub(1);
    for y in 0..nh {
        let sy0 = (y * 2).min(hm1);
        let sy1 = (y * 2 + 1).min(hm1);
        for x in 0..nw {
            let sx0 = (x * 2).min(wm1);
            let sx1 = (x * 2 + 1).min(wm1);
            let i00 = ((sy0 as usize * w + sx0 as usize) * 4) as usize;
            let i10 = ((sy0 as usize * w + sx1 as usize) * 4) as usize;
            let i01 = ((sy1 as usize * w + sx0 as usize) * 4) as usize;
            let i11 = ((sy1 as usize * w + sx1 as usize) * 4) as usize;
            let mut count = 0u32;
            let mut p = [0u32; 4];
            for (k, idx) in [i00, i10, i01, i11].iter().enumerate() {
                if *idx + 4 <= data.rgba.len() {
                    // Duplicate edge pixels are counted per tap exactly as
                    // the reference (clamped indices), preserving averages.
                    p[k] = load_packed(&data.rgba, *idx);
                    count += 1;
                }
            }
            let out_idx = ((y * nw + x) * 4) as usize;
            if count == 0 {
                continue;
            }
            let avg = avg4_packed(p[0], p[1], p[2], p[3], count);
            out[out_idx..out_idx + 4].copy_from_slice(&avg);
        }
    }
    ImageData {
        width: nw,
        height: nh,
        rgba: Arc::from(out.into_boxed_slice()),
    }
}

/// Generates a mipmap chain (excluding the base level), halving until 1x1.
pub fn generate_mip_chain(data: &ImageData) -> Vec<ImageData> {
    let mut chain = Vec::new();
    let mut current = data.clone();
    while current.width > 1 || current.height > 1 {
        current = downsample_half(&current);
        chain.push(current.clone());
    }
    chain
}

/// Renders SVG bytes at their intrinsic size (or downscaled to `limits`).
pub fn decode_svg_bytes_with_limits(
    bytes: &[u8],
    limits: &ImageDecodeLimits,
) -> Result<ImageData, ImageError> {
    let text = std::str::from_utf8(bytes).map_err(|_| ImageError::new("SVG is not valid UTF-8"))?;
    decode_svg_text(text, None, None, limits)
}

/// Renders SVG bytes at an explicit target size.
pub fn decode_svg_bytes_with_size(
    bytes: &[u8],
    width: u32,
    height: u32,
) -> Result<ImageData, ImageError> {
    let text = std::str::from_utf8(bytes).map_err(|_| ImageError::new("SVG is not valid UTF-8"))?;
    let limits = ImageDecodeLimits {
        max_dimension: 0,
        max_pixels: 0,
        downscale_max: None,
    };
    decode_svg_text(text, Some(width.max(1)), Some(height.max(1)), &limits)
}

fn parse_svg_number(value: Option<&str>) -> Option<f32> {
    let value = value?.trim();
    let numeric: String = value
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))
        .collect();
    numeric.parse().ok().filter(|v: &f32| v.is_finite())
}

fn parse_svg_attrs(body: &str) -> (String, HashMap<String, String>) {
    let mut rest = body.trim();
    if rest.starts_with('/') {
        rest = rest[1..].trim_start();
    }
    let name_end = rest
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(rest.len());
    let name = rest[..name_end].to_ascii_lowercase();
    let mut attrs = HashMap::new();
    let mut attr_rest = &rest[name_end..];
    while !attr_rest.is_empty() {
        attr_rest = attr_rest.trim_start();
        if attr_rest.is_empty() || attr_rest.starts_with('/') {
            break;
        }
        let key_end = attr_rest
            .find(|c: char| c.is_whitespace() || c == '=')
            .unwrap_or(attr_rest.len());
        if key_end == 0 {
            break;
        }
        let key = attr_rest[..key_end].to_ascii_lowercase();
        attr_rest = &attr_rest[key_end..];
        attr_rest = attr_rest.trim_start();
        if let Some(after_eq) = attr_rest.strip_prefix('=') {
            let after_eq = after_eq.trim_start();
            let value;
            if let Some(quote) = after_eq.chars().next().filter(|c| *c == '"' || *c == '\'') {
                let inner = &after_eq[quote.len_utf8()..];
                if let Some(end) = inner.find(quote) {
                    value = inner[..end].to_string();
                    attr_rest = &inner[end + quote.len_utf8()..];
                } else {
                    value = inner.to_string();
                    attr_rest = "";
                }
            } else {
                let end = after_eq
                    .find(|c: char| c.is_whitespace())
                    .unwrap_or(after_eq.len());
                value = after_eq[..end].to_string();
                attr_rest = &after_eq[end..];
            }
            attrs.insert(key, value);
        } else {
            attrs.insert(key, String::new());
        }
    }
    (name, attrs)
}

#[allow(dead_code)]
fn svg_color(value: Option<&str>, fallback: Option<Color>) -> Option<Color> {
    let value = value?.trim();
    if value.is_empty()
        || value.eq_ignore_ascii_case("none")
        || value.eq_ignore_ascii_case("transparent")
    {
        return None;
    }
    if let Some(rest) = value.strip_prefix('#') {
        if rest.len() == 3 || rest.len() == 4 || rest.len() == 6 || rest.len() == 8 {
            if let Ok(color) = Color::parse_css_hex(value) {
                return Some(color);
            }
        }
    }
    match value.to_ascii_lowercase().as_str() {
        "currentcolor" | "inherit" => fallback,
        _ => Color::parse(value).ok().or(fallback),
    }
}

// ---------------------------------------------------------------------------
// SVG rendering
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct SvgNode {
    name: String,
    attrs: HashMap<String, String>,
    children: Vec<SvgChild>,
}

#[derive(Clone, Debug)]
enum SvgChild {
    Element(SvgNode),
    Text(String),
}

#[derive(Clone, Copy, Debug)]
struct SvgMat {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl SvgMat {
    const IDENTITY: SvgMat = SvgMat {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    fn translate(x: f32, y: f32) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: x,
            f: y,
        }
    }

    fn scale(x: f32, y: f32) -> Self {
        Self {
            a: x,
            b: 0.0,
            c: 0.0,
            d: y,
            e: 0.0,
            f: 0.0,
        }
    }

    fn rotate(angle_deg: f32) -> Self {
        let (sin, cos) = angle_deg.to_radians().sin_cos();
        Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            e: 0.0,
            f: 0.0,
        }
    }

    fn pre_concat(self, other: Self) -> Self {
        Self {
            a: self.a * other.a + self.c * other.b,
            b: self.b * other.a + self.d * other.b,
            c: self.a * other.c + self.c * other.d,
            d: self.b * other.c + self.d * other.d,
            e: self.a * other.e + self.c * other.f + self.e,
            f: self.b * other.e + self.d * other.f + self.f,
        }
    }

    fn point(self, p: [f32; 2]) -> [f32; 2] {
        [
            self.a * p[0] + self.c * p[1] + self.e,
            self.b * p[0] + self.d * p[1] + self.f,
        ]
    }

    fn scale_factor(self) -> f32 {
        (self.a * self.d - self.b * self.c).abs().sqrt().max(1e-5)
    }

    fn det(self) -> f32 {
        self.a * self.d - self.b * self.c
    }

    /// Linear (2x2) part only, translation zeroed.
    fn linear(self) -> Self {
        Self {
            e: 0.0,
            f: 0.0,
            ..self
        }
    }

    fn inverse(self) -> Option<Self> {
        let det = self.det();
        if det.abs() < 1e-12 {
            return None;
        }
        Some(Self {
            a: self.d / det,
            b: -self.b / det,
            c: -self.c / det,
            d: self.a / det,
            e: (self.c * self.f - self.d * self.e) / det,
            f: (self.b * self.e - self.a * self.f) / det,
        })
    }

    fn is_translation_scale(self) -> bool {
        self.b.abs() < 1e-4 && self.c.abs() < 1e-4 && self.a > 0.0 && self.d > 0.0
    }
}

fn parse_svg_mat(list: &str) -> SvgMat {
    let mut result = SvgMat::IDENTITY;
    let mut i = 0usize;
    let bytes = list.as_bytes();
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'-') {
            i += 1;
        }
        let name = list[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'(' {
            continue;
        }
        i += 1;
        let args_start = i;
        while i < bytes.len() && bytes[i] != b')' {
            i += 1;
        }
        let args_text = &list[args_start..i.min(list.len())];
        if i < bytes.len() {
            i += 1;
        }
        let nums: Vec<f32> = args_text
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.trim_end_matches("px").parse::<f32>().ok())
            .collect();
        let m = match name.as_str() {
            "matrix" if nums.len() >= 6 => SvgMat {
                a: nums[0],
                b: nums[1],
                c: nums[2],
                d: nums[3],
                e: nums[4],
                f: nums[5],
            },
            "translate" if !nums.is_empty() => {
                SvgMat::translate(nums[0], *nums.get(1).unwrap_or(&0.0))
            }
            "scale" if !nums.is_empty() => SvgMat::scale(nums[0], *nums.get(1).unwrap_or(&nums[0])),
            "rotate" if !nums.is_empty() => {
                let r = SvgMat::rotate(nums[0]);
                if nums.len() >= 3 {
                    SvgMat::translate(nums[1], nums[2])
                        .pre_concat(r)
                        .pre_concat(SvgMat::translate(-nums[1], -nums[2]))
                } else {
                    r
                }
            }
            "skewx" if !nums.is_empty() => {
                let t = nums[0].to_radians().tan();
                SvgMat {
                    a: 1.0,
                    b: 0.0,
                    c: t,
                    d: 1.0,
                    e: 0.0,
                    f: 0.0,
                }
            }
            "skewy" if !nums.is_empty() => {
                let t = nums[0].to_radians().tan();
                SvgMat {
                    a: 1.0,
                    b: t,
                    c: 0.0,
                    d: 1.0,
                    e: 0.0,
                    f: 0.0,
                }
            }
            _ => SvgMat::IDENTITY,
        };
        result = result.pre_concat(m);
    }
    result
}

fn parse_svg_xml(text: &str) -> Result<SvgNode, ImageError> {
    let mut root: Option<SvgNode> = None;
    let mut stack: Vec<SvgNode> = Vec::new();
    let mut pos = 0usize;
    let len = text.len();
    let push_child = |stack: &mut Vec<SvgNode>, root: &mut Option<SvgNode>, child: SvgChild| {
        if let Some(parent) = stack.last_mut() {
            parent.children.push(child);
        } else if let SvgChild::Element(node) = child {
            *root = Some(node);
        }
    };
    while pos < len {
        let Some(rel) = text[pos..].find('<') else {
            break;
        };
        let start = pos + rel;
        if start > pos {
            let text_chunk = &text[pos..start];
            if !text_chunk.is_empty() {
                push_child(
                    &mut stack,
                    &mut root,
                    SvgChild::Text(text_chunk.to_string()),
                );
            }
        }
        if text[start..].starts_with("<!--") {
            if let Some(end) = text[start + 4..].find("-->") {
                pos = start + 4 + end + 3;
            } else {
                break;
            }
            continue;
        }
        if text[start..].starts_with("<![CDATA[") {
            if let Some(end) = text[start + 9..].find("]]>") {
                let content = &text[start + 9..start + 9 + end];
                push_child(&mut stack, &mut root, SvgChild::Text(content.to_string()));
                pos = start + 9 + end + 3;
            } else {
                break;
            }
            continue;
        }
        if text[start..].starts_with("<?") || text[start..].starts_with("<!") {
            if let Some(end) = text[start..].find('>') {
                pos = start + end + 1;
            } else {
                break;
            }
            continue;
        }
        let Some(end_rel) = find_svg_tag_end(text, start) else {
            break;
        };
        let body = &text[start + 1..end_rel];
        pos = end_rel + 1;
        let trimmed = body.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(closing) = trimmed.strip_prefix('/') {
            let name = closing
                .split(|c: char| c.is_whitespace())
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if let Some(node) = stack.pop() {
                if node.name != name {
                    // Tolerate mismatched close tags by unwinding to a
                    // matching open element when present.
                    if let Some(index) = stack.iter().rposition(|n| n.name == name) {
                        while stack.len() > index {
                            let mut popped = stack.pop().unwrap();
                            if let Some(parent) = stack.last_mut() {
                                parent.children.push(SvgChild::Element(popped));
                            } else {
                                let _ = &mut popped;
                            }
                        }
                        if let Some(node2) = stack.pop() {
                            push_child(&mut stack, &mut root, SvgChild::Element(node2));
                        }
                    } else if let Some(parent) = stack.last_mut() {
                        parent.children.push(SvgChild::Element(node));
                    } else if root.is_none() {
                        root = Some(node);
                    }
                } else {
                    push_child(&mut stack, &mut root, SvgChild::Element(node));
                }
            }
            continue;
        }
        let self_closing = trimmed.ends_with('/');
        let body_clean = if self_closing {
            &trimmed[..trimmed.len() - 1]
        } else {
            trimmed
        };
        let (name, attrs) = parse_svg_attrs(body_clean);
        let node = SvgNode {
            name,
            attrs,
            children: Vec::new(),
        };
        if self_closing {
            push_child(&mut stack, &mut root, SvgChild::Element(node));
        } else {
            stack.push(node);
        }
    }
    while let Some(node) = stack.pop() {
        push_child(&mut stack, &mut root, SvgChild::Element(node));
    }
    root.ok_or_else(|| ImageError::new("SVG document contains no <svg> element"))
}

fn find_svg_tag_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) => {
                if b == q {
                    quote = None;
                }
            }
            None => {
                if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    return Some(i);
                }
            }
        }
        i += 1;
    }
    None
}

fn parse_decl_list(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for decl in text.split(';') {
        let Some((key, value)) = decl.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        if !key.is_empty() && !value.is_empty() {
            out.push((key, value.to_string()));
        }
    }
    out
}

#[derive(Clone, Debug)]
struct SimpleSelector {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    universal: bool,
}

#[derive(Clone, Debug)]
struct CssRule {
    parts: Vec<SimpleSelector>,
    specificity: (u32, u32, u32),
    order: usize,
    decls: Vec<(String, String)>,
}

fn parse_simple_selector(text: &str) -> Option<SimpleSelector> {
    let mut s = text.trim();
    if s.is_empty() {
        return None;
    }
    let mut universal = false;
    if let Some(rest) = s.strip_prefix('*') {
        universal = true;
        s = rest;
    }
    let mut sel = SimpleSelector {
        tag: None,
        id: None,
        classes: Vec::new(),
        universal,
    };
    let mut token_start = 0usize;
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut first = true;
    while i <= bytes.len() {
        if i == bytes.len() || matches!(bytes[i], b'#' | b'.' | b':') {
            let token = &s[token_start..i];
            if !token.is_empty() {
                if first
                    && !universal
                    && sel.tag.is_none()
                    && sel.id.is_none()
                    && sel.classes.is_empty()
                {
                    sel.tag = Some(token.to_ascii_lowercase());
                } else if !token.is_empty() {
                    // Additional bare token is not valid; ignore.
                }
            }
            first = false;
            if i >= bytes.len() {
                break;
            }
            let kind = bytes[i];
            if kind == b':' {
                // Pseudo-classes (:hover, :first-child) are not matched.
                return None;
            }
            i += 1;
            let name_start = i;
            while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b':') {
                i += 1;
            }
            let name = s[name_start..i].to_string();
            if name.is_empty() {
                return None;
            }
            match kind {
                b'#' => sel.id = Some(name),
                b'.' => sel.classes.push(name),
                _ => {}
            }
            token_start = i;
            continue;
        }
        i += 1;
    }
    Some(sel)
}

fn parse_css_stylesheet(css: &str, rules: &mut Vec<CssRule>) {
    let mut cleaned = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        cleaned.push_str(&rest[..start]);
        if let Some(end) = rest[start + 2..].find("*/") {
            rest = &rest[start + 2 + end + 2..];
        } else {
            rest = "";
            break;
        }
    }
    cleaned.push_str(rest);
    let remaining = cleaned.as_str();
    let mut pos = 0usize;
    while let Some(open_rel) = remaining[pos..].find('{') {
        let open = pos + open_rel;
        let Some(close_rel) = remaining[open + 1..].find('}') else {
            break;
        };
        let close = open + 1 + close_rel;
        let selectors = remaining[pos..open].trim();
        let body = &remaining[open + 1..close];
        pos = close + 1;
        if selectors.starts_with('@') {
            // Flatten simple @media blocks by parsing their inner rules.
            if let Some(inner_open) = body.find('{') {
                if let Some(inner_close) = body.rfind('}') {
                    parse_css_stylesheet(&body[inner_open + 1..inner_close], rules);
                }
            }
            continue;
        }
        let decls = parse_decl_list(body);
        if decls.is_empty() {
            continue;
        }
        for selector in selectors.split(',') {
            let parts: Vec<SimpleSelector> = selector
                .split_whitespace()
                .filter_map(parse_simple_selector)
                .collect();
            if parts.is_empty() {
                continue;
            }
            let specificity = parts.iter().fold((0u32, 0u32, 0u32), |acc, part| {
                (
                    acc.0 + if part.id.is_some() { 1 } else { 0 },
                    acc.1 + part.classes.len() as u32,
                    acc.2 + if part.tag.is_some() { 1 } else { 0 },
                )
            });
            let order = rules.len();
            rules.push(CssRule {
                parts,
                specificity,
                order,
                decls: decls.clone(),
            });
        }
    }
}

fn simple_selector_matches(node: &SvgNode, sel: &SimpleSelector) -> bool {
    if sel.universal && sel.tag.is_none() && sel.id.is_none() && sel.classes.is_empty() {
        return true;
    }
    if let Some(tag) = &sel.tag {
        if !node.name.eq_ignore_ascii_case(tag) {
            return false;
        }
    }
    if let Some(id) = &sel.id {
        if node.attrs.get("id").map(String::as_str) != Some(id.as_str()) {
            return false;
        }
    }
    if !sel.classes.is_empty() {
        let classes: Vec<&str> = node
            .attrs
            .get("class")
            .map(|s| s.split_whitespace().collect())
            .unwrap_or_default();
        if !sel.classes.iter().all(|c| classes.contains(&c.as_str())) {
            return false;
        }
    }
    true
}

fn selector_parts_match(parts: &[SimpleSelector], node: &SvgNode, ancestors: &[&SvgNode]) -> bool {
    if parts.is_empty() || !simple_selector_matches(node, &parts[parts.len() - 1]) {
        return false;
    }
    let mut part_idx = parts.len().saturating_sub(1);
    let mut anc_idx = ancestors.len();
    while part_idx > 0 {
        let mut found = false;
        while anc_idx > 0 {
            anc_idx -= 1;
            if simple_selector_matches(ancestors[anc_idx], &parts[part_idx - 1]) {
                found = true;
                part_idx -= 1;
                break;
            }
        }
        if !found {
            return false;
        }
    }
    true
}

fn collect_style_rules(node: &SvgNode, rules: &mut Vec<CssRule>) {
    if node.name == "style" {
        let css: String = node
            .children
            .iter()
            .filter_map(|c| match c {
                SvgChild::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        parse_css_stylesheet(&css, rules);
    }
    for child in &node.children {
        if let SvgChild::Element(el) = child {
            collect_style_rules(el, rules);
        }
    }
}

fn collect_ids<'a>(node: &'a SvgNode, map: &mut HashMap<String, &'a SvgNode>) {
    if let Some(id) = node.attrs.get("id") {
        map.insert(id.clone(), node);
    }
    for child in &node.children {
        if let SvgChild::Element(el) = child {
            collect_ids(el, map);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum SvgPaint {
    None,
    Color(Color),
    Ref(String),
}

#[derive(Clone, Debug)]
struct SvgStyle {
    fill: SvgPaint,
    stroke: SvgPaint,
    stroke_width: f32,
    fill_opacity: f32,
    stroke_opacity: f32,
    fill_rule: crate::shape::FillRule,
    linecap: LineCap,
    linejoin: LineJoin,
    font_size: f32,
    font_family: String,
    font_weight: u16,
    font_italic: bool,
    text_anchor: String,
    color: Color,
    mask_type: Option<String>,
    color_interp_filters: String,
}

impl Default for SvgStyle {
    fn default() -> Self {
        Self {
            fill: SvgPaint::Color(Color::BLACK),
            stroke: SvgPaint::None,
            stroke_width: 1.0,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            fill_rule: crate::shape::FillRule::NonZero,
            linecap: LineCap::Flat,
            linejoin: LineJoin::Miter,
            font_size: 16.0,
            font_family: "sans-serif".to_string(),
            font_weight: 400,
            font_italic: false,
            text_anchor: "start".to_string(),
            color: Color::BLACK,
            mask_type: None,
            color_interp_filters: "linearRGB".to_string(),
        }
    }
}

fn parse_svg_paint(value: &str, current_color: Color) -> SvgPaint {
    let v = value.trim();
    if v.is_empty() || v.eq_ignore_ascii_case("none") || v.eq_ignore_ascii_case("transparent") {
        return SvgPaint::None;
    }
    if v.eq_ignore_ascii_case("currentcolor") {
        return SvgPaint::Color(current_color);
    }
    if let Some(start) = v.find("url(") {
        let after = &v[start + 4..];
        let end = after.find(')').unwrap_or(after.len());
        let target = after[..end].trim().trim_matches(|c| c == '\'' || c == '"');
        if let Some(id) = target.strip_prefix('#') {
            return SvgPaint::Ref(id.to_string());
        }
    }
    parse_svg_color_attr(v)
        .map(SvgPaint::Color)
        .unwrap_or(SvgPaint::None)
}

fn parse_svg_color_attr(value: &str) -> Option<Color> {
    let v = value.trim();
    if v.starts_with('#') {
        return Color::parse_css_hex(v)
            .ok()
            .or_else(|| Color::parse(v).ok());
    }
    Color::parse(v).ok()
}

fn parse_svg_length(value: &str, reference: f32) -> Option<f32> {
    let v = value.trim();
    if let Some(p) = v.strip_suffix('%') {
        return p.trim().parse::<f32>().ok().map(|n| n / 100.0 * reference);
    }
    let numeric: String = v
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))
        .collect();
    numeric.parse::<f32>().ok().filter(|x| x.is_finite())
}

fn parse_url_ref(value: &str) -> Option<String> {
    let start = value.find("url(")? + 4;
    let rest = &value[start..];
    let end = rest.find(')').unwrap_or(rest.len());
    rest[..end]
        .trim()
        .trim_matches(|c| c == '\'' || c == '"')
        .strip_prefix('#')
        .map(|s| s.to_string())
}

fn apply_svg_decls(
    style: &mut SvgStyle,
    decls: &[(String, String)],
    diagnostics: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> (
    f32,
    bool,
    bool,
    Option<SvgMat>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    let mut opacity = 1.0f32;
    let mut display = true;
    let mut visible = true;
    let mut transform: Option<SvgMat> = None;
    let mut clip_path = None;
    let mut filter = None;
    let mut mask = None;
    for (key, value) in decls {
        let value = value.trim();
        match key.as_str() {
            "style" => {
                let nested = parse_decl_list(value);
                let (op, disp, vis, tr, cp, fl, mk) =
                    apply_svg_decls(style, &nested, diagnostics, errors);
                opacity *= op;
                display &= disp;
                visible &= vis;
                if tr.is_some() {
                    transform = tr;
                }
                if cp.is_some() {
                    clip_path = cp;
                }
                if fl.is_some() {
                    filter = fl;
                }
                if mk.is_some() {
                    mask = mk;
                }
            }
            "fill" => style.fill = parse_svg_paint(value, style.color),
            "stroke" => style.stroke = parse_svg_paint(value, style.color),
            "color" => {
                if let Some(c) = parse_svg_color_attr(value) {
                    style.color = c;
                }
            }
            "fill-opacity" => {
                if let Ok(v) = value.parse::<f32>() {
                    style.fill_opacity = v.clamp(0.0, 1.0);
                }
            }
            "stroke-opacity" => {
                if let Ok(v) = value.parse::<f32>() {
                    style.stroke_opacity = v.clamp(0.0, 1.0);
                }
            }
            "opacity" => {
                if let Ok(v) = value.parse::<f32>() {
                    opacity *= v.clamp(0.0, 1.0);
                }
            }
            "stroke-width" => {
                if let Some(w) = parse_svg_length(value, 100.0) {
                    style.stroke_width = w;
                }
            }
            "fill-rule" | "clip-rule" => {
                if value.eq_ignore_ascii_case("evenodd") {
                    style.fill_rule = crate::shape::FillRule::EvenOdd;
                } else if value.eq_ignore_ascii_case("nonzero") {
                    style.fill_rule = crate::shape::FillRule::NonZero;
                }
            }
            "stroke-linecap" => match value.to_ascii_lowercase().as_str() {
                "round" => style.linecap = LineCap::Round,
                "square" => style.linecap = LineCap::Square,
                "butt" => style.linecap = LineCap::Flat,
                _ => {}
            },
            "stroke-linejoin" => match value.to_ascii_lowercase().as_str() {
                "round" => style.linejoin = LineJoin::Round,
                "bevel" => style.linejoin = LineJoin::Bevel,
                "miter" => style.linejoin = LineJoin::Miter,
                _ => {}
            },
            "font-size" => {
                if let Some(size) = parse_svg_length(value, style.font_size) {
                    if size > 0.0 {
                        style.font_size = size;
                    }
                }
            }
            "font-family" => {
                let family = value
                    .split(',')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_matches(|c| c == '"' || c == '\'');
                if !family.is_empty() {
                    style.font_family = family.to_string();
                }
            }
            "font-weight" => {
                if value.eq_ignore_ascii_case("bold") {
                    style.font_weight = 700;
                } else if value.eq_ignore_ascii_case("normal") {
                    style.font_weight = 400;
                } else if let Ok(w) = value.parse::<u16>() {
                    style.font_weight = w.clamp(100, 900);
                }
            }
            "font-style" => {
                style.font_italic =
                    value.eq_ignore_ascii_case("italic") || value.eq_ignore_ascii_case("oblique");
            }
            "text-anchor" => {
                style.text_anchor = value.to_ascii_lowercase();
            }
            "display" => {
                if value.eq_ignore_ascii_case("none") {
                    display = false;
                }
            }
            "visibility" => {
                if value.eq_ignore_ascii_case("hidden") || value.eq_ignore_ascii_case("collapse") {
                    visible = false;
                }
            }
            "transform" => transform = Some(parse_svg_mat(value)),
            "clip-path" => {
                if value.eq_ignore_ascii_case("none") {
                    clip_path = None;
                } else if let Some(id) = value
                    .find("url(")
                    .and_then(|s| value[s + 4..].find(')').map(|e| &value[s + 4..s + 4 + e]))
                    .and_then(|t| {
                        t.trim()
                            .trim_matches(|c| c == '\'' || c == '"')
                            .strip_prefix('#')
                    })
                {
                    clip_path = Some(id.to_string());
                }
            }
            "filter" => {
                if !value.eq_ignore_ascii_case("none") {
                    filter = Some(parse_url_ref(value).unwrap_or_else(|| value.to_string()));
                }
            }
            "mask-type" => {
                style.mask_type = Some(value.to_ascii_lowercase());
            }
            "color-interpolation-filters" => {
                style.color_interp_filters = value.to_string();
            }
            "mask" => {
                if value.eq_ignore_ascii_case("none") {
                    mask = None;
                } else if let Some(id) = parse_url_ref(value) {
                    mask = Some(id);
                } else {
                    diagnostics.push(format!(
                        "SVG mask value {value:?} is not a url(#id) reference"
                    ));
                }
            }
            _ => {}
        }
    }
    (
        opacity, display, visible, transform, clip_path, filter, mask,
    )
}

fn compute_svg_style<'a>(
    node: &SvgNode,
    parent: &SvgStyle,
    ancestors: &[&SvgNode],
    rules: &[CssRule],
    diagnostics: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> (
    SvgStyle,
    f32,
    bool,
    Option<SvgMat>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    let mut decls: Vec<(String, String)> = Vec::new();
    // Presentation attributes act like lowest-specificity declarations.
    for (key, value) in &node.attrs {
        if matches!(
            key.as_str(),
            "fill"
                | "stroke"
                | "stroke-width"
                | "fill-opacity"
                | "stroke-opacity"
                | "opacity"
                | "fill-rule"
                | "clip-rule"
                | "stroke-linecap"
                | "stroke-linejoin"
                | "font-size"
                | "font-family"
                | "font-weight"
                | "font-style"
                | "text-anchor"
                | "display"
                | "visibility"
                | "transform"
                | "clip-path"
                | "filter"
                | "mask"
                | "mask-type"
                | "color-interpolation-filters"
                | "color"
        ) {
            decls.push((key.clone(), value.clone()));
        }
    }
    let mut matched: Vec<&CssRule> = rules
        .iter()
        .filter(|rule| selector_parts_match(&rule.parts, node, ancestors))
        .collect();
    matched.sort_by_key(|rule| (rule.specificity, rule.order));
    for rule in matched {
        decls.extend(rule.decls.iter().cloned());
    }
    if let Some(inline) = node.attrs.get("style") {
        decls.extend(parse_decl_list(inline));
    }
    let mut style = parent.clone();
    let (opacity, display, visible, transform, clip_path, filter, mask) =
        apply_svg_decls(&mut style, &decls, diagnostics, errors);
    let hidden = !display || !visible;
    (style, opacity, hidden, transform, clip_path, filter, mask)
}

#[derive(Clone, Debug)]
struct ClipMask {
    width: u32,
    height: u32,
    coverage: Vec<f32>,
}

impl ClipMask {
    fn full(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            coverage: vec![1.0; width as usize * height as usize],
        }
    }

    fn empty(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            coverage: vec![0.0; width as usize * height as usize],
        }
    }

    fn from_alpha(width: u32, height: u32, rgba: &[u8], luminance: bool) -> Self {
        let mut m = Self::empty(width, height);
        for i in 0..(width as usize * height as usize) {
            let idx = i * 4;
            if idx + 4 > rgba.len() {
                break;
            }
            let (r, g, b, a) = (
                rgba[idx] as f32 / 255.0,
                rgba[idx + 1] as f32 / 255.0,
                rgba[idx + 2] as f32 / 255.0,
                rgba[idx + 3] as f32 / 255.0,
            );
            let lum = 0.2125 * r + 0.7154 * g + 0.0721 * b;
            m.coverage[i] = if luminance { lum * a } else { a };
        }
        m
    }

    fn get(&self, x: u32, y: u32) -> f32 {
        if x < self.width && y < self.height {
            self.coverage[(y * self.width + x) as usize]
        } else {
            0.0
        }
    }
}

fn transform_shape_path_full(path: &ShapePath, m: SvgMat) -> ShapePath {
    let needs_flatten = path
        .commands
        .iter()
        .any(|c| matches!(c, PathCommand::Arc { .. } | PathCommand::AngleArc { .. }));
    let mut out = ShapePath::new(m.point(path.start));
    out.fill = path.fill;
    out.fill_gradient = path.fill_gradient.clone();
    out.stroke = path.stroke.map(|mut s| {
        s.width = (s.width * m.scale_factor()).max(0.0);
        s
    });
    out.fill_rule = path.fill_rule;
    if needs_flatten {
        for contour in crate::shape::flatten_path(path) {
            if contour.points.is_empty() {
                continue;
            }
            let first = m.point(contour.points[0]);
            out.commands.push(PathCommand::MoveTo(first));
            for p in contour.points.iter().skip(1) {
                out.commands.push(PathCommand::LineTo(m.point(*p)));
            }
            if contour.closed {
                out.commands.push(PathCommand::Close);
            }
        }
        return out;
    }
    for cmd in &path.commands {
        out.commands.push(match *cmd {
            PathCommand::MoveTo(p) => PathCommand::MoveTo(m.point(p)),
            PathCommand::LineTo(p) => PathCommand::LineTo(m.point(p)),
            PathCommand::CubicTo(a, b, c) => {
                PathCommand::CubicTo(m.point(a), m.point(b), m.point(c))
            }
            PathCommand::Arc { .. } | PathCommand::AngleArc { .. } => unreachable!(),
            PathCommand::Close => PathCommand::Close,
        });
    }
    out
}

fn transform_gradient(g: &crate::color::Gradient, m: SvgMat) -> crate::color::Gradient {
    let scale = m.scale_factor();
    match g {
        crate::color::Gradient::Linear { start, end, stops } => crate::color::Gradient::Linear {
            start: m.point(*start),
            end: m.point(*end),
            stops: stops.clone(),
        },
        crate::color::Gradient::Radial {
            center,
            radius,
            focal,
            ellipse,
            focal_radius,
            stops,
        } => {
            let _ = scale;
            // Compose the existing ellipse linear map E (rotate(angle)
            // * scale(ratio,1)) with the new affine linear part:
            // newE = M_lin * E. Decompose newE back to (ratio, angle) via
            // SVD of its columns, so repeated transforms stay exact.
            let (e00, e01, e10, e11) = match ellipse {
                None => (1.0f32, 0.0f32, 0.0f32, 1.0f32),
                Some((ratio, angle_deg)) => {
                    let (sin, cos) = angle_deg.to_radians().sin_cos();
                    // Rx(angle) * diag(ratio, 1)
                    (cos * ratio, -sin, sin * ratio, cos)
                }
            };
            // M_lin = [[a, c], [b, d]] (SvgMat convention: x' = a*x + c*y)
            let (n00, n01, n10, n11) = (
                m.a * e00 + m.c * e10,
                m.a * e01 + m.c * e11,
                m.b * e00 + m.d * e10,
                m.b * e01 + m.d * e11,
            );
            let (aa, ab, bb) = (
                n00 * n00 + n10 * n10,
                n00 * n01 + n10 * n11,
                n01 * n01 + n11 * n11,
            );
            let tr = aa + bb;
            let disc = ((tr * 0.5) * (tr * 0.5) - (aa * bb - ab * ab))
                .max(0.0)
                .sqrt();
            let maj = (tr * 0.5 + disc).max(1e-10).sqrt();
            let min = (tr * 0.5 - disc).max(1e-10).sqrt();
            let angle_deg = if ab.abs() > 1e-12 || (aa - bb).abs() > 1e-12 {
                0.5 * (2.0 * ab).atan2(aa - bb).to_degrees()
            } else {
                0.0
            };
            let ratio = (maj / min.max(1e-10)).max(1.0);
            let dev_ellipse = if ratio > 1.001 {
                Some((ratio, angle_deg))
            } else {
                None
            };
            crate::color::Gradient::Radial {
                center: m.point(*center),
                radius: (min * radius.abs()).abs().max(1e-4),
                stops: stops.clone(),
                focal: m.point(*focal),
                ellipse: dev_ellipse,
                focal_radius: min * focal_radius.abs(),
            }
        }
    }
}

fn shape_bbox(path: &ShapePath) -> Option<[f32; 4]> {
    let contours = crate::shape::flatten_path(path);
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for c in &contours {
        for p in &c.points {
            min_x = min_x.min(p[0]);
            min_y = min_y.min(p[1]);
            max_x = max_x.max(p[0]);
            max_y = max_y.max(p[1]);
        }
    }
    if !min_x.is_finite() || max_x <= min_x || max_y <= min_y {
        return None;
    }
    Some([min_x, min_y, max_x - min_x, max_y - min_y])
}

fn parse_gradient_stops(
    node: &SvgNode,
    _style: &SvgStyle,
    diagnostics: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> Vec<crate::color::GradientStop> {
    let mut stops = Vec::new();
    for child in &node.children {
        let SvgChild::Element(el) = child else {
            continue;
        };
        if el.name != "stop" {
            continue;
        }
        let mut decls: Vec<(String, String)> = Vec::new();
        for key in ["stop-color", "stop-opacity", "color", "style"] {
            if let Some(v) = el.attrs.get(key) {
                decls.push((key.to_string(), v.clone()));
            }
        }
        let mut color = Color::BLACK;
        let mut opacity = 1.0f32;
        for (k, v) in &decls {
            match k.as_str() {
                "stop-color" => {
                    if let Some(c) = parse_svg_color_attr(v) {
                        color = c;
                    }
                }
                "stop-opacity" => {
                    if let Ok(o) = v.parse::<f32>() {
                        opacity = o.clamp(0.0, 1.0);
                    }
                }
                "style" => {
                    for (k2, v2) in parse_decl_list(v) {
                        match k2.as_str() {
                            "stop-color" => {
                                if let Some(c) = parse_svg_color_attr(&v2) {
                                    color = c;
                                }
                            }
                            "stop-opacity" => {
                                if let Ok(o) = v2.parse::<f32>() {
                                    opacity = o.clamp(0.0, 1.0);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        let _ = (&diagnostics, &errors);
        let offset = el
            .attrs
            .get("offset")
            .and_then(|v| parse_svg_length(v, 1.0))
            .or_else(|| {
                el.attrs.get("style").and_then(|s| {
                    parse_decl_list(s)
                        .into_iter()
                        .find(|(k, _)| k == "offset")
                        .and_then(|(_, v)| parse_svg_length(&v, 1.0))
                })
            })
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        stops.push(crate::color::GradientStop::new(
            offset,
            color.with_alpha(opacity),
        ));
    }
    stops
}

fn resolve_gradient<'a>(
    id: &str,
    bbox: [f32; 4],
    ids: &HashMap<String, &'a SvgNode>,
    style: &SvgStyle,
    diagnostics: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> Option<crate::color::Gradient> {
    let mut node = *ids.get(id)?;
    let mut attrs: HashMap<String, String> = node.attrs.clone();
    let mut stops = parse_gradient_stops(node, style, diagnostics, errors);
    let mut depth = 0;
    while stops.is_empty() && depth < 8 {
        depth += 1;
        let href = attrs
            .get("href")
            .or_else(|| attrs.get("xlink:href"))
            .cloned()?;
        let ref_id = href.trim().trim_start_matches('#');
        node = *ids.get(ref_id)?;
        for (k, v) in &node.attrs {
            attrs.entry(k.clone()).or_insert_with(|| v.clone());
        }
        stops = parse_gradient_stops(node, style, diagnostics, errors);
    }
    if stops.is_empty() {
        return None;
    }
    let fill_alpha = style.fill_opacity;
    let stops: Vec<crate::color::GradientStop> = stops
        .into_iter()
        .map(|s| crate::color::GradientStop::new(s.offset, s.color.with_alpha(fill_alpha)))
        .collect();
    let units = attrs
        .get("gradientunits")
        .map(String::as_str)
        .unwrap_or("objectBoundingBox");
    let object_bbox = !units.eq_ignore_ascii_case("userSpaceOnUse");
    let len = |val: Option<&String>, default: f32, bbox_ref: f32| -> f32 {
        match val {
            Some(v) => {
                parse_svg_length(v, if object_bbox { 1.0 } else { bbox_ref }).unwrap_or(default)
            }
            None => default,
        }
    };
    let map_x = |x: f32| {
        if object_bbox {
            bbox[0] + x * bbox[2]
        } else {
            x
        }
    };
    let map_y = |y: f32| {
        if object_bbox {
            bbox[1] + y * bbox[3]
        } else {
            y
        }
    };
    let grad_mat = attrs
        .get("gradienttransform")
        .map(|v| parse_svg_mat(v))
        .unwrap_or(SvgMat::IDENTITY);
    let g = if node.name == "radialgradient" {
        let cx = len(attrs.get("cx"), 0.5, bbox[2]);
        let cy = len(attrs.get("cy"), 0.5, bbox[3]);
        let r = len(attrs.get("r"), 0.5, bbox[2].max(bbox[3]));
        let fx = len(attrs.get("fx"), cx, bbox[2]);
        let fy = len(attrs.get("fy"), cy, bbox[3]);
        let fr_raw = len(attrs.get("fr"), 0.0, bbox[2]);
        let center0 = [map_x(cx), map_y(cy)];
        let focal0 = [map_x(fx), map_y(fy)];
        let radius0 = if object_bbox { r * bbox[2] } else { r };
        let fr0 = if object_bbox {
            fr_raw * bbox[2]
        } else {
            fr_raw
        };
        let fr = fr0.min(radius0.abs());
        let focal_clamped = {
            let dx = focal0[0] - center0[0];
            let dy = focal0[1] - center0[1];
            let d = (dx * dx + dy * dy).sqrt();
            let lim = radius0.abs();
            if d > lim && d > 1e-6 {
                [center0[0] + dx / d * lim, center0[1] + dy / d * lim]
            } else {
                focal0
            }
        };
        let center = grad_mat.point(center0);
        let focal = grad_mat.point(focal_clamped);
        let (dev_radius, dev_fr, ellipse) = {
            let (aa, ab, bb) = (
                grad_mat.a * grad_mat.a + grad_mat.b * grad_mat.b,
                grad_mat.a * grad_mat.c + grad_mat.b * grad_mat.d,
                grad_mat.c * grad_mat.c + grad_mat.d * grad_mat.d,
            );
            let tr = aa + bb;
            let disc = ((tr * 0.5) * (tr * 0.5) - (aa * bb - ab * ab))
                .max(0.0)
                .sqrt();
            let maj = (tr * 0.5 + disc).max(1e-10).sqrt();
            let min = (tr * 0.5 - disc).max(1e-10).sqrt();
            let angle = if ab.abs() > 1e-12 || (aa - bb).abs() > 1e-12 {
                0.5 * (2.0 * ab).atan2(aa - bb)
            } else {
                0.0
            };
            let ratio = (maj / min.max(1e-10)).max(1.0);
            let ell = if ratio > 1.001 {
                Some((ratio, angle.to_degrees()))
            } else {
                None
            };
            (min * radius0.abs(), min * fr, ell)
        };
        crate::color::Gradient::Radial {
            center,
            radius: dev_radius.abs().max(1e-4),
            stops,
            focal,
            ellipse,
            focal_radius: dev_fr,
        }
    } else {
        let x1 = len(attrs.get("x1"), 0.0, bbox[2]);
        let y1 = len(attrs.get("y1"), 0.0, bbox[3]);
        let x2 = len(attrs.get("x2"), 1.0, bbox[2]);
        let y2 = len(attrs.get("y2"), 0.0, bbox[3]);
        let start = grad_mat.point([map_x(x1), map_y(y1)]);
        let end = grad_mat.point([map_x(x2), map_y(y2)]);
        crate::color::Gradient::Linear { start, end, stops }
    };
    Some(g)
}

enum ResolvedPaint {
    None,
    Solid(Color),
    Gradient(crate::color::Gradient),
}

fn resolve_paint(
    paint: &SvgPaint,
    bbox: [f32; 4],
    ids: &HashMap<String, &SvgNode>,
    style: &SvgStyle,
    opacity: f32,
    is_stroke: bool,
    diagnostics: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> ResolvedPaint {
    match paint {
        SvgPaint::None => ResolvedPaint::None,
        SvgPaint::Color(color) => {
            let alpha = if is_stroke {
                style.stroke_opacity
            } else {
                style.fill_opacity
            };
            let c = color.with_alpha(alpha * opacity);
            if c.a <= 0.0 {
                ResolvedPaint::None
            } else {
                ResolvedPaint::Solid(c)
            }
        }
        SvgPaint::Ref(id) => {
            if let Some(mut g) = resolve_gradient(id, bbox, ids, style, diagnostics, errors) {
                if !is_stroke {
                    // resolve_gradient applied fill-opacity; stroke uses its own.
                } else {
                    // Rescale stop alpha for stroke-opacity instead of fill-opacity.
                    let factor = if style.fill_opacity > 1e-5 {
                        style.stroke_opacity / style.fill_opacity
                    } else {
                        style.stroke_opacity
                    };
                    let apply = |mut stops: Vec<crate::color::GradientStop>| {
                        for s in &mut stops {
                            s.color = s.color.with_alpha(factor * opacity);
                        }
                        stops
                    };
                    g = match g {
                        crate::color::Gradient::Linear { start, end, stops } => {
                            crate::color::Gradient::Linear {
                                start,
                                end,
                                stops: apply(stops),
                            }
                        }
                        crate::color::Gradient::Radial {
                            center,
                            radius,
                            focal,
                            ellipse,
                            focal_radius,
                            stops,
                        } => crate::color::Gradient::Radial {
                            center,
                            radius,
                            focal,
                            ellipse,
                            focal_radius,
                            stops: apply(stops),
                        },
                    };
                }
                if !is_stroke {
                    let apply = |mut stops: Vec<crate::color::GradientStop>| {
                        for s in &mut stops {
                            s.color = s.color.with_alpha(opacity);
                        }
                        stops
                    };
                    g = match g {
                        crate::color::Gradient::Linear { start, end, stops } => {
                            crate::color::Gradient::Linear {
                                start,
                                end,
                                stops: apply(stops),
                            }
                        }
                        crate::color::Gradient::Radial {
                            center,
                            radius,
                            focal,
                            ellipse,
                            focal_radius,
                            stops,
                        } => crate::color::Gradient::Radial {
                            center,
                            radius,
                            focal,
                            ellipse,
                            focal_radius,
                            stops: apply(stops),
                        },
                    };
                }
                ResolvedPaint::Gradient(g)
            } else {
                let msg = format!("SVG paint reference #{id} could not be resolved");
                diagnostics.push(msg.clone());
                errors.push(msg);
                ResolvedPaint::None
            }
        }
    }
}

fn sample_gradient_image(g: &crate::color::Gradient, p: [f32; 2]) -> Color {
    match g {
        crate::color::Gradient::Linear { start, end, .. } => {
            let dx = end[0] - start[0];
            let dy = end[1] - start[1];
            let denom = dx * dx + dy * dy;
            let t = if denom <= 1e-8 {
                0.0
            } else {
                ((p[0] - start[0]) * dx + (p[1] - start[1]) * dy) / denom
            };
            g.sample(t)
        }
        crate::color::Gradient::Radial { .. } => g.sample(g.radial_t(p)),
    }
}

fn node_shape_path(node: &SvgNode) -> Option<ShapePath> {
    match node.name.as_str() {
        "rect" => {
            let x = parse_svg_number(node.attrs.get("x").map(String::as_str)).unwrap_or(0.0);
            let y = parse_svg_number(node.attrs.get("y").map(String::as_str)).unwrap_or(0.0);
            let w = parse_svg_number(node.attrs.get("width").map(String::as_str)).unwrap_or(0.0);
            let h = parse_svg_number(node.attrs.get("height").map(String::as_str)).unwrap_or(0.0);
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            let rx = parse_svg_number(node.attrs.get("rx").map(String::as_str))
                .or_else(|| parse_svg_number(node.attrs.get("ry").map(String::as_str)))
                .unwrap_or(0.0)
                .min(w * 0.5)
                .max(0.0);
            let ry = parse_svg_number(node.attrs.get("ry").map(String::as_str))
                .or_else(|| parse_svg_number(node.attrs.get("rx").map(String::as_str)))
                .unwrap_or(0.0)
                .min(h * 0.5)
                .max(0.0);
            if rx > 0.0 || ry > 0.0 {
                let mut path = ShapePath::new([x + rx, y]);
                path.commands.push(PathCommand::LineTo([x + w - rx, y]));
                path.commands.push(PathCommand::AngleArc {
                    center: [x + w - rx, y + ry],
                    rx,
                    ry,
                    start_deg: -90.0,
                    sweep_deg: 90.0,
                });
                path.commands.push(PathCommand::LineTo([x + w, y + h - ry]));
                path.commands.push(PathCommand::AngleArc {
                    center: [x + w - rx, y + h - ry],
                    rx,
                    ry,
                    start_deg: 0.0,
                    sweep_deg: 90.0,
                });
                path.commands.push(PathCommand::LineTo([x + rx, y + h]));
                path.commands.push(PathCommand::AngleArc {
                    center: [x + rx, y + h - ry],
                    rx,
                    ry,
                    start_deg: 90.0,
                    sweep_deg: 90.0,
                });
                path.commands.push(PathCommand::LineTo([x, y + ry]));
                path.commands.push(PathCommand::AngleArc {
                    center: [x + rx, y + ry],
                    rx,
                    ry,
                    start_deg: 180.0,
                    sweep_deg: 90.0,
                });
                path.commands.push(PathCommand::Close);
                Some(path)
            } else {
                let mut path = ShapePath::new([x, y]);
                path.commands.push(PathCommand::LineTo([x + w, y]));
                path.commands.push(PathCommand::LineTo([x + w, y + h]));
                path.commands.push(PathCommand::LineTo([x, y + h]));
                path.commands.push(PathCommand::Close);
                Some(path)
            }
        }
        "circle" | "ellipse" => {
            let cx = parse_svg_number(node.attrs.get("cx").map(String::as_str)).unwrap_or(0.0);
            let cy = parse_svg_number(node.attrs.get("cy").map(String::as_str)).unwrap_or(0.0);
            let mut rx = parse_svg_number(node.attrs.get("r").map(String::as_str)).unwrap_or(0.0);
            let mut ry = rx;
            if node.name == "ellipse" {
                rx = parse_svg_number(node.attrs.get("rx").map(String::as_str)).unwrap_or(0.0);
                ry = parse_svg_number(node.attrs.get("ry").map(String::as_str)).unwrap_or(0.0);
            }
            if rx <= 0.0 || ry <= 0.0 {
                return None;
            }
            let mut path = ShapePath::new([cx + rx, cy]);
            path.commands.push(PathCommand::AngleArc {
                center: [cx, cy],
                rx,
                ry,
                start_deg: 0.0,
                sweep_deg: 360.0,
            });
            path.commands.push(PathCommand::Close);
            Some(path)
        }
        "line" => {
            let x1 = parse_svg_number(node.attrs.get("x1").map(String::as_str)).unwrap_or(0.0);
            let y1 = parse_svg_number(node.attrs.get("y1").map(String::as_str)).unwrap_or(0.0);
            let x2 = parse_svg_number(node.attrs.get("x2").map(String::as_str)).unwrap_or(0.0);
            let y2 = parse_svg_number(node.attrs.get("y2").map(String::as_str)).unwrap_or(0.0);
            Some(ShapePath::new([x1, y1]).line_to([x2, y2]))
        }
        "path" => {
            let d = node.attrs.get("d")?;
            let commands = parse_svg_path(d);
            let start = commands
                .iter()
                .find_map(|cmd| match cmd {
                    PathCommand::MoveTo(p) => Some(*p),
                    _ => None,
                })
                .unwrap_or([0.0, 0.0]);
            let mut path = ShapePath::new(start);
            path.commands = commands;
            Some(path)
        }
        "polygon" | "polyline" => {
            let points = node.attrs.get("points")?;
            let nums: Vec<f32> = points
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter(|s| !s.is_empty())
                .filter_map(|s| s.parse::<f32>().ok())
                .collect();
            if nums.len() < 4 {
                return None;
            }
            let mut path = ShapePath::new([nums[0], nums[1]]);
            for pair in nums[2..].chunks_exact(2) {
                path.commands.push(PathCommand::LineTo([pair[0], pair[1]]));
            }
            if node.name == "polygon" {
                path.commands.push(PathCommand::Close);
            }
            Some(path)
        }
        _ => None,
    }
}

fn clip_contours(
    id: &str,
    ctm: SvgMat,
    ids: &HashMap<String, &SvgNode>,
    rules: &[CssRule],
    diagnostics: &mut Vec<String>,
    errors: &mut Vec<String>,
    depth: usize,
) -> Vec<Vec<[f32; 2]>> {
    let mut contours = Vec::new();
    if depth > 8 {
        return contours;
    }
    let Some(node) = ids.get(id) else {
        return contours;
    };
    let mut style = SvgStyle::default();
    let mut stack: Vec<SvgStyle> = Vec::new();
    collect_clip_node(
        node,
        ctm,
        ids,
        rules,
        &mut style,
        &mut contours,
        &mut stack,
        diagnostics,
        errors,
        depth,
    );
    contours
}

#[allow(clippy::too_many_arguments)]
fn collect_clip_node(
    node: &SvgNode,
    ctm: SvgMat,
    ids: &HashMap<String, &SvgNode>,
    rules: &[CssRule],
    parent_style: &mut SvgStyle,
    contours: &mut Vec<Vec<[f32; 2]>>,
    style_stack: &mut Vec<SvgStyle>,
    diagnostics: &mut Vec<String>,
    errors: &mut Vec<String>,
    depth: usize,
) {
    if depth > 16 {
        return;
    }
    let mut decls: Vec<(String, String)> = node
        .attrs
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut matched: Vec<&CssRule> = rules
        .iter()
        .filter(|r| r.parts.len() == 1 && simple_selector_matches(node, &r.parts[0]))
        .collect();
    matched.sort_by_key(|r| (r.specificity, r.order));
    for rule in matched {
        decls.extend(rule.decls.iter().cloned());
    }
    if let Some(inline) = node.attrs.get("style") {
        decls.extend(parse_decl_list(inline));
    }
    let mut style = parent_style.clone();
    let (_op, _disp, _vis, transform, _clip, _filter, _mask) =
        apply_svg_decls(&mut style, &decls, diagnostics, errors);
    let local = transform.unwrap_or(SvgMat::IDENTITY);
    let ctm = ctm.pre_concat(local);
    match node.name.as_str() {
        "g" => {
            style_stack.push(parent_style.clone());
            let mut child_parent = style.clone();
            for child in &node.children {
                if let SvgChild::Element(el) = child {
                    let mut st = child_parent.clone();
                    collect_clip_node(
                        el,
                        ctm,
                        ids,
                        rules,
                        &mut st,
                        contours,
                        style_stack,
                        diagnostics,
                        errors,
                        depth + 1,
                    );
                }
            }
            let _ = &mut child_parent;
            style_stack.pop();
        }
        "use" => {
            if let Some(href) = node
                .attrs
                .get("href")
                .or_else(|| node.attrs.get("xlink:href"))
            {
                if let Some(id) = href.trim().strip_prefix('#') {
                    if let Some(target) = ids.get(id) {
                        let x = parse_svg_number(node.attrs.get("x").map(String::as_str))
                            .unwrap_or(0.0);
                        let y = parse_svg_number(node.attrs.get("y").map(String::as_str))
                            .unwrap_or(0.0);
                        let ctm = ctm.pre_concat(SvgMat::translate(x, y));
                        let mut st = style.clone();
                        collect_clip_node(
                            target,
                            ctm,
                            ids,
                            rules,
                            &mut st,
                            contours,
                            style_stack,
                            diagnostics,
                            errors,
                            depth + 1,
                        );
                    }
                }
            }
        }
        "rect" | "circle" | "ellipse" | "polygon" | "polyline" | "line" | "path" => {
            if let Some(path) = node_shape_path(node) {
                let transformed = transform_shape_path_full(&path, ctm);
                for contour in crate::shape::flatten_path(&transformed) {
                    if contour.points.len() >= 3 || node.name == "line" {
                        contours.push(contour.points);
                    }
                }
            }
        }
        _ => {
            for child in &node.children {
                if let SvgChild::Element(el) = child {
                    let mut st = style.clone();
                    collect_clip_node(
                        el,
                        ctm,
                        ids,
                        rules,
                        &mut st,
                        contours,
                        style_stack,
                        diagnostics,
                        errors,
                        depth + 1,
                    );
                }
            }
        }
    }
}

fn build_clip_mask(
    width: u32,
    height: u32,
    contours: &[Vec<[f32; 2]>],
    base: Option<&ClipMask>,
) -> ClipMask {
    let mut mask = ClipMask {
        width,
        height,
        coverage: vec![0.0; width as usize * height as usize],
    };
    let rule = crate::shape::FillRule::NonZero;
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for c in contours {
        for p in c {
            min_x = min_x.min(p[0]);
            min_y = min_y.min(p[1]);
            max_x = max_x.max(p[0]);
            max_y = max_y.max(p[1]);
        }
    }
    if !min_x.is_finite() {
        if let Some(base) = base {
            mask.coverage.fill(0.0);
            let _ = base;
        }
        return mask;
    }
    let x0 = (min_x.floor() as i64).clamp(0, width as i64) as u32;
    let y0 = (min_y.floor() as i64).clamp(0, height as i64) as u32;
    let x1 = (max_x.ceil() as i64).clamp(0, width as i64) as u32;
    let y1 = (max_y.ceil() as i64).clamp(0, height as i64) as u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let mut hits = 0u32;
            for sy in 0..2 {
                for sx in 0..2 {
                    let px = x as f32 + (sx as f32 + 0.5) * 0.5;
                    let py = y as f32 + (sy as f32 + 0.5) * 0.5;
                    if point_in_svg_contours(px, py, contours, rule) {
                        hits += 1;
                    }
                }
            }
            let mut cov = hits as f32 / 4.0;
            if let Some(base) = base {
                cov *= base.get(x, y);
            }
            // Clip regions outside explicit contours may still be filled if
            // we did not scan them; base intersection should hide them.
            mask.coverage[(y * width + x) as usize] = cov;
        }
    }
    if base.is_some() {
        // Pixels outside the clip contour bounding box are clipped out; the
        // loop above already leaves them at zero.
    }
    mask
}

fn point_in_svg_contours(
    x: f32,
    y: f32,
    contours: &[Vec<[f32; 2]>],
    rule: crate::shape::FillRule,
) -> bool {
    let mut winding = 0i32;
    let mut crossings = 0i32;
    for contour in contours {
        if contour.len() < 3 {
            // Lines in a clip path have no area.
            continue;
        }
        for i in 0..contour.len() {
            let a = contour[i];
            let b = contour[(i + 1) % contour.len()];
            if (a[1] <= y && b[1] > y) || (b[1] <= y && a[1] > y) {
                let t = (y - a[1]) / (b[1] - a[1]);
                let ix = a[0] + t * (b[0] - a[0]);
                if ix > x {
                    crossings += 1;
                    if b[1] > a[1] {
                        winding += 1;
                    } else {
                        winding -= 1;
                    }
                }
            }
        }
    }
    match rule {
        crate::shape::FillRule::EvenOdd => crossings % 2 != 0,
        _ => winding != 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_svg_text(
    node: &SvgNode,
    style: &SvgStyle,
    ctm: SvgMat,
    opacity: f32,
    fill_paint: &SvgPaint,
    bbox: [f32; 4],
    ids: &HashMap<String, &SvgNode>,
    width: u32,
    height: u32,
    rgba: &mut [u8],
    clip: Option<&ClipMask>,
    fonts: &mut crate::text::FontStore,
    diagnostics: &mut Vec<String>,
    errors: &mut Vec<String>,
) {
    let mut text = String::new();
    fn gather_text(node: &SvgNode, out: &mut String) {
        for child in &node.children {
            match child {
                SvgChild::Text(t) => out.push_str(t),
                SvgChild::Element(el) => gather_text(el, out),
            }
        }
    }
    gather_text(node, &mut text);
    let text = text
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'");

    let x = parse_svg_number(node.attrs.get("x").map(String::as_str)).unwrap_or(0.0);
    let y = parse_svg_number(node.attrs.get("y").map(String::as_str)).unwrap_or(0.0);
    let anchor = style.text_anchor.as_str();
    let ts = crate::text::TextStyle::new(style.font_size.max(1.0))
        .family(style.font_family.clone())
        .weight(style.font_weight)
        .italic(style.font_italic);
    let layout = fonts.layout(&ts, &text);
    if layout.glyphs.is_empty() {
        return;
    }
    let x_offset = match anchor {
        "middle" => -layout.width * 0.5,
        "end" => -layout.width,
        _ => 0.0,
    };
    let ascent = layout
        .metrics
        .map(|m| m.ascent)
        .unwrap_or(style.font_size * 0.8);
    let paint = resolve_paint(
        fill_paint,
        bbox,
        ids,
        style,
        opacity,
        false,
        diagnostics,
        errors,
    );
    if matches!(paint, ResolvedPaint::None) {
        return;
    }
    let rotated = !ctm.is_translation_scale();
    let scale = ctm.scale_factor();
    let device_size = (style.font_size * scale).max(1.0);
    let _ = diagnostics;
    for glyph in &layout.glyphs {
        let size = if glyph.font_size > 0.0 {
            glyph.font_size * scale
        } else {
            device_size
        };
        let local_pen = [x + x_offset + glyph.x, y + glyph.y - ascent];
        let device_pen = ctm.point(local_pen);
        let Some(bitmap) = crate::text::rasterize_glyph(
            fonts,
            glyph.font,
            glyph.glyph_id,
            size,
            [0.0, 0.0],
            glyph.advance,
        ) else {
            continue;
        };
        let base_x = device_pen[0] + bitmap.left as f32;
        let base_y = device_pen[1] - bitmap.top as f32;
        let color = match &paint {
            ResolvedPaint::Solid(c) => *c,
            ResolvedPaint::Gradient(g) => {
                let p = [base_x, base_y + bitmap.height as f32 * 0.5];
                sample_gradient_image(g, p)
            }
            ResolvedPaint::None => continue,
        };
        let alpha = color.a;
        if !rotated {
            for gy in 0..bitmap.height {
                for gx in 0..bitmap.width {
                    let cov = bitmap.alpha[(gy * bitmap.width + gx) as usize] as f32 / 255.0;
                    if cov <= 0.0 {
                        continue;
                    }
                    let px = base_x.round() as i32 + gx as i32;
                    let py = base_y.round() as i32 + gy as i32;
                    if px < 0 || py < 0 || px >= width as i32 || py >= height as i32 {
                        continue;
                    }
                    let ux = px as u32;
                    let uy = py as u32;
                    let clip_cov = clip.map(|m| m.get(ux, uy)).unwrap_or(1.0);
                    let a = alpha * cov * clip_cov;
                    if a <= 0.0 {
                        continue;
                    }
                    let idx = ((uy * width + ux) * 4) as usize;
                    blend_rgba_pixel(&mut rgba[idx..idx + 4], color, a);
                }
            }
        } else {
            // Rotated/skewed: warp the axis-aligned glyph bitmap through
            // the CTM with inverse mapping + bilinear sampling, so the
            // glyph is drawn at its true orientation (no diagnostic).
            // Bitmap pixel (gx,gy) covers the unit square whose origin in
            // *unrotated device space* is (base_x+gx, base_y+gy); map the
            // whole bitmap through ctm about device_pen.
            let (bw, bh) = (bitmap.width as f32, bitmap.height as f32);
            let corners = [
                [base_x, base_y],
                [base_x + bw, base_y],
                [base_x + bw, base_y + bh],
                [base_x, base_y + bh],
            ];
            let dev_corners: Vec<[f32; 2]> = corners
                .iter()
                .map(|c| {
                    // Bitmap offsets are in unrotated device units; the
                    // bitmap was rasterized at device_size (uniform
                    // scale_factor), so only the rotation/skew part of
                    // the CTM linear map applies to offsets.
                    let lin = ctm.linear();
                    let rel = [c[0] - device_pen[0], c[1] - device_pen[1]];
                    let t = lin.point(rel);
                    [device_pen[0] + t[0], device_pen[1] + t[1]]
                })
                .collect();
            let (mut minx, mut miny, mut maxx, mut maxy) = (
                f32::INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
            );
            for c in &dev_corners {
                minx = minx.min(c[0]);
                miny = miny.min(c[1]);
                maxx = maxx.max(c[0]);
                maxy = maxy.max(c[1]);
            }
            let x0 = minx.floor().max(0.0) as i32;
            let y0 = miny.floor().max(0.0) as i32;
            let x1 = maxx.ceil().min(width as f32) as i32;
            let y1 = maxy.ceil().min(height as f32) as i32;
            let lin = ctm.linear();
            let Some(inv) = lin.inverse() else { continue };
            let sample_bilinear = |u: f32, v: f32| -> f32 {
                if u < 0.0 || v < 0.0 || u >= bw - 1e-4 || v >= bh - 1e-4 {
                    // Edge: nearest texel if inside, else 0.
                    if u >= 0.0 && v >= 0.0 && u < bw && v < bh {
                        let ix = u.floor() as u32;
                        let iy = v.floor() as u32;
                        return bitmap.alpha[(iy * bitmap.width + ix) as usize] as f32 / 255.0;
                    }
                    return 0.0;
                }
                let ix = u.floor() as u32;
                let iy = v.floor() as u32;
                let fx = u - ix as f32;
                let fy = v - iy as f32;
                let g = |x: u32, y: u32| -> f32 {
                    bitmap.alpha[(y * bitmap.width + x) as usize] as f32 / 255.0
                };
                let v00 = g(ix, iy);
                let v10 = g((ix + 1).min(bitmap.width - 1), iy);
                let v01 = g(ix, (iy + 1).min(bitmap.height - 1));
                let v11 = g(
                    (ix + 1).min(bitmap.width - 1),
                    (iy + 1).min(bitmap.height - 1),
                );
                v00 * (1.0 - fx) * (1.0 - fy)
                    + v10 * fx * (1.0 - fy)
                    + v01 * (1.0 - fx) * fy
                    + v11 * fx * fy
            };
            for py in y0..y1 {
                for px in x0..x1 {
                    let center = [px as f32 + 0.5, py as f32 + 0.5];
                    let rel = [center[0] - device_pen[0], center[1] - device_pen[1]];
                    let un = inv.point(rel);
                    // Back to bitmap coordinates: un is offset in unrotated
                    // device space from the pen; bitmap origin is at
                    // (bitmap.left, -bitmap.top) relative to pen in
                    // unrotated space.
                    let u = un[0] - bitmap.left as f32;
                    let v = un[1] + bitmap.top as f32;
                    let cov = sample_bilinear(u, v);
                    if cov <= 0.0 {
                        continue;
                    }
                    let clip_cov = clip.map(|m| m.get(px as u32, py as u32)).unwrap_or(1.0);
                    let a = alpha * cov * clip_cov;
                    if a <= 0.0 {
                        continue;
                    }
                    let c = match &paint {
                        ResolvedPaint::Gradient(g) => sample_gradient_image(g, center),
                        _ => color,
                    };
                    let idx = ((py as u32 * width + px as u32) * 4) as usize;
                    blend_rgba_pixel(&mut rgba[idx..idx + 4], c, a);
                }
            }
        }
    }
}

#[inline]
fn blend_rgba_pixel(dst: &mut [u8], src: Color, alpha: f32) {
    // Branchless-ish Porter-Duff "over" with FMA accumulation; same
    // rounding as the reference ((x*255).round()).
    let sa = (src.a * alpha).clamp(0.0, 1.0);
    if sa <= 0.0 {
        return;
    }
    let inv_sa = 1.0 - sa;
    let da = dst[3] as f32 * (1.0 / 255.0);
    let out_a = sa.mul_add(1.0, da * inv_sa);
    if out_a <= 1e-6 {
        return;
    }
    let inv255 = 1.0 / 255.0;
    let dr = dst[0] as f32 * inv255;
    let dg = dst[1] as f32 * inv255;
    let db = dst[2] as f32 * inv255;
    let scale = da * inv_sa;
    let sr = src.r.clamp(0.0, 1.0);
    let sg = src.g.clamp(0.0, 1.0);
    let sb = src.b.clamp(0.0, 1.0);
    // premultiplied numerator, single division by out_a per channel
    let nr = sr.mul_add(sa, dr * scale);
    let ng = sg.mul_add(sa, dg * scale);
    let nb = sb.mul_add(sa, db * scale);
    dst[0] = ((nr / out_a).clamp(0.0, 1.0) * 255.0).round() as u8;
    dst[1] = ((ng / out_a).clamp(0.0, 1.0) * 255.0).round() as u8;
    dst[2] = ((nb / out_a).clamp(0.0, 1.0) * 255.0).round() as u8;
    dst[3] = (out_a.clamp(0.0, 1.0) * 255.0).round() as u8;
}

/// Blends a solid color over a span of RGBA pixels (SVG fill fast path).
/// Identical math to [`blend_rgba_pixel`] applied per pixel.
#[allow(dead_code)]
fn blend_rgba_span(dst: &mut [u8], src: Color, alpha: f32) {
    if dst.len() < 4 {
        return;
    }
    let sa = (src.a * alpha).clamp(0.0, 1.0);
    if sa <= 0.0 {
        return;
    }
    for px in dst.chunks_exact_mut(4) {
        blend_rgba_pixel(px, src, alpha);
    }
}

// ---------------------------------------------------------------------------
// Mip downsample kernel (exact integer averages, SIMD-packed loads).
// ---------------------------------------------------------------------------

#[inline]
fn avg4_packed(a: u32, b: u32, c: u32, d: u32, count: u32) -> [u8; 4] {
    // Packed RGBA u32 -> per-channel sums (exact, no overflow: max 4*255).
    let s0 = (a & 0xff) + (b & 0xff) + (c & 0xff) + (d & 0xff);
    let s1 = ((a >> 8) & 0xff) + ((b >> 8) & 0xff) + ((c >> 8) & 0xff) + ((d >> 8) & 0xff);
    let s2 = ((a >> 16) & 0xff) + ((b >> 16) & 0xff) + ((c >> 16) & 0xff) + ((d >> 16) & 0xff);
    let s3 = ((a >> 24) & 0xff) + ((b >> 24) & 0xff) + ((c >> 24) & 0xff) + ((d >> 24) & 0xff);
    // Truncating division exactly as the reference.
    let cnt = count.max(1);
    [
        (s0 / cnt) as u8,
        (s1 / cnt) as u8,
        (s2 / cnt) as u8,
        (s3 / cnt) as u8,
    ]
}

fn load_packed(rgba: &[u8], idx: usize) -> u32 {
    if idx + 4 <= rgba.len() {
        u32::from_le_bytes([rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]])
    } else {
        0
    }
}

fn rasterize_svg_fill(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    contours: &[Vec<[f32; 2]>],
    rule: crate::shape::FillRule,
    paint: &ResolvedPaint,
    clip: &ClipMask,
) {
    if matches!(paint, ResolvedPaint::None) || contours.is_empty() {
        return;
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for contour in contours {
        for p in contour {
            min_x = min_x.min(p[0]);
            min_y = min_y.min(p[1]);
            max_x = max_x.max(p[0]);
            max_y = max_y.max(p[1]);
        }
    }
    if !min_x.is_finite() {
        return;
    }
    let x0 = (min_x.floor() as i64).clamp(0, width as i64) as u32;
    let y0 = (min_y.floor() as i64).clamp(0, height as i64) as u32;
    let x1 = (max_x.ceil() as i64).clamp(0, width as i64) as u32;
    let y1 = (max_y.ceil() as i64).clamp(0, height as i64) as u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let mut hits = 0u32;
            for sy in 0..2 {
                for sx in 0..2 {
                    let px = x as f32 + (sx as f32 + 0.5) * 0.5;
                    let py = y as f32 + (sy as f32 + 0.5) * 0.5;
                    if point_in_svg_contours(px, py, contours, rule) {
                        hits += 1;
                    }
                }
            }
            if hits == 0 {
                continue;
            }
            let clip_cov = clip.get(x, y);
            if clip_cov <= 0.0 {
                continue;
            }
            let coverage = (hits as f32 / 4.0) * clip_cov;
            let center = [x as f32 + 0.5, y as f32 + 0.5];
            let color = match paint {
                ResolvedPaint::Solid(c) => *c,
                ResolvedPaint::Gradient(g) => sample_gradient_image(g, center),
                ResolvedPaint::None => continue,
            };
            let idx = ((y * width + x) * 4) as usize;
            blend_rgba_pixel(&mut rgba[idx..idx + 4], color, coverage);
        }
    }
}

fn rasterize_triangle_clipped(
    dst: &mut [u8],
    width: u32,
    height: u32,
    tri: &[crate::shape::TriVertex],
    clip: Option<&ClipMask>,
) {
    if tri.len() < 3 {
        return;
    }
    let [a, b, c] = [tri[0].position, tri[1].position, tri[2].position];
    let min_x = a[0].min(b[0]).min(c[0]).floor().max(0.0) as i32;
    let min_y = a[1].min(b[1]).min(c[1]).floor().max(0.0) as i32;
    let max_x = (a[0].max(b[0]).max(c[0]).ceil() as i32).min(width as i32 - 1);
    let max_y = (a[1].max(b[1]).max(c[1]).ceil() as i32).min(height as i32 - 1);
    let edge = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| -> f32 {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let area = edge(a, b, c);
    if area.abs() <= 1e-6 {
        return;
    }
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let mut inside = 0u32;
            let mut color = [0.0f32; 4];
            for sy in 0..2 {
                for sx in 0..2 {
                    let p = [
                        x as f32 + (sx as f32 + 0.5) * 0.5,
                        y as f32 + (sy as f32 + 0.5) * 0.5,
                    ];
                    let w0 = edge(b, c, p) / area;
                    let w1 = edge(c, a, p) / area;
                    let w2 = edge(a, b, p) / area;
                    if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                        continue;
                    }
                    inside += 1;
                    for i in 0..4 {
                        color[i] +=
                            tri[0].color[i] * w0 + tri[1].color[i] * w1 + tri[2].color[i] * w2;
                    }
                }
            }
            if inside == 0 {
                continue;
            }
            for c in &mut color {
                *c /= inside as f32;
            }
            let src = Color::new(
                color[0].clamp(0.0, 1.0),
                color[1].clamp(0.0, 1.0),
                color[2].clamp(0.0, 1.0),
                color[3].clamp(0.0, 1.0),
            );
            if src.a <= 0.0 {
                continue;
            }
            let clip_cov = clip.map(|m| m.get(x as u32, y as u32)).unwrap_or(1.0);
            let coverage = (inside as f32 / 4.0) * clip_cov;
            if coverage <= 0.0 {
                continue;
            }
            let idx = ((y as u32 * width + x as u32) * 4) as usize;
            blend_rgba_pixel(&mut dst[idx..idx + 4], src, coverage);
        }
    }
}

fn decode_svg_text_internal(
    text: &str,
    forced_width: Option<u32>,
    forced_height: Option<u32>,
    limits: &ImageDecodeLimits,
) -> Result<(ImageData, Vec<String>, Vec<String>), ImageError> {
    let root = parse_svg_xml(text)?;
    if root.name != "svg" {
        return Err(ImageError::new("SVG document contains no <svg> element"));
    }
    let mut rules = Vec::new();
    collect_style_rules(&root, &mut rules);
    let mut ids: HashMap<String, &SvgNode> = HashMap::new();
    collect_ids(&root, &mut ids);

    let attr_w = parse_svg_number(root.attrs.get("width").map(String::as_str));
    let attr_h = parse_svg_number(root.attrs.get("height").map(String::as_str));
    let view_box = root.attrs.get("viewbox").map(|v| {
        v.split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f32>().ok())
            .collect::<Vec<f32>>()
    });
    let (vx, vy, vw, vh) = match view_box.as_ref() {
        Some(vb) if vb.len() >= 4 && vb[2] > 0.0 && vb[3] > 0.0 => (vb[0], vb[1], vb[2], vb[3]),
        _ => (
            0.0,
            0.0,
            attr_w.unwrap_or(100.0).max(1.0),
            attr_h.unwrap_or(100.0).max(1.0),
        ),
    };
    let natural_w = forced_width
        .map(|w| w as f32)
        .or(attr_w)
        .unwrap_or(vw)
        .max(1.0);
    let natural_h = forced_height
        .map(|h| h as f32)
        .or(attr_h)
        .unwrap_or(vh)
        .max(1.0);
    let base_w = natural_w.round().max(1.0) as u32;
    let base_h = natural_h.round().max(1.0) as u32;
    check_svg_or_image_limits(base_w, base_h, limits)?;
    let (mut out_w, mut out_h) = (base_w, base_h);
    if let Some((max_w, max_h)) = limits.downscale_max {
        let (max_w, max_h) = (max_w.max(1), max_h.max(1));
        if out_w > max_w || out_h > max_h {
            let scale = (max_w as f64 / out_w as f64).min(max_h as f64 / out_h as f64);
            out_w = ((out_w as f64 * scale).round() as u32).max(1);
            out_h = ((out_h as f64 * scale).round() as u32).max(1);
        }
    }
    let par = root
        .attrs
        .get("preserveaspectratio")
        .map(String::as_str)
        .unwrap_or("xMidYMid meet");
    let root_ctm = viewbox_to_rect(
        par,
        [vx, vy, vw, vh],
        [0.0, 0.0, out_w as f32, out_h as f32],
    );
    let mut diagnostics: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut rgba = vec![0u8; (out_w as usize) * (out_h as usize) * 4];
    let mut fonts = crate::text::FontStore::new();
    let defaults = SvgStyle::default();
    let (
        root_style,
        root_opacity,
        root_hidden,
        root_transform,
        root_clip_path,
        root_filter,
        root_mask,
    ) = compute_svg_style(&root, &defaults, &[], &rules, &mut diagnostics, &mut errors);
    if root_filter.is_some() || root_mask.is_some() {
        diagnostics.push("SVG filter/mask on the root <svg> element is not applied".to_string());
    }
    if root_hidden {
        return Ok((
            ImageData {
                width: out_w,
                height: out_h,
                rgba: Arc::from(rgba.into_boxed_slice()),
            },
            diagnostics,
            errors,
        ));
    }
    let root_ctm = root_ctm.pre_concat(root_transform.unwrap_or(SvgMat::IDENTITY));
    let mut clip = ClipMask::full(out_w, out_h);
    if let Some(clip_id) = root_clip_path {
        let contours = clip_contours(
            &clip_id,
            root_ctm,
            &ids,
            &rules,
            &mut diagnostics,
            &mut errors,
            0,
        );
        clip = build_clip_mask(out_w, out_h, &contours, Some(&clip));
    }
    let mut ancestors: Vec<&SvgNode> = vec![&root];
    for child in &root.children {
        if let SvgChild::Element(el) = child {
            render_svg_node(
                el,
                &root_style,
                &mut ancestors,
                &rules,
                &ids,
                root_ctm,
                root_opacity,
                &clip,
                out_w,
                out_h,
                &mut rgba,
                &mut fonts,
                &mut diagnostics,
                &mut errors,
                1,
            );
        }
    }
    ancestors.pop();
    if std::env::var("KANI_SVG_DIAGNOSTICS").is_ok() && !diagnostics.is_empty() {
        for d in &diagnostics {
            eprintln!("kani-render svg: {d}");
        }
    }
    Ok((
        ImageData {
            width: out_w,
            height: out_h,
            rgba: Arc::from(rgba.into_boxed_slice()),
        },
        diagnostics,
        errors,
    ))
}

fn viewbox_to_rect(par: &str, vb: [f32; 4], rect: [f32; 4]) -> SvgMat {
    let [vx, vy, vw, vh] = vb;
    let [rx, ry, rw, rh] = rect;
    let mut align = par.trim();
    let mut slice = false;
    if let Some(pos) = align.rfind("slice") {
        let _ = pos;
        slice = true;
        align = align[..align.len() - 5].trim();
    } else if let Some(pos) = align.rfind("meet") {
        let _ = pos;
        align = align[..align.len() - 4].trim();
    }
    if align.eq_ignore_ascii_case("none") {
        let sx = rw / vw.max(1e-5);
        let sy = rh / vh.max(1e-5);
        return SvgMat {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            e: rx - vx * sx,
            f: ry - vy * sy,
        };
    }
    let sx = rw / vw.max(1e-5);
    let sy = rh / vh.max(1e-5);
    let s = if slice { sx.max(sy) } else { sx.min(sy) };
    let align = align.to_ascii_lowercase();
    let fx = if align.contains("xmin") {
        0.0
    } else if align.contains("xmax") {
        1.0
    } else {
        0.5
    };
    let fy = if align.contains("ymin") {
        0.0
    } else if align.contains("ymax") {
        1.0
    } else {
        0.5
    };
    let tx = rx + (rw - vw * s) * fx - vx * s;
    let ty = ry + (rh - vh * s) * fy - vy * s;
    SvgMat {
        a: s,
        b: 0.0,
        c: 0.0,
        d: s,
        e: tx,
        f: ty,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_svg_node<'a>(
    node: &'a SvgNode,
    parent_style: &SvgStyle,
    ancestors: &mut Vec<&'a SvgNode>,
    rules: &[CssRule],
    ids: &HashMap<String, &'a SvgNode>,
    ctm: SvgMat,
    opacity: f32,
    parent_clip: &ClipMask,
    width: u32,
    height: u32,
    rgba: &mut [u8],
    fonts: &mut crate::text::FontStore,
    diagnostics: &mut Vec<String>,
    errors: &mut Vec<String>,
    depth: usize,
) {
    render_svg_node_inner(
        node,
        parent_style,
        ancestors,
        rules,
        ids,
        ctm,
        opacity,
        parent_clip,
        width,
        height,
        rgba,
        fonts,
        diagnostics,
        errors,
        depth,
        false,
    );
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_lines)]
fn render_svg_node_inner<'a>(
    node: &'a SvgNode,
    parent_style: &SvgStyle,
    ancestors: &mut Vec<&'a SvgNode>,
    rules: &[CssRule],
    ids: &HashMap<String, &'a SvgNode>,
    ctm: SvgMat,
    opacity: f32,
    parent_clip: &ClipMask,
    width: u32,
    height: u32,
    rgba: &mut [u8],
    fonts: &mut crate::text::FontStore,
    diagnostics: &mut Vec<String>,
    errors: &mut Vec<String>,
    depth: usize,
    suppress_own_effect: bool,
) {
    if depth > 64 {
        return;
    }
    if matches!(
        node.name.as_str(),
        "defs"
            | "style"
            | "title"
            | "desc"
            | "metadata"
            | "linearGradient"
            | "radialGradient"
            | "clipPath"
            | "filter"
            | "script"
    ) {
        return;
    }
    if node.name == "svg" && depth > 0 {
        // Nested <svg>: establish a viewport transform and rectangular clip.
        let x = parse_svg_number(node.attrs.get("x").map(String::as_str)).unwrap_or(0.0);
        let y = parse_svg_number(node.attrs.get("y").map(String::as_str)).unwrap_or(0.0);
        let w = parse_svg_number(node.attrs.get("width").map(String::as_str)).unwrap_or(100.0);
        let h = parse_svg_number(node.attrs.get("height").map(String::as_str)).unwrap_or(100.0);
        let par = node
            .attrs
            .get("preserveaspectratio")
            .map(String::as_str)
            .unwrap_or("xMidYMid meet");
        let inner = match node.attrs.get("viewbox") {
            Some(vb) => {
                let nums: Vec<f32> = vb
                    .split(|c: char| c.is_whitespace() || c == ',')
                    .filter_map(|s| s.parse::<f32>().ok())
                    .collect();
                if nums.len() >= 4 && nums[2] > 0.0 && nums[3] > 0.0 {
                    viewbox_to_rect(par, [nums[0], nums[1], nums[2], nums[3]], [x, y, w, h])
                } else {
                    SvgMat::translate(x, y)
                }
            }
            None => SvgMat::translate(x, y),
        };
        let new_ctm = ctm.pre_concat(inner);
        let rect_path = transform_shape_path_full(
            &node_shape_path(&SvgNode {
                name: "rect".to_string(),
                attrs: [
                    ("x".to_string(), x.to_string()),
                    ("y".to_string(), y.to_string()),
                    ("width".to_string(), w.to_string()),
                    ("height".to_string(), h.to_string()),
                ]
                .into_iter()
                .collect(),
                children: Vec::new(),
            })
            .unwrap_or_default(),
            ctm,
        );
        let contours: Vec<Vec<[f32; 2]>> = crate::shape::flatten_path(&rect_path)
            .into_iter()
            .map(|c| c.points)
            .collect();
        let viewport_clip = build_clip_mask(width, height, &contours, Some(parent_clip));
        let mut style = parent_style.clone();
        let (new_style, local_op, hidden, transform, clip_path, nested_filter, nested_mask) =
            compute_svg_style(node, &style, ancestors, rules, diagnostics, errors);
        if nested_filter.is_some() || nested_mask.is_some() {
            diagnostics
                .push("SVG filter/mask on a nested <svg> element is not applied".to_string());
        }
        style = new_style;
        if hidden {
            return;
        }
        let local = transform.unwrap_or(SvgMat::IDENTITY);
        let new_ctm = new_ctm.pre_concat(local);
        let mut effective_clip = viewport_clip;
        if let Some(clip_id) = clip_path {
            let clip_ctm = new_ctm;
            let contours = clip_contours(&clip_id, clip_ctm, ids, rules, diagnostics, errors, 0);
            effective_clip = build_clip_mask(width, height, &contours, Some(&effective_clip));
        }
        ancestors.push(node);
        for child in &node.children {
            if let SvgChild::Element(el) = child {
                render_svg_node(
                    el,
                    &style,
                    ancestors,
                    rules,
                    ids,
                    new_ctm,
                    opacity * local_op,
                    &effective_clip,
                    width,
                    height,
                    rgba,
                    fonts,
                    diagnostics,
                    errors,
                    depth + 1,
                );
            }
        }
        ancestors.pop();
        return;
    }
    let (style, local_opacity, hidden, transform, clip_path, filter_id, mask_id) =
        compute_svg_style(node, parent_style, ancestors, rules, diagnostics, errors);
    if hidden {
        return;
    }
    let local = transform.unwrap_or(SvgMat::IDENTITY);
    let node_ctm = ctm.pre_concat(local);
    let effective_opacity = (opacity * local_opacity).clamp(0.0, 1.0);
    let mut local_clip: Option<ClipMask> = None;
    if let Some(clip_id) = &clip_path {
        let contours = clip_contours(clip_id, node_ctm, ids, rules, diagnostics, errors, 0);
        local_clip = Some(build_clip_mask(width, height, &contours, Some(parent_clip)));
    }
    let clip: &ClipMask = local_clip.as_ref().unwrap_or(parent_clip);
    if !suppress_own_effect && (filter_id.is_some() || mask_id.is_some()) {
        // Inner render re-derives this node's style/CTM/opacity/clip from
        // the parent values (single application); the effective values
        // below are used only for the filter region / mask geometry.
        let _ = clip;
        render_svg_node_offscreen(
            node,
            parent_style,
            ancestors,
            rules,
            ids,
            ctm,
            opacity,
            parent_clip,
            &style,
            node_ctm,
            width,
            height,
            rgba,
            fonts,
            diagnostics,
            errors,
            depth,
            filter_id.as_deref(),
            mask_id.as_deref(),
        );
        return;
    }
    match node.name.as_str() {
        "g" | "a" | "switch" => {
            ancestors.push(node);
            for child in &node.children {
                if let SvgChild::Element(el) = child {
                    render_svg_node(
                        el,
                        &style,
                        ancestors,
                        rules,
                        ids,
                        node_ctm,
                        effective_opacity,
                        clip,
                        width,
                        height,
                        rgba,
                        fonts,
                        diagnostics,
                        errors,
                        depth + 1,
                    );
                }
            }
            ancestors.pop();
        }
        "use" => {
            let Some(href) = node
                .attrs
                .get("href")
                .or_else(|| node.attrs.get("xlink:href"))
            else {
                return;
            };
            let Some(id) = href.trim().strip_prefix('#') else {
                return;
            };
            let Some(target) = ids.get(id) else {
                diagnostics.push(format!("SVG use references missing element #{id}"));
                return;
            };
            let x = parse_svg_number(node.attrs.get("x").map(String::as_str)).unwrap_or(0.0);
            let y = parse_svg_number(node.attrs.get("y").map(String::as_str)).unwrap_or(0.0);
            let use_ctm = node_ctm.pre_concat(SvgMat::translate(x, y));
            let mut style = style.clone();
            if target.name == "symbol" {
                let uw = parse_svg_number(node.attrs.get("width").map(String::as_str));
                let uh = parse_svg_number(node.attrs.get("height").map(String::as_str));
                if let (Some(vb), Some(uw), Some(uh)) = (target.attrs.get("viewbox"), uw, uh) {
                    let nums: Vec<f32> = vb
                        .split(|c: char| c.is_whitespace() || c == ',')
                        .filter_map(|s| s.parse::<f32>().ok())
                        .collect();
                    if nums.len() >= 4 && nums[2] > 0.0 && nums[3] > 0.0 {
                        let par = node
                            .attrs
                            .get("preserveaspectratio")
                            .map(String::as_str)
                            .unwrap_or("xMidYMid meet");
                        let symbol_ctm = use_ctm.pre_concat(viewbox_to_rect(
                            par,
                            [nums[0], nums[1], nums[2], nums[3]],
                            [0.0, 0.0, uw, uh],
                        ));
                        for child in &target.children {
                            if let SvgChild::Element(el) = child {
                                render_svg_node(
                                    el,
                                    &style,
                                    ancestors,
                                    rules,
                                    ids,
                                    symbol_ctm,
                                    effective_opacity,
                                    clip,
                                    width,
                                    height,
                                    rgba,
                                    fonts,
                                    diagnostics,
                                    errors,
                                    depth + 1,
                                );
                            }
                        }
                        return;
                    }
                }
                style = parent_style.clone();
                for child in &target.children {
                    if let SvgChild::Element(el) = child {
                        render_svg_node(
                            el,
                            &style,
                            ancestors,
                            rules,
                            ids,
                            use_ctm,
                            effective_opacity,
                            clip,
                            width,
                            height,
                            rgba,
                            fonts,
                            diagnostics,
                            errors,
                            depth + 1,
                        );
                    }
                }
                return;
            }
            // Render the referenced node (only graphical elements and groups
            // are commonly used; definitions are skipped by name above).
            render_svg_node(
                target,
                &style,
                ancestors,
                rules,
                ids,
                use_ctm,
                effective_opacity,
                clip,
                width,
                height,
                rgba,
                fonts,
                diagnostics,
                errors,
                depth + 1,
            );
        }
        "text" | "tspan" => {
            let local_path = ShapePath::default();
            let bbox = [0.0, 0.0, width as f32, height as f32];
            let _ = local_path;
            render_svg_text(
                node,
                &style,
                node_ctm,
                effective_opacity,
                &style.fill,
                bbox,
                ids,
                width,
                height,
                rgba,
                Some(clip),
                fonts,
                diagnostics,
                errors,
            );
        }
        "rect" | "circle" | "ellipse" | "line" | "polygon" | "polyline" | "path" => {
            let Some(path) = node_shape_path(node) else {
                return;
            };
            let local_bbox = shape_bbox(&path).unwrap_or([0.0, 0.0, 1.0, 1.0]);
            let transformed = transform_shape_path_full(&path, node_ctm);
            let transformed = {
                let mut t = transformed;
                t.fill_rule = style.fill_rule;
                t
            };
            let fill = resolve_paint(
                &style.fill,
                local_bbox,
                ids,
                &style,
                effective_opacity,
                false,
                diagnostics,
                errors,
            );
            let fill = match fill {
                ResolvedPaint::Gradient(g) => {
                    ResolvedPaint::Gradient(transform_gradient(&g, node_ctm))
                }
                other => other,
            };
            let contours: Vec<Vec<[f32; 2]>> = crate::shape::flatten_path(&transformed)
                .into_iter()
                .map(|c| c.points)
                .collect();
            rasterize_svg_fill(rgba, width, height, &contours, style.fill_rule, &fill, clip);
            let stroke = resolve_paint(
                &style.stroke,
                local_bbox,
                ids,
                &style,
                effective_opacity,
                true,
                diagnostics,
                errors,
            );
            let has_stroke = style.stroke_width > 0.0 && !matches!(stroke, ResolvedPaint::None);
            if has_stroke {
                let stroke_color = match &stroke {
                    ResolvedPaint::Solid(c) => *c,
                    ResolvedPaint::Gradient(g) => g.sample(0.0),
                    ResolvedPaint::None => Color::TRANSPARENT,
                };
                let mut st =
                    Stroke::new(style.stroke_width * node_ctm.scale_factor(), stroke_color);
                st.cap = style.linecap;
                st.join = style.linejoin;
                let mut stroke_path = transformed;
                stroke_path.fill = None;
                stroke_path.fill_gradient = None;
                stroke_path.stroke = Some(st);
                stroke_path.fill_rule = style.fill_rule;
                let triangles = match &stroke {
                    ResolvedPaint::Gradient(g) => {
                        let device_gradient = transform_gradient(g, node_ctm);
                        crate::shape::tessellate_with_stroke_gradient(
                            &stroke_path,
                            1.0,
                            &device_gradient,
                        )
                    }
                    _ => tessellate(&stroke_path, 1.0),
                };
                for tri in triangles.chunks_exact(3) {
                    rasterize_triangle_clipped(rgba, width, height, tri, Some(clip));
                }
            }
        }
        _ => {
            ancestors.push(node);
            for child in &node.children {
                if let SvgChild::Element(el) = child {
                    render_svg_node(
                        el,
                        &style,
                        ancestors,
                        rules,
                        ids,
                        node_ctm,
                        effective_opacity,
                        clip,
                        width,
                        height,
                        rgba,
                        fonts,
                        diagnostics,
                        errors,
                        depth + 1,
                    );
                }
            }
            ancestors.pop();
        }
    }
}

/// Renders `node` (its own filter/mask already resolved by the caller)
/// into a full-canvas transparent buffer, applies the filter chain and
/// mask, then composites the result over `rgba` with the node clip +
/// filter-region clip.
#[allow(clippy::too_many_arguments)]
fn render_svg_node_offscreen<'a>(
    node: &'a SvgNode,
    parent_style: &SvgStyle,
    ancestors: &mut Vec<&'a SvgNode>,
    rules: &[CssRule],
    ids: &HashMap<String, &'a SvgNode>,
    parent_ctm: SvgMat,
    parent_opacity: f32,
    parent_clip: &ClipMask,
    eff_style: &SvgStyle,
    eff_ctm: SvgMat,
    width: u32,
    height: u32,
    rgba: &mut [u8],
    fonts: &mut crate::text::FontStore,
    diagnostics: &mut Vec<String>,
    errors: &mut Vec<String>,
    depth: usize,
    filter_id: Option<&str>,
    mask_id: Option<&str>,
) {
    let mut off = vec![0u8; (width as usize) * (height as usize) * 4];
    render_svg_node_inner(
        node,
        parent_style,
        ancestors,
        rules,
        ids,
        parent_ctm,
        parent_opacity,
        parent_clip,
        width,
        height,
        &mut off,
        fonts,
        diagnostics,
        errors,
        depth,
        true,
    );
    // Node opacity/clip already applied by the inner render.
    let bbox = offscreen_bbox(node, eff_ctm);
    let mut src = ImageData {
        width,
        height,
        rgba: Arc::from(off.into_boxed_slice()),
    };
    // Filter region (device space).
    let mut region_clip: Option<ClipMask> = None;
    if let Some(fid) = filter_id {
        match apply_svg_filter(
            fid,
            &mut src,
            node,
            eff_style,
            eff_ctm,
            ids,
            diagnostics,
            errors,
        ) {
            Some(region) => region_clip = Some(region),
            None => return, // unsupported: element renders nothing
        }
    }
    if let Some(mid) = mask_id {
        let cov = build_mask_coverage(
            mid,
            node,
            eff_style,
            eff_ctm,
            parent_ctm,
            ids,
            rules,
            width,
            height,
            diagnostics,
            errors,
        );
        {
            let mut px = src.rgba.to_vec();
            scale_alpha(&mut px, &cov.coverage);
            src.rgba = Arc::from(px.into_boxed_slice());
        }
    }
    let _ = bbox;
    let full = ClipMask::full(width, height);
    composite_offscreen_over(rgba, &src.rgba, width, height, &full, region_clip.as_ref());
}

/// Bounding box of the node in *device* space (used as filter region
/// default when the node is a shape with a known bbox).
fn offscreen_bbox(node: &SvgNode, ctm: SvgMat) -> Option<[f32; 4]> {
    let path = node_shape_path(node)?;
    let t = transform_shape_path_full(&path, ctm);
    shape_bbox(&t)
}

fn composite_offscreen_over(
    dst: &mut [u8],
    src: &[u8],
    width: u32,
    height: u32,
    clip: &ClipMask,
    region: Option<&ClipMask>,
) {
    for y in 0..height {
        for x in 0..width {
            let i = ((y * width + x) * 4) as usize;
            if src[i + 3] == 0 {
                continue;
            }
            let mut cov = clip.get(x, y);
            if let Some(r) = region {
                cov *= r.get(x, y);
            }
            if cov <= 0.0 {
                continue;
            }
            let c = Color::new(
                src[i] as f32 / 255.0,
                src[i + 1] as f32 / 255.0,
                src[i + 2] as f32 / 255.0,
                src[i + 3] as f32 / 255.0,
            );
            blend_rgba_pixel(&mut dst[i..i + 4], c, cov);
        }
    }
}

fn scale_alpha(rgba: &mut [u8], cov: &[f32]) {
    for (i, px) in rgba.chunks_exact_mut(4).enumerate() {
        let c = cov.get(i).copied().unwrap_or(0.0);
        if c <= 0.0 {
            px.copy_from_slice(&[0, 0, 0, 0]);
        } else if c < 1.0 {
            let (r, g, b, a) = (px[0], px[1], px[2], px[3]);
            let na = ((a as f32 * c).round()).clamp(0.0, 255.0) as u8;
            // Non-premultiplied storage: keep RGB, scale A. This matches
            // mask semantics (source alpha multiplied by mask value).
            px[0] = r;
            px[1] = g;
            px[2] = b;
            px[3] = na;
            if na == 0 {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
            }
        }
    }
}

/// Builds the mask coverage for `mask_id` evaluated under `node_ctm`.
#[allow(clippy::too_many_arguments)]
fn build_mask_coverage(
    mask_id: &str,
    node: &SvgNode,
    style: &SvgStyle,
    node_ctm: SvgMat,
    parent_ctm: SvgMat,
    ids: &HashMap<String, &SvgNode>,
    rules: &[CssRule],
    width: u32,
    height: u32,
    diagnostics: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> ClipMask {
    let Some(mnode) = ids.get(mask_id) else {
        diagnostics.push(format!("SVG mask #{mask_id} could not be resolved"));
        return ClipMask::empty(width, height);
    };
    if mnode.name != "mask" {
        diagnostics.push(format!("SVG mask #{mask_id} is not a <mask> element"));
        return ClipMask::empty(width, height);
    }
    let attr = |k: &str| mnode.attrs.get(k).map(String::as_str);
    let mask_units = attr("maskunits").unwrap_or("objectBoundingBox");
    let content_units = attr("maskcontentunits").unwrap_or("userSpaceOnUse");
    let mask_type_attr = attr("mask-type")
        .map(|s| s.to_ascii_lowercase())
        .or_else(|| attr("masktype").map(|s| s.to_ascii_lowercase()));
    let mask_type = mask_type_attr
        .or_else(|| style.mask_type.clone())
        .unwrap_or_else(|| "luminance".to_string());
    let luminance = !mask_type.eq_ignore_ascii_case("alpha");
    // Tile rect (x,y,w,h): in objectBoundingBox (fractions of node bbox) or
    // userSpaceOnUse. Default -10%,-10%,120%,120%.
    let mnode_local = mnode
        .attrs
        .get("transform")
        .map(|v| parse_svg_mat(v))
        .unwrap_or(SvgMat::IDENTITY);
    // maskContentUnits=userSpaceOnUse: user space of the element
    // referencing the mask == node_ctm. maskContentUnits=
    // objectBoundingBox: the unit square mapped onto the element bbox,
    // combined with the mask's own transform.
    let _ = parent_ctm;
    // Content CTM.
    let content_ctm = if content_units.eq_ignore_ascii_case("objectBoundingBox") {
        let bb = mask_bbox(node, node_ctm);
        let (bx, by, bw, bh) = (bb[0], bb[1], bb[2].max(1e-5), bb[3].max(1e-5));
        let m = SvgMat {
            a: bw,
            b: 0.0,
            c: 0.0,
            d: bh,
            e: bx,
            f: by,
        };
        node_ctm.pre_concat(m).pre_concat(mnode_local)
    } else {
        node_ctm.pre_concat(mnode_local)
    };
    // Render mask content offscreen.
    let mut off = vec![0u8; (width as usize) * (height as usize) * 4];
    let mut fonts = crate::text::FontStore::new();
    let empty_anc: Vec<&SvgNode> = Vec::new();
    let base_style = SvgStyle::default();
    let full = ClipMask::full(width, height);
    let mut anc = empty_anc;
    // The mask content uses the mask element's own presentation style as
    // base, inheriting from the masked node's style is not per spec; use
    // defaults plus mask node's computed style.
    let (mask_style, _, _, _, _, _, _) =
        compute_svg_style(mnode, &base_style, &anc, rules, diagnostics, errors);
    anc.push(mnode);
    for child in &mnode.children {
        if let SvgChild::Element(el) = child {
            render_svg_node(
                el,
                &mask_style,
                &mut anc,
                rules,
                ids,
                content_ctm,
                1.0,
                &full,
                width,
                height,
                &mut off,
                &mut fonts,
                diagnostics,
                errors,
                2,
            );
        }
    }
    anc.pop();
    let mut cov = ClipMask::from_alpha(width, height, &off, luminance);
    // Tile (mask region) clipping: outside => 0.
    let (tx, ty, tw, th) = if mask_units.eq_ignore_ascii_case("userSpaceOnUse") {
        let x = attr("x")
            .and_then(|v| parse_svg_number(Some(v)))
            .unwrap_or(-10.0);
        let y = attr("y")
            .and_then(|v| parse_svg_number(Some(v)))
            .unwrap_or(-10.0);
        let w = attr("width")
            .and_then(|v| parse_svg_length(v, 1.0))
            .unwrap_or(12.0);
        let h = attr("height")
            .and_then(|v| parse_svg_length(v, 1.0))
            .unwrap_or(12.0);
        // Values may be percentages handled by parse_svg_length with ref 1;
        // recompute properly below.
        let _ = (x, y, w, h);
        let (x, y, w, h) = parse_mask_rect(mnode, false, node, node_ctm);
        (x, y, w, h)
    } else {
        parse_mask_rect(mnode, true, node, node_ctm)
    };
    // Tile rect is in the masked element's user space; map to device.
    let corners = [
        node_ctm.point([tx, ty]),
        node_ctm.point([tx + tw, ty]),
        node_ctm.point([tx + tw, ty + th]),
        node_ctm.point([tx, ty + th]),
    ];
    let (mut minx, mut miny, mut maxx, mut maxy) = (
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    );
    for c in corners {
        minx = minx.min(c[0]);
        miny = miny.min(c[1]);
        maxx = maxx.max(c[0]);
        maxy = maxy.max(c[1]);
    }
    let x0 = minx.floor().max(0.0) as u32;
    let y0 = miny.floor().max(0.0) as u32;
    let x1 = maxx.ceil().min(width as f32) as u32;
    let y1 = maxy.ceil().min(height as f32) as u32;
    for y in 0..height {
        for x in 0..width {
            if x < x0 || x >= x1 || y < y0 || y >= y1 {
                cov.coverage[(y * width + x) as usize] = 0.0;
            }
        }
    }
    cov
}

fn parse_mask_rect(
    mnode: &SvgNode,
    object_bbox: bool,
    node: &SvgNode,
    node_ctm: SvgMat,
) -> (f32, f32, f32, f32) {
    let get = |k: &str| mnode.attrs.get(k);
    let frac = |k: &str, def: f32| -> f32 {
        match get(k) {
            Some(v) => {
                if let Some(p) = v.trim().strip_suffix('%') {
                    p.trim()
                        .parse::<f32>()
                        .ok()
                        .map(|n| n / 100.0)
                        .unwrap_or(def)
                } else {
                    v.trim().parse::<f32>().unwrap_or(def)
                }
            }
            None => def,
        }
    };
    if object_bbox {
        let bb = mask_bbox(node, node_ctm);
        // x,y,w,h are fractions of the bbox; result in user space.
        (
            bb[0] + frac("x", -0.1) * bb[2],
            bb[1] + frac("y", -0.1) * bb[3],
            frac("width", 1.2).max(0.0) * bb[2],
            frac("height", 1.2).max(0.0) * bb[3],
        )
    } else {
        let v = |k: &str, def: f32| -> f32 {
            get(k)
                .and_then(|s| parse_svg_number(Some(s)))
                .unwrap_or(def)
        };
        (
            v("x", -10.0),
            v("y", -10.0),
            v("width", 12.0).max(0.0),
            v("height", 12.0).max(0.0),
        )
    }
}

fn mask_bbox(node: &SvgNode, _node_ctm: SvgMat) -> [f32; 4] {
    fn accum(node: &SvgNode, acc: &mut Option<[f32; 4]>, depth: usize) {
        if depth > 16 {
            return;
        }
        if let Some(path) = node_shape_path(node) {
            if let Some(b) = shape_bbox(&path) {
                match acc {
                    None => *acc = Some(b),
                    Some(a) => {
                        let x0 = a[0].min(b[0]);
                        let y0 = a[1].min(b[1]);
                        let x1 = (a[0] + a[2]).max(b[0] + b[2]);
                        let y1 = (a[1] + a[3]).max(b[1] + b[3]);
                        *a = [x0, y0, x1 - x0, y1 - y0];
                    }
                }
            }
            return;
        }
        if node.name == "text" || node.name == "tspan" {
            let x = parse_svg_number(node.attrs.get("x").map(String::as_str)).unwrap_or(0.0);
            let y = parse_svg_number(node.attrs.get("y").map(String::as_str)).unwrap_or(0.0);
            let fs = parse_svg_number(node.attrs.get("font-size").map(String::as_str))
                .unwrap_or(16.0)
                .max(1.0);
            let mut text = String::new();
            fn gather(n: &SvgNode, out: &mut String) {
                for c in &n.children {
                    match c {
                        SvgChild::Text(t) => out.push_str(t),
                        SvgChild::Element(el) => gather(el, out),
                    }
                }
            }
            gather(node, &mut text);
            let w = (text.chars().count() as f32 * fs * 0.6).max(fs);
            let b = [x, y - fs, w, fs * 1.2];
            match acc {
                None => *acc = Some(b),
                Some(a) => {
                    let x0 = a[0].min(b[0]);
                    let y0 = a[1].min(b[1]);
                    let x1 = (a[0] + a[2]).max(b[0] + b[2]);
                    let y1 = (a[1] + a[3]).max(b[1] + b[3]);
                    *a = [x0, y0, x1 - x0, y1 - y0];
                }
            }
            return;
        }
        for c in &node.children {
            if let SvgChild::Element(el) = c {
                accum(el, acc, depth + 1);
            }
        }
    }
    let mut acc = None;
    accum(node, &mut acc, 0);
    acc.unwrap_or([0.0, 0.0, 1.0, 1.0])
}

// ---------------------------------------------------------------------------
// SVG filter pipeline
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum FilterInterp {
    Srgb,
    Linear,
}

fn filter_interp(style: &SvgStyle) -> FilterInterp {
    if style.color_interp_filters.eq_ignore_ascii_case("srgb") {
        FilterInterp::Srgb
    } else {
        FilterInterp::Linear
    }
}

fn apply_svg_filter(
    filter_id: &str,
    src: &mut ImageData,
    node: &SvgNode,
    style: &SvgStyle,
    node_ctm: SvgMat,
    ids: &HashMap<String, &SvgNode>,
    diagnostics: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> Option<ClipMask> {
    let Some(fnode) = ids.get(filter_id) else {
        let msg = format!("SVG filter #{filter_id} could not be resolved");
        diagnostics.push(msg.clone());
        errors.push(msg);
        return None;
    };
    if fnode.name != "filter" {
        let msg = format!("SVG filter #{filter_id} is not a <filter> element");
        diagnostics.push(msg.clone());
        errors.push(msg);
        return None;
    }
    let width = src.width;
    let height = src.height;
    let interp = filter_interp(style);
    // Work in premultiplied float space.
    let source: Vec<[f32; 4]> = decode_premult(&src.rgba);
    // Region in user space.
    let (rx, ry, rw, rh) = filter_region(fnode, node);
    // Map region to device pixels.
    let corners = [
        node_ctm.point([rx, ry]),
        node_ctm.point([rx + rw, ry]),
        node_ctm.point([rx + rw, ry + rh]),
        node_ctm.point([rx, ry + rh]),
    ];
    let (mut minx, mut miny, mut maxx, mut maxy) = (
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    );
    for c in corners {
        minx = minx.min(c[0]);
        miny = miny.min(c[1]);
        maxx = maxx.max(c[0]);
        maxy = maxy.max(c[1]);
    }
    let dx0 = minx.floor().max(0.0) as i64;
    let dy0 = miny.floor().max(0.0) as i64;
    let dx1 = maxx.ceil().min(width as f32) as i64;
    let dy1 = maxy.ceil().min(height as f32) as i64;

    let prim_units = fnode
        .attrs
        .get("primitiveunits")
        .map(|s| s.eq_ignore_ascii_case("userspaceonuse"))
        .unwrap_or(false);
    let scale = node_ctm.scale_factor();
    let prim_scale = if prim_units { scale } else { 1.0 };

    let mut results: HashMap<String, Vec<[f32; 4]>> = HashMap::new();
    results.insert("SourceGraphic".to_string(), source.clone());
    results.insert(
        "SourceAlpha".to_string(),
        source.iter().map(|p| [0.0, 0.0, 0.0, p[3]]).collect(),
    );
    let npix = (width * height) as usize;
    let blank: Vec<[f32; 4]> = vec![[0.0; 4]; npix];

    let mut last: Vec<[f32; 4]> = source.clone();
    let mut unsupported = false;
    for child in &fnode.children {
        let SvgChild::Element(prim) = child else {
            continue;
        };
        let name = prim.name.to_ascii_lowercase();
        let in_ref = prim.attrs.get("in").cloned();
        let in2_ref = prim.attrs.get("in2").cloned();
        let result_name = prim.attrs.get("result").cloned();
        let get_in = |results: &HashMap<String, Vec<[f32; 4]>>,
                      in_ref: &Option<String>,
                      last: &Vec<[f32; 4]>|
         -> Option<Vec<[f32; 4]>> {
            match in_ref {
                None => Some(last.clone()),
                Some(r) => results.get(r).cloned(),
            }
        };
        let input = match get_in(&results, &in_ref, &last) {
            Some(v) => v,
            None => {
                diagnostics.push(format!(
                    "SVG filter primitive <{name}> references unknown input {:?}",
                    in_ref
                ));
                blank.clone()
            }
        };
        let out: Vec<[f32; 4]> = match name.as_str() {
            "fegaussianblur" => {
                let (sx, sy) = parse_std_deviation(&prim.attrs);
                let edge = prim
                    .attrs
                    .get("edgemode")
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_else(|| "duplicate".to_string());
                gaussian_blur(
                    &input,
                    width,
                    height,
                    sx * prim_scale,
                    sy * prim_scale,
                    &edge,
                )
            }
            "feoffset" => {
                let dx = prim
                    .attrs
                    .get("dx")
                    .and_then(|v| parse_svg_number(Some(v)))
                    .unwrap_or(0.0);
                let dy = prim
                    .attrs
                    .get("dy")
                    .and_then(|v| parse_svg_number(Some(v)))
                    .unwrap_or(0.0);
                fe_offset(
                    &input,
                    width,
                    height,
                    (dx * prim_scale).round() as i64,
                    (dy * prim_scale).round() as i64,
                )
            }
            "feflood" => {
                let color = prim
                    .attrs
                    .get("flood-color")
                    .and_then(|v| parse_svg_color_attr(v))
                    .unwrap_or(Color::BLACK);
                let opacity: f32 = prim
                    .attrs
                    .get("flood-opacity")
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0);
                let c = color.with_alpha(opacity);
                vec![premult(c); npix]
            }
            "fecolormatrix" => fe_color_matrix(&input, &prim.attrs, interp),
            "fecomponenttransfer" => fe_component_transfer(&input, prim, interp),
            "fecomposite" => {
                let input2 = match get_in(&results, &in2_ref, &last) {
                    Some(v) => v,
                    None => {
                        diagnostics.push(format!(
                            "SVG feComposite references unknown in2 {:?}",
                            in2_ref
                        ));
                        blank.clone()
                    }
                };
                fe_composite(&input, &input2, &prim.attrs)
            }
            "feblend" => {
                let input2 = match get_in(&results, &in2_ref, &last) {
                    Some(v) => v,
                    None => blank.clone(),
                };
                let mode = prim
                    .attrs
                    .get("mode")
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_else(|| "normal".to_string());
                fe_blend(&input2, &input, &mode, interp)
            }
            "femerge" => {
                let mut acc: Vec<[f32; 4]> = vec![[0.0; 4]; npix];
                for mc in &prim.children {
                    if let SvgChild::Element(mn) = mc {
                        if mn.name.to_ascii_lowercase() == "femergenode" {
                            let m_in = mn.attrs.get("in").cloned();
                            let v = match get_in(&results, &m_in, &last) {
                                Some(v) => v,
                                None => blank.clone(),
                            };
                            for i in 0..npix {
                                acc[i] = premult_over(acc[i], v[i]);
                            }
                        }
                    }
                }
                acc
            }
            "fetile" => fe_tile(&input, width, height, &prim.attrs, node_ctm),
            "femorphology" => {
                let op = prim
                    .attrs
                    .get("operator")
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_else(|| "dilate".to_string());
                let (rx2, ry2) = parse_radius(&prim.attrs);
                fe_morphology(
                    &input,
                    width,
                    height,
                    rx2 * prim_scale,
                    ry2 * prim_scale,
                    &op,
                )
            }
            "feimage" => {
                diagnostics.push("SVG feImage is not supported".to_string());
                unsupported = true;
                blank.clone()
            }
            "feturbulence" | "fedisplacementmap" | "fediffuselighting" | "fespecularlighting"
            | "feconvolvematrix" | "feforeignobject" => {
                let msg = format!("SVG filter primitive <{name}> is not supported");
                diagnostics.push(msg.clone());
                errors.push(msg);
                unsupported = true;
                blank.clone()
            }
            _ => {
                diagnostics.push(format!("SVG filter primitive <{name}> is not supported"));
                unsupported = true;
                blank.clone()
            }
        };
        if let Some(rn) = &result_name {
            results.insert(rn.clone(), out.clone());
        }
        last = out;
    }
    if unsupported {
        return None;
    }
    // Encode back, clip to region.
    {
        let mut px = src.rgba.to_vec();
        encode_premult(&last, &mut px);
        src.rgba = Arc::from(px.into_boxed_slice());
    }
    let mut region = ClipMask::empty(width, height);
    for y in 0..height {
        for x in 0..width {
            let in_region =
                (x as i64) >= dx0 && (x as i64) < dx1 && (y as i64) >= dy0 && (y as i64) < dy1;
            region.coverage[(y * width + x) as usize] = if in_region { 1.0 } else { 0.0 };
        }
    }
    // Zero pixels outside the region in src (composite step also clips).
    {
        let mut px = src.rgba.to_vec();
        for y in 0..height {
            for x in 0..width {
                let in_region =
                    (x as i64) >= dx0 && (x as i64) < dx1 && (y as i64) >= dy0 && (y as i64) < dy1;
                if !in_region {
                    let i = ((y * width + x) * 4) as usize;
                    px[i] = 0;
                    px[i + 1] = 0;
                    px[i + 2] = 0;
                    px[i + 3] = 0;
                }
            }
        }
        src.rgba = Arc::from(px.into_boxed_slice());
    }
    let _ = &source;
    Some(region)
}

fn filter_region(fnode: &SvgNode, node: &SvgNode) -> (f32, f32, f32, f32) {
    let units = fnode
        .attrs
        .get("filterunits")
        .map(|s| s.eq_ignore_ascii_case("userspaceonuse"))
        .unwrap_or(false);
    let get = |k: &str, def: f32| -> f32 {
        fnode
            .attrs
            .get(k)
            .and_then(|v| {
                if let Some(p) = v.trim().strip_suffix('%') {
                    p.trim().parse::<f32>().ok().map(|n| n / 100.0)
                } else {
                    v.trim().parse::<f32>().ok()
                }
            })
            .unwrap_or(def)
    };
    if units {
        (
            get("x", 0.0),
            get("y", 0.0),
            get("width", 0.0).max(0.0),
            get("height", 0.0).max(0.0),
        )
    } else {
        let bb = mask_bbox(node, SvgMat::IDENTITY);
        let (x, y, w, h) = (
            get("x", -0.1),
            get("y", -0.1),
            get("width", 1.2),
            get("height", 1.2),
        );
        (
            bb[0] + x * bb[2],
            bb[1] + y * bb[3],
            w.max(0.0) * bb[2],
            h.max(0.0) * bb[3],
        )
    }
}

fn parse_std_deviation(attrs: &HashMap<String, String>) -> (f32, f32) {
    let v = attrs.get("stddeviation").cloned().unwrap_or_default();
    let nums: Vec<f32> = v
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter_map(|s| s.trim().parse::<f32>().ok())
        .collect();
    match nums.len() {
        0 => (0.0, 0.0),
        1 => (nums[0].max(0.0), nums[0].max(0.0)),
        _ => (nums[0].max(0.0), nums[1].max(0.0)),
    }
}

fn parse_radius(attrs: &HashMap<String, String>) -> (f32, f32) {
    let v = attrs.get("radius").cloned().unwrap_or_default();
    let nums: Vec<f32> = v
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter_map(|s| s.trim().parse::<f32>().ok())
        .collect();
    match nums.len() {
        0 => (0.0, 0.0),
        1 => (nums[0].max(0.0), nums[0].max(0.0)),
        _ => (nums[0].max(0.0), nums[1].max(0.0)),
    }
}

type Px = [f32; 4];

fn premult(c: Color) -> Px {
    [c.r * c.a, c.g * c.a, c.b * c.a, c.a]
}

fn decode_premult(rgba: &[u8]) -> Vec<Px> {
    let mut out = Vec::with_capacity(rgba.len() / 4);
    for px in rgba.chunks_exact(4) {
        let a = px[3] as f32 / 255.0;
        out.push([
            px[0] as f32 / 255.0 * a,
            px[1] as f32 / 255.0 * a,
            px[2] as f32 / 255.0 * a,
            a,
        ]);
    }
    out
}

fn encode_premult(src: &[Px], dst: &mut [u8]) {
    for (i, p) in src.iter().enumerate() {
        let a = p[3].clamp(0.0, 1.0);
        let idx = i * 4;
        if idx + 4 > dst.len() {
            break;
        }
        if a <= 1e-6 {
            dst[idx] = 0;
            dst[idx + 1] = 0;
            dst[idx + 2] = 0;
            dst[idx + 3] = 0;
            continue;
        }
        dst[idx] = ((p[0] / a).clamp(0.0, 1.0) * 255.0).round() as u8;
        dst[idx + 1] = ((p[1] / a).clamp(0.0, 1.0) * 255.0).round() as u8;
        dst[idx + 2] = ((p[2] / a).clamp(0.0, 1.0) * 255.0).round() as u8;
        dst[idx + 3] = (a * 255.0).round() as u8;
    }
}

fn premult_over(s: Px, d: Px) -> Px {
    let sa = s[3];
    let inv = 1.0 - sa;
    [
        s[0] + d[0] * inv,
        s[1] + d[1] * inv,
        s[2] + d[2] * inv,
        sa + d[3] * inv,
    ]
}

fn gaussian_blur(src: &[Px], w: u32, h: u32, sx: f32, sy: f32, edge: &str) -> Vec<Px> {
    let mut tmp = src.to_vec();
    if sx > 1e-4 {
        tmp = blur_axis(&tmp, w, h, sx, true, edge);
    }
    if sy > 1e-4 {
        tmp = blur_axis(&tmp, w, h, sy, false, edge);
    }
    tmp
}

fn blur_axis(src: &[Px], w: u32, h: u32, sigma: f32, horizontal: bool, edge: &str) -> Vec<Px> {
    let radius = (sigma * 3.0).ceil() as i64;
    if radius <= 0 {
        return src.to_vec();
    }
    let mut kern: Vec<f32> = Vec::with_capacity((2 * radius + 1) as usize);
    let mut sum = 0.0f32;
    for k in -radius..=radius {
        let v = (-((k as f32 * k as f32) / (2.0 * sigma * sigma))).exp();
        kern.push(v);
        sum += v;
    }
    for v in kern.iter_mut() {
        *v /= sum;
    }
    let width = w as i64;
    let height = h as i64;
    let idx = |x: i64, y: i64| -> usize { (y * width + x) as usize };
    let mut out = vec![[0.0f32; 4]; src.len()];
    let wrap_none = edge != "wrap";
    let _ = wrap_none;
    let sample = |x: i64, y: i64, src: &[Px]| -> Px {
        if edge == "wrap" {
            let xx = ((x % width) + width) % width;
            let yy = ((y % height) + height) % height;
            src[idx(xx, yy)]
        } else if edge == "none" {
            if x < 0 || x >= width || y < 0 || y >= height {
                [0.0; 4]
            } else {
                src[idx(x, y)]
            }
        } else {
            // duplicate (clamp)
            let xx = x.clamp(0, width - 1);
            let yy = y.clamp(0, height - 1);
            src[idx(xx, yy)]
        }
    };
    for y in 0..height {
        for x in 0..width {
            let mut acc = [0.0f32; 4];
            for (ki, k) in kern.iter().enumerate() {
                let off = ki as i64 - radius;
                let (sx, sy) = if horizontal {
                    (x + off, y)
                } else {
                    (x, y + off)
                };
                let p = sample(sx, sy, src);
                for c in 0..4 {
                    acc[c] += p[c] * k;
                }
            }
            out[idx(x, y)] = acc;
        }
    }
    out
}

fn fe_offset(src: &[Px], w: u32, h: u32, dx: i64, dy: i64) -> Vec<Px> {
    let mut out = vec![[0.0f32; 4]; src.len()];
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let sx = x - dx;
            let sy = y - dy;
            if sx >= 0 && sx < w as i64 && sy >= 0 && sy < h as i64 {
                out[(y * w as i64 + x) as usize] = src[(sy * w as i64 + sx) as usize];
            }
        }
    }
    out
}

fn srgb_to_lin(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn lin_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn to_interp(p: Px, interp: FilterInterp) -> Px {
    if interp == FilterInterp::Srgb {
        return p;
    }
    let a = p[3];
    if a <= 1e-9 {
        return p;
    }
    let conv = |c: f32| srgb_to_lin(c / a) * a;
    [conv(p[0]), conv(p[1]), conv(p[2]), a]
}

fn from_interp(p: Px, interp: FilterInterp) -> Px {
    if interp == FilterInterp::Srgb {
        return p;
    }
    let a = p[3];
    if a <= 1e-9 {
        return p;
    }
    let conv = |c: f32| lin_to_srgb((c / a).clamp(0.0, 1.0)) * a;
    [conv(p[0]), conv(p[1]), conv(p[2]), a]
}

fn mat20(m: &[f32]) -> [f32; 20] {
    let mut out = [0.0f32; 20];
    for i in 0..20.min(m.len()) {
        out[i] = m[i];
    }
    out
}

fn fe_color_matrix(src: &[Px], attrs: &HashMap<String, String>, interp: FilterInterp) -> Vec<Px> {
    let ty = attrs
        .get("type")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "matrix".to_string());
    let vals: Vec<f32> = attrs
        .get("values")
        .map(|v| {
            v.split(|c: char| c.is_whitespace() || c == ',')
                .filter_map(|s| s.trim().parse::<f32>().ok())
                .collect()
        })
        .unwrap_or_default();
    let m: [f32; 20];
    match ty.as_str() {
        "matrix" => {
            m = mat20(&vals);
        }
        "saturate" => {
            let s = vals.first().copied().unwrap_or(1.0);
            m = [
                0.213 + 0.787 * s,
                0.715 - 0.715 * s,
                0.072 - 0.072 * s,
                0.0,
                0.0,
                0.213 - 0.213 * s,
                0.715 + 0.285 * s,
                0.072 - 0.072 * s,
                0.0,
                0.0,
                0.213 - 0.213 * s,
                0.715 - 0.715 * s,
                0.072 + 0.928 * s,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
            ];
        }
        "huerotate" => {
            let a = vals.first().copied().unwrap_or(0.0).to_radians();
            let (sin, cos) = a.sin_cos();
            m = [
                0.213 + cos * 0.787 - sin * 0.213,
                0.715 - cos * 0.715 - sin * 0.715,
                0.072 - cos * 0.072 + sin * 0.928,
                0.0,
                0.0,
                0.213 - cos * 0.213 + sin * 0.143,
                0.715 + cos * 0.285 + sin * 0.140,
                0.072 - cos * 0.072 - sin * 0.283,
                0.0,
                0.0,
                0.213 - cos * 0.213 - sin * 0.787,
                0.715 - cos * 0.715 + sin * 0.715,
                0.072 + cos * 0.928 + sin * 0.072,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
            ];
        }
        "luminancetoalpha" => {
            m = [
                0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.2125,
                0.7154, 0.0721, 0.0, 0.0,
            ];
        }
        _ => {
            m = mat20(&vals);
        }
    }
    let mut out = Vec::with_capacity(src.len());
    for p in src {
        let q = to_interp(*p, interp);
        // Unpremultiply for the matrix (feColorMatrix operates on
        // non-premultiplied values in the working space), then
        // repremultiply.
        let a = q[3];
        let (r, g, b) = if a > 1e-9 {
            (q[0] / a, q[1] / a, q[2] / a)
        } else {
            (0.0, 0.0, 0.0)
        };
        let apply = |row: usize| -> f32 {
            let base = row * 5;
            m[base] * r + m[base + 1] * g + m[base + 2] * b + m[base + 3] * a + m[base + 4]
        };
        let nr = apply(0).clamp(0.0, 1.0);
        let ng = apply(1).clamp(0.0, 1.0);
        let nb = apply(2).clamp(0.0, 1.0);
        let na = apply(3).clamp(0.0, 1.0);
        let prem = [nr * na, ng * na, nb * na, na];
        out.push(from_interp(prem, interp));
    }
    out
}

fn fe_component_transfer(src: &[Px], prim: &SvgNode, interp: FilterInterp) -> Vec<Px> {
    #[derive(Clone)]
    enum Fn {
        Identity,
        Linear { slope: f32, intercept: f32 },
        Table(Vec<f32>),
        Gamma { amp: f32, exp: f32, offset: f32 },
        Discrete(Vec<f32>),
    }
    let parse_fn = |node: &SvgNode| -> Fn {
        // Transfer kind is the `type` attribute (identity|table|
        // discrete|linear|gamma); the element name selects channel.
        let name = node
            .attrs
            .get("type")
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let getf = |k: &str, def: f32| -> f32 {
            node.attrs
                .get(k)
                .and_then(|v| v.trim().parse::<f32>().ok())
                .unwrap_or(def)
        };
        match name.as_str() {
            "linear" => Fn::Linear {
                slope: getf("slope", 1.0),
                intercept: getf("intercept", 0.0),
            },
            "table" => {
                let vals: Vec<f32> = node
                    .attrs
                    .get("tablevalues")
                    .map(|v| {
                        v.split(|c: char| c.is_whitespace() || c == ',')
                            .filter_map(|s| s.trim().parse::<f32>().ok())
                            .collect()
                    })
                    .unwrap_or_default();
                Fn::Table(vals)
            }
            "gamma" => Fn::Gamma {
                amp: getf("amplitude", 1.0),
                exp: getf("exponent", 1.0),
                offset: getf("offset", 0.0),
            },
            "discrete" => {
                let vals: Vec<f32> = node
                    .attrs
                    .get("tablevalues")
                    .map(|v| {
                        v.split(|c: char| c.is_whitespace() || c == ',')
                            .filter_map(|s| s.trim().parse::<f32>().ok())
                            .collect()
                    })
                    .unwrap_or_default();
                Fn::Discrete(vals)
            }
            _ => Fn::Identity,
        }
    };
    let mut fns: [Fn; 4] = [Fn::Identity, Fn::Identity, Fn::Identity, Fn::Identity];
    for child in &prim.children {
        if let SvgChild::Element(el) = child {
            let idx = match el.name.to_ascii_lowercase().as_str() {
                "feredfunc" | "fefuncr" => Some(0),
                "fegreenfunc" | "fefuncg" => Some(1),
                "febluefunc" | "fefuncb" => Some(2),
                "fealphafunc" | "fefunca" => Some(3),
                _ => None,
            };
            if let Some(i) = idx {
                fns[i] = parse_fn(el);
            }
        }
    }
    let ev = |f: &Fn, v: f32| -> f32 {
        let v = v.clamp(0.0, 1.0);
        match f {
            Fn::Identity => v,
            Fn::Linear { slope, intercept } => (slope * v + intercept).clamp(0.0, 1.0),
            Fn::Gamma { amp, exp, offset } => (amp * v.powf(*exp) + offset).clamp(0.0, 1.0),
            Fn::Table(t) => {
                if t.is_empty() {
                    return v;
                }
                if t.len() == 1 {
                    return t[0].clamp(0.0, 1.0);
                }
                let pos = v * (t.len() - 1) as f32;
                let i = pos.floor() as usize;
                let frac = pos - i as f32;
                let a = t[i.min(t.len() - 1)];
                let b = t[(i + 1).min(t.len() - 1)];
                (a + (b - a) * frac).clamp(0.0, 1.0)
            }
            Fn::Discrete(t) => {
                if t.is_empty() {
                    return v;
                }
                let i = ((v * t.len() as f32).floor() as usize).min(t.len() - 1);
                t[i].clamp(0.0, 1.0)
            }
        }
    };
    let mut out = Vec::with_capacity(src.len());
    for p in src {
        let q = to_interp(*p, interp);
        let a = q[3];
        let (r, g, b) = if a > 1e-9 {
            (q[0] / a, q[1] / a, q[2] / a)
        } else {
            (0.0, 0.0, 0.0)
        };
        let nr = ev(&fns[0], r);
        let ng = ev(&fns[1], g);
        let nb = ev(&fns[2], b);
        let na = ev(&fns[3], a);
        let prem = [nr * na, ng * na, nb * na, na];
        out.push(from_interp(prem, interp));
    }
    out
}

fn fe_composite(src: &[Px], dst: &[Px], attrs: &HashMap<String, String>) -> Vec<Px> {
    // SVG feComposite: `in` is the source (before), `in2` the destination
    // (after). out = Fs*in + Fd*in2 in premultiplied space, with
    //   over:  Fs=1,        Fd=1-as
    //   in:    Fs=ab,       Fd=0
    //   out:   Fs=1-ab,     Fd=0
    //   atop:  Fs=ab,       Fd=1-as
    //   xor:   Fs=1-ab,     Fd=1-as
    let op = attrs
        .get("operator")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "over".to_string());
    let mut out = Vec::with_capacity(src.len());
    for i in 0..src.len() {
        let s = src[i];
        let d = dst[i];
        if op == "arithmetic" {
            let getf = |k: &str| {
                attrs
                    .get(k)
                    .and_then(|v| v.trim().parse::<f32>().ok())
                    .unwrap_or(0.0)
            };
            let (k1, k2, k3, k4) = (getf("k1"), getf("k2"), getf("k3"), getf("k4"));
            let mut r = [0.0f32; 4];
            for c in 0..4 {
                r[c] = (k1 * s[c] * d[c] + k2 * s[c] + k3 * d[c] + k4).clamp(0.0, 1.0);
            }
            out.push(r);
            continue;
        }
        let (fs, fd) = match op.as_str() {
            "in" => (d[3], 0.0),
            "out" => (1.0 - d[3], 0.0),
            "atop" => (d[3], 1.0 - s[3]),
            "xor" => (1.0 - d[3], 1.0 - s[3]),
            _ => (1.0, 1.0 - s[3]), // over
        };
        let mut r = [0.0f32; 4];
        for c in 0..4 {
            r[c] = s[c] * fs + d[c] * fd;
        }
        out.push(r);
    }
    out
}

fn blend_channel(mode: &str, s: f32, d: f32) -> f32 {
    match mode {
        "multiply" => s * d,
        "screen" => 1.0 - (1.0 - s) * (1.0 - d),
        "darken" => s.min(d),
        "lighten" => s.max(d),
        "overlay" => {
            if d < 0.5 {
                2.0 * s * d
            } else {
                1.0 - 2.0 * (1.0 - s) * (1.0 - d)
            }
        }
        _ => s, // normal: handled by caller
    }
}

fn fe_blend(src: &[Px], dst: &[Px], mode: &str, interp: FilterInterp) -> Vec<Px> {
    // Porter-Duff source-over with blended color: result = (1-ab)*Cs + (1-as)*Cd + B
    // (premultiplied form), where B uses non-premultiplied blend.
    let mut out = Vec::with_capacity(src.len());
    for i in 0..src.len() {
        let s = to_interp(src[i], interp);
        let d = to_interp(dst[i], interp);
        let (sa, da) = (s[3], d[3]);
        let oa = sa + da - sa * da;
        if oa <= 1e-9 {
            out.push([0.0; 4]);
            continue;
        }
        let mut prem = [0.0f32; 4];
        for c in 0..3 {
            let cs = if sa > 1e-9 { s[c] / sa } else { 0.0 };
            let cd = if da > 1e-9 { d[c] / da } else { 0.0 };
            // `s` param of fe_blend() is SVG `in2` (backdrop), `d` is
            // SVG `in` (source): B(Cs=source, Cb=backdrop).
            let blended = if mode == "normal" {
                cd
            } else {
                blend_channel(mode, cd, cs)
            };
            // SVG 1.1 feBlend (premultiplied): co = (1-ab)*Cs + (1-as)*Cb
            // + B, B = as*ab*B(Cs,Cb). `s` here is `in`, `d` is `in2`.
            prem[c] = (1.0 - da) * s[c] + (1.0 - sa) * d[c] + blended * sa * da;
        }
        prem[3] = oa;
        out.push(from_interp(prem, interp));
    }
    out
}

fn fe_tile(src: &[Px], w: u32, h: u32, _attrs: &HashMap<String, String>, _ctm: SvgMat) -> Vec<Px> {
    // feTile repeats the input image with period = size of the input
    // (the filter region / SourceGraphic bbox). Our buffer spans the
    // whole canvas, so tile with period = opaque bbox of the input
    // (falling back to the canvas when the input is empty/full).
    let mut minx = i64::MAX;
    let mut miny = i64::MAX;
    let mut maxx = -1i64;
    let mut maxy = -1i64;
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            if src[(y * w as i64 + x) as usize][3] > 1e-4 {
                minx = minx.min(x);
                miny = miny.min(y);
                maxx = maxx.max(x);
                maxy = maxy.max(y);
            }
        }
    }
    if maxx < 0 {
        return src.to_vec();
    }
    let pw = (maxx - minx + 1).max(1);
    let ph = (maxy - miny + 1).max(1);
    let mut out = vec![[0.0f32; 4]; src.len()];
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let sx = minx + ((x - minx) % pw + pw) % pw;
            let sy = miny + ((y - miny) % ph + ph) % ph;
            if sx >= 0 && sx < w as i64 && sy >= 0 && sy < h as i64 {
                out[(y * w as i64 + x) as usize] = src[(sy * w as i64 + sx) as usize];
            }
        }
    }
    out
}

fn fe_morphology(src: &[Px], w: u32, h: u32, rx: f32, ry: f32, op: &str) -> Vec<Px> {
    let rx = (rx.round() as i64).max(0);
    let ry = (ry.round() as i64).max(0);
    let dilate = op != "erode";
    let mut out = vec![[0.0f32; 4]; src.len()];
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let mut best: Px = if dilate { [0.0; 4] } else { [1.0; 4] };
            let mut first = true;
            for dy in -ry..=ry {
                for dx in -rx..=rx {
                    let sx = (x + dx).clamp(0, w as i64 - 1);
                    let sy = (y + dy).clamp(0, h as i64 - 1);
                    let p = src[(sy * w as i64 + sx) as usize];
                    if first {
                        best = p;
                        first = false;
                    } else if dilate {
                        best = [
                            best[0].max(p[0]),
                            best[1].max(p[1]),
                            best[2].max(p[2]),
                            best[3].max(p[3]),
                        ];
                    } else {
                        best = [
                            best[0].min(p[0]),
                            best[1].min(p[1]),
                            best[2].min(p[2]),
                            best[3].min(p[3]),
                        ];
                    }
                }
            }
            out[(y * w as i64 + x) as usize] = best;
        }
    }
    out
}

fn decode_svg_text(
    text: &str,
    forced_width: Option<u32>,
    forced_height: Option<u32>,
    limits: &ImageDecodeLimits,
) -> Result<ImageData, ImageError> {
    let (image, _diagnostics, errors) =
        decode_svg_text_internal(text, forced_width, forced_height, limits)?;
    if !errors.is_empty() {
        return Err(ImageError::new(format!(
            "SVG contains unsupported features: {}",
            errors.join("; ")
        )));
    }
    Ok(image)
}

/// Renders SVG bytes at an explicit size and returns non-fatal rendering
/// diagnostics (for example unresolved references and unsupported filter
/// primitives, which drop the filtered element). Unsupported filter
/// primitives are still returned as errors by the regular decode APIs and
/// are also reported through `diagnostics` here.
pub fn decode_svg_bytes_with_diagnostics(
    bytes: &[u8],
    width: Option<u32>,
    height: Option<u32>,
) -> Result<(ImageData, Vec<String>), ImageError> {
    let text = std::str::from_utf8(bytes).map_err(|_| ImageError::new("SVG is not valid UTF-8"))?;
    let limits = ImageDecodeLimits {
        max_dimension: 0,
        max_pixels: 0,
        downscale_max: None,
    };
    let (image, diagnostics, errors) = decode_svg_text_internal(text, width, height, &limits)?;
    let mut all = diagnostics;
    all.extend(errors);
    Ok((image, all))
}

#[allow(dead_code)]
fn rasterize_triangle(dst: &mut [u8], width: u32, height: u32, tri: &[crate::shape::TriVertex]) {
    if tri.len() < 3 {
        return;
    }
    let [a, b, c] = [tri[0].position, tri[1].position, tri[2].position];
    let min_x = a[0].min(b[0]).min(c[0]).floor().max(0.0) as i32;
    let min_y = a[1].min(b[1]).min(c[1]).floor().max(0.0) as i32;
    let max_x = (a[0].max(b[0]).max(c[0]).ceil() as i32).min(width as i32 - 1);
    let max_y = (a[1].max(b[1]).max(c[1]).ceil() as i32).min(height as i32 - 1);
    let edge = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| -> f32 {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let area = edge(a, b, c);
    if area.abs() <= 1e-6 {
        return;
    }
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let w0 = edge(b, c, p) / area;
            let w1 = edge(c, a, p) / area;
            let w2 = edge(a, b, p) / area;
            if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                continue;
            }
            let mut color = [0.0f32; 4];
            for i in 0..4 {
                color[i] = tri[0].color[i] * w0 + tri[1].color[i] * w1 + tri[2].color[i] * w2;
            }
            let idx = ((y as u32 * width + x as u32) * 4) as usize;
            let src = [
                (color[0].clamp(0.0, 1.0) * 255.0) as u8,
                (color[1].clamp(0.0, 1.0) * 255.0) as u8,
                (color[2].clamp(0.0, 1.0) * 255.0) as u8,
                (color[3].clamp(0.0, 1.0) * 255.0) as u8,
            ];
            if src[3] == 0 {
                continue;
            }
            let sa = src[3] as f32 / 255.0;
            let da = dst[idx + 3] as f32 / 255.0;
            let out_a = sa + da * (1.0 - sa);
            if out_a <= 1e-6 {
                continue;
            }
            for ch in 0..3 {
                let sc = src[ch] as f32 / 255.0;
                let dc = dst[idx + ch] as f32 / 255.0;
                let out = (sc * sa + dc * da * (1.0 - sa)) / out_a;
                dst[idx + ch] = (out.clamp(0.0, 1.0) * 255.0) as u8;
            }
            dst[idx + 3] = (out_a.clamp(0.0, 1.0) * 255.0) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, RgbaImage};
    use std::io::Cursor;

    fn test_png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        let img = RgbaImage::from_pixel(width, height, image::Rgba(color));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn decode_png_rgba() {
        let bytes = test_png(3, 2, [10, 20, 30, 40]);
        let data = decode_image_bytes(&bytes).unwrap();
        assert_eq!((data.width, data.height), (3, 2));
        assert_eq!(data.byte_len(), 3 * 2 * 4);
        assert_eq!(data.pixel(1, 1), Some([10, 20, 30, 40]));
        assert_eq!(data.pixel(5, 5), None);
    }

    #[test]
    fn cache_hits_and_misses() {
        let bytes = test_png(2, 2, [255, 0, 0, 255]);
        let mut cache = ImageCache::new(8);
        assert!(cache.is_empty());
        let a = cache.load_bytes("red", &bytes).unwrap();
        assert_eq!(a.width, 2);
        assert_eq!(cache.misses(), 1);
        assert_eq!(cache.hits(), 0);
        let b = cache.load_bytes("red", &bytes).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(cache.hits(), 1);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.cached_bytes(), 2 * 2 * 4);
    }

    #[test]
    fn cache_evicts_oldest_entry() {
        let mut cache = ImageCache::new(2);
        cache.insert("a", ImageData::new(1, 1, vec![0; 4]));
        cache.insert("b", ImageData::new(1, 1, vec![0; 4]));
        cache.insert("c", ImageData::new(1, 1, vec![0; 4]));
        assert_eq!(cache.len(), 2);
        assert!(cache.peek("a").is_none());
        assert!(cache.peek("b").is_some());
        assert!(cache.peek("c").is_some());
        assert_eq!(cache.cached_bytes(), 8);
        assert_eq!(cache.evictions(), 1);
    }

    #[test]
    fn cache_is_lru_and_byte_bounded() {
        let mut cache = ImageCache::with_budget(CacheBudget {
            max_bytes: 12,
            max_entries: 8,
            max_texture_bytes: 12,
        });
        cache.insert("a", ImageData::new(1, 1, vec![0; 4]));
        cache.insert("b", ImageData::new(1, 1, vec![0; 4]));
        // Touch `a` so `b` becomes the LRU victim.
        assert!(cache.get("a").is_some());
        cache.insert("c", ImageData::new(2, 1, vec![0; 8]));
        assert!(cache.peek("b").is_none());
        assert!(cache.peek("a").is_some());
        assert!(cache.peek("c").is_some());
        assert!(cache.cached_bytes() <= 12);
        // Oversized entries are returned but not cached.
        let big = ImageData::new(8, 8, vec![0; 256]);
        let returned = cache.insert("big", big);
        assert_eq!(returned.width, 8);
        assert!(cache.peek("big").is_none());
        let before = cache.evictions();
        cache.set_budget(CacheBudget {
            max_bytes: 8,
            max_entries: 8,
            max_texture_bytes: 0,
        });
        assert!(cache.cached_bytes() <= 8);
        assert!(cache.evictions() >= before);
    }

    #[test]
    fn bad_bytes_return_error() {
        let mut cache = ImageCache::new(4);
        let err = cache.load_bytes("bad", b"not an image").unwrap_err();
        assert!(err.to_string().contains("image error"));
        assert_eq!(cache.misses(), 1);
    }

    #[test]
    fn load_path_roundtrip() {
        let dir = std::env::temp_dir().join(format!("kani-render-img-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.png");
        std::fs::write(&path, test_png(1, 1, [1, 2, 3, 4])).unwrap();
        let mut cache = ImageCache::new(4);
        let data = cache.load_path(&path).unwrap();
        assert_eq!(data.pixel(0, 0), Some([1, 2, 3, 4]));
        let source = ImageSource::from_path(&path);
        let (_, hit) = cache.load_source(&source).unwrap();
        assert!(hit);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn decode_limits_and_downscale() {
        let bytes = test_png(32, 16, [10, 20, 30, 255]);
        let mut limits = ImageDecodeLimits::default();
        limits.max_dimension = 8;
        let err = decode_image_bytes_with_limits(&bytes, &limits).unwrap_err();
        assert!(err.to_string().contains("max dimension"), "{err}");
        limits.max_dimension = 64;
        limits.max_pixels = 100;
        let err = decode_image_bytes_with_limits(&bytes, &limits).unwrap_err();
        assert!(err.to_string().contains("max pixels"), "{err}");
        limits.max_pixels = 0;
        limits.downscale_max = Some((16, 16));
        let scaled = decode_image_bytes_with_limits(&bytes, &limits).unwrap();
        assert_eq!((scaled.width, scaled.height), (16, 8));
        assert_eq!(scaled.byte_len(), 16 * 8 * 4);

        let mut cache = ImageCache::new(4);
        let mut limits = ImageDecodeLimits::default();
        limits.max_dimension = 8;
        cache.set_decode_limits(limits);
        let err = cache.load_bytes("too-big", &bytes).unwrap_err();
        assert!(err.to_string().contains("max dimension"), "{err}");
    }

    struct FakeLoader;
    impl ImageLoader for FakeLoader {
        fn load(&self, source: &ImageSource) -> Result<ImageData, ImageError> {
            match source {
                ImageSource::Url(url) if url.starts_with("mem://") => Ok(ImageData {
                    width: 1,
                    height: 1,
                    rgba: Arc::from(vec![1, 2, 3, 4].into_boxed_slice()),
                }),
                ImageSource::Url(url) => Err(ImageError::new(format!("unknown url {url}"))),
                _ => Err(ImageError::new("fake loader only handles urls")),
            }
        }
    }

    #[test]
    fn url_sources_use_injected_loader_lazily() {
        let mut cache = ImageCache::new(4);
        let source = ImageSource::from_url("mem://pixel");
        let err = cache.load_source(&source).unwrap_err();
        assert!(err.to_string().contains("no ImageLoader"), "{err}");
        cache.set_loader(Arc::new(FakeLoader));
        let data = cache.load_source(&source).unwrap().0;
        assert_eq!(data.pixel(0, 0), Some([1, 2, 3, 4]));
        let (again, hit) = cache.load_source(&source).unwrap();
        assert!(hit);
        assert!(Arc::ptr_eq(&data, &again));
        let bad = ImageSource::from_url("http://example.invalid/x.png");
        assert!(cache.load_source(&bad).is_err());
        // No GPU or network access: only the fake loader was called.
        assert_eq!(cache.len(), 1);
    }
}

#[cfg(test)]
mod simd_kernel_tests {
    use super::*;

    fn ref_downsample_half(data: &ImageData) -> ImageData {
        let nw = (data.width / 2).max(1);
        let nh = (data.height / 2).max(1);
        let mut out = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                let mut acc = [0u32; 4];
                let mut count = 0u32;
                for dy in 0..2 {
                    for dx in 0..2 {
                        let sx = (x * 2 + dx).min(data.width.saturating_sub(1));
                        let sy = (y * 2 + dy).min(data.height.saturating_sub(1));
                        let idx = ((sy * data.width + sx) * 4) as usize;
                        if idx + 4 <= data.rgba.len() {
                            for c in 0..4 {
                                acc[c] += data.rgba[idx + c] as u32;
                            }
                            count += 1;
                        }
                    }
                }
                let out_idx = ((y * nw + x) * 4) as usize;
                for c in 0..4 {
                    out[out_idx + c] = if count > 0 { (acc[c] / count) as u8 } else { 0 };
                }
            }
        }
        ImageData::new(nw, nh, out)
    }

    #[test]
    fn downsample_half_matches_reference_odd_sizes() {
        for (w, h) in [(1u32, 1u32), (2, 2), (3, 3), (5, 7), (17, 9), (64, 48)] {
            let mut seed = 0x2545F491u64 ^ ((w as u64) << 16) ^ h as u64;
            let rgba: Vec<u8> = (0..(w * h * 4) as usize)
                .map(|_| {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    (seed >> 33) as u8
                })
                .collect();
            let img = ImageData::new(w, h, rgba);
            assert_eq!(downsample_half(&img), ref_downsample_half(&img), "{w}x{h}");
        }
    }

    #[test]
    fn blend_alpha_extremes() {
        // Opaque src over anything -> src exactly.
        let mut dst = [10u8, 20, 30, 40];
        blend_rgba_pixel(&mut dst, Color::new(1.0, 0.0, 0.5, 1.0), 1.0);
        assert_eq!(dst, [255, 0, 128, 255], "{dst:?}");
        // Zero alpha -> unchanged.
        let mut dst = [10u8, 20, 30, 40];
        blend_rgba_pixel(&mut dst, Color::WHITE, 0.0);
        assert_eq!(dst, [10, 20, 30, 40]);
        // Half red over transparent black -> premultiplied un-premult roundtrip.
        let mut dst = [0u8, 0, 0, 0];
        blend_rgba_pixel(&mut dst, Color::new(1.0, 0.0, 0.0, 0.5), 1.0);
        assert_eq!(dst, [255, 0, 0, 128], "{dst:?}");
        // NaN alpha -> clamp01(NaN) comparison false path: sa=NaN, `<=0` false,
        // out_a NaN guarded by <=1e-6 false... assert no panic and finite bytes.
        let mut dst = [1u8, 2, 3, 4];
        blend_rgba_pixel(&mut dst, Color::WHITE, f32::NAN);
        let _ = dst;
        blend_rgba_span(&mut [0u8; 8], Color::WHITE, f32::NAN);
    }

    #[test]
    fn mip_and_blend_benchmark_smoke() {
        let (w, h) = (1024u32, 1024u32);
        let mut seed = 7u64;
        let rgba: Vec<u8> = (0..(w * h * 4) as usize)
            .map(|_| {
                seed = seed
                    .wrapping_mul(2862933555777941757)
                    .wrapping_add(3037000493);
                (seed >> 33) as u8
            })
            .collect();
        let img = ImageData::new(w, h, rgba.clone());
        let t0 = std::time::Instant::now();
        let chain = generate_mip_chain(&img);
        let us = t0.elapsed().as_micros();
        eprintln!("mip chain 1024x1024: {us}us levels={}", chain.len());
        assert!(!chain.is_empty());
        let mut buf = rgba;
        let t1 = std::time::Instant::now();
        blend_rgba_span(&mut buf, Color::new(0.2, 0.4, 0.6, 0.5), 0.9);
        eprintln!("blend span 1M px: {}us", t1.elapsed().as_micros());
    }
}
