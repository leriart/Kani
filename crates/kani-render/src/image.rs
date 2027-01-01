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
use crate::shape::{parse_svg_path, tessellate, LineCap, LineJoin, PathCommand, ShapePath, Stroke};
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
    pub rgba: Vec<u8>,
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
    let format = image::guess_format(bytes)
        .map_err(|e| ImageError::new(format!("decode failed: {e}")))?;
    let reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let (width, height) = reader
        .into_dimensions()
        .map_err(|e| ImageError::new(format!("decode failed: {e}")))?;
    if width == 0 || height == 0 {
        return Err(ImageError::new("decode failed: empty image dimensions"));
    }
    if limits.max_dimension > 0
        && (width > limits.max_dimension || height > limits.max_dimension)
    {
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
            let scale = (max_w as f64 / rgba.width() as f64)
                .min(max_h as f64 / rgba.height() as f64);
            let new_w = ((rgba.width() as f64 * scale).round() as u32).max(1);
            let new_h = ((rgba.height() as f64 * scale).round() as u32).max(1);
            let resized = image::imageops::resize(
                &rgba,
                new_w,
                new_h,
                image::imageops::FilterType::Triangle,
            );
            return Ok(ImageData {
                width: new_w,
                height: new_h,
                rgba: resized.into_raw(),
            });
        }
    }
    Ok(ImageData {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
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
    pub fn load_source(&mut self, source: &ImageSource) -> Result<(Arc<ImageData>, bool), ImageError> {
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
    let format = image::guess_format(bytes)
        .map_err(|e| ImageError::new(format!("decode failed: {e}")))?;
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
    if limits.max_dimension > 0
        && (width > limits.max_dimension || height > limits.max_dimension)
    {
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
            rgba: buffer.into_raw(),
        };
        if let Some((max_w, max_h)) = limits.downscale_max {
            let (max_w, max_h) = (max_w.max(1), max_h.max(1));
            if image.width > max_w || image.height > max_h {
                let scale = (max_w as f64 / image.width as f64)
                    .min(max_h as f64 / image.height as f64);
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
    let src = image::RgbaImage::from_raw(data.width, data.height, data.rgba.clone())
        .ok_or_else(|| ImageError::new("invalid source RGBA buffer"))?;
    let resized = image::imageops::resize(
        &src,
        width,
        height,
        image::imageops::FilterType::Triangle,
    );
    Ok(ImageData {
        width,
        height,
        rgba: resized.into_raw(),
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
        rgba: out,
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
    let text = std::str::from_utf8(bytes)
        .map_err(|_| ImageError::new("SVG is not valid UTF-8"))?;
    decode_svg_text(text, None, None, limits)
}

/// Renders SVG bytes at an explicit target size.
pub fn decode_svg_bytes_with_size(
    bytes: &[u8],
    width: u32,
    height: u32,
) -> Result<ImageData, ImageError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| ImageError::new("SVG is not valid UTF-8"))?;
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
    if value.is_empty() || value.eq_ignore_ascii_case("none") || value.eq_ignore_ascii_case("transparent") {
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
            "scale" if !nums.is_empty() => {
                SvgMat::scale(nums[0], *nums.get(1).unwrap_or(&nums[0]))
            }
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
                push_child(&mut stack, &mut root, SvgChild::Text(text_chunk.to_string()));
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
                if first && !universal && sel.tag.is_none() && sel.id.is_none() && sel.classes.is_empty() {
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
    parse_svg_color_attr(v).map(SvgPaint::Color).unwrap_or(SvgPaint::None)
}

fn parse_svg_color_attr(value: &str) -> Option<Color> {
    let v = value.trim();
    if v.starts_with('#') {
        return Color::parse_css_hex(v).ok().or_else(|| Color::parse(v).ok());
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

fn apply_svg_decls(
    style: &mut SvgStyle,
    decls: &[(String, String)],
    diagnostics: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> (f32, bool, bool, Option<SvgMat>, Option<String>, Option<String>) {
    let mut opacity = 1.0f32;
    let mut display = true;
    let mut visible = true;
    let mut transform: Option<SvgMat> = None;
    let mut clip_path = None;
    let mut filter = None;
    for (key, value) in decls {
        let value = value.trim();
        match key.as_str() {
            "style" => {
                let nested = parse_decl_list(value);
                let (op, disp, vis, tr, cp, fl) =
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
                    .and_then(|t| t.trim().trim_matches(|c| c == '\'' || c == '"').strip_prefix('#'))
                {
                    clip_path = Some(id.to_string());
                }
            }
            "filter" => {
                if !value.eq_ignore_ascii_case("none") {
                    filter = Some(value.to_string());
                }
            }
            "mask" => {
                if value.eq_ignore_ascii_case("none") {
                    clip_path = None;
                } else if let Some(id) = value
                    .find("url(")
                    .and_then(|s| value[s + 4..].find(')').map(|e| &value[s + 4..s + 4 + e]))
                    .and_then(|t| t.trim().trim_matches(|c| c == '\'' || c == '"').strip_prefix('#'))
                {
                    // Basic white-shape masks use the same coverage geometry
                    // as clipping paths.
                    clip_path = Some(id.to_string());
                } else {
                    diagnostics.push(format!(
                        "SVG mask value {value:?} is not a url(#id) reference"
                    ));
                }
            }
            _ => {}
        }
    }
    if let Some(f) = &filter {
        let msg = format!("SVG filter is not supported: {f}");
        diagnostics.push(msg.clone());
        errors.push(msg);
    }
    (opacity, display, visible, transform, clip_path, filter)
}

fn compute_svg_style<'a>(
    node: &SvgNode,
    parent: &SvgStyle,
    ancestors: &[&SvgNode],
    rules: &[CssRule],
    diagnostics: &mut Vec<String>,
    errors: &mut Vec<String>,
) -> (SvgStyle, f32, bool, Option<SvgMat>, Option<String>) {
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
    let (opacity, display, visible, transform, clip_path, _filter) =
        apply_svg_decls(&mut style, &decls, diagnostics, errors);
    let hidden = !display || !visible;
    (style, opacity, hidden, transform, clip_path)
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
            stops,
        } => crate::color::Gradient::Radial {
            center: m.point(*center),
            radius: radius * scale,
            stops: stops.clone(),
        },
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
        let SvgChild::Element(el) = child else { continue };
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
                el.attrs
                    .get("style")
                    .and_then(|s| {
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
            Some(v) => parse_svg_length(v, if object_bbox { 1.0 } else { bbox_ref }).unwrap_or(default),
            None => default,
        }
    };
    let map_x = |x: f32| if object_bbox { bbox[0] + x * bbox[2] } else { x };
    let map_y = |y: f32| if object_bbox { bbox[1] + y * bbox[3] } else { y };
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
        let mut center = [map_x(cx), map_y(cy)];
        let mut radius = if object_bbox { r * bbox[2] } else { r };
        if (fx - cx).abs() > 1e-4 || (fy - cy).abs() > 1e-4 {
            diagnostics.push(format!(
                "SVG radial gradient #{id} focal point is approximated by its center"
            ));
        }
        center = grad_mat.point(center);
        radius *= grad_mat.scale_factor();
        crate::color::Gradient::Radial {
            center,
            radius: radius.abs().max(1e-4),
            stops,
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
                            stops,
                        } => crate::color::Gradient::Radial {
                            center,
                            radius,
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
                            stops,
                        } => crate::color::Gradient::Radial {
                            center,
                            radius,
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
        crate::color::Gradient::Radial {
            center, radius, ..
        } => {
            let dx = p[0] - center[0];
            let dy = p[1] - center[1];
            let d2 = dx.mul_add(dx, dy * dy);
            // Visual falloff: hardware rsqrt+Newton (ε≲1e-5 rel, clamped
            // by stop sampling). Not used for geometry/hit-testing.
            let t = if d2 > 0.0 {
                crate::color::rsqrt_approx_visual(d2) * d2 / radius.abs().max(1e-5)
            } else {
                0.0
            };
            g.sample(t)
        }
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
    let Some(node) = ids.get(id) else { return contours };
    let mut style = SvgStyle::default();
    let mut stack: Vec<SvgStyle> = Vec::new();
    collect_clip_node(node, ctm, ids, rules, &mut style, &mut contours, &mut stack, diagnostics, errors, depth);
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
    let mut decls: Vec<(String, String)> = node.attrs.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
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
    let (_op, _disp, _vis, transform, _clip, _filter) =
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
                    collect_clip_node(el, ctm, ids, rules, &mut st, contours, style_stack, diagnostics, errors, depth + 1);
                }
            }
            let _ = &mut child_parent;
            style_stack.pop();
        }
        "use" => {
            if let Some(href) = node.attrs.get("href").or_else(|| node.attrs.get("xlink:href")) {
                if let Some(id) = href.trim().strip_prefix('#') {
                    if let Some(target) = ids.get(id) {
                        let x = parse_svg_number(node.attrs.get("x").map(String::as_str)).unwrap_or(0.0);
                        let y = parse_svg_number(node.attrs.get("y").map(String::as_str)).unwrap_or(0.0);
                        let ctm = ctm.pre_concat(SvgMat::translate(x, y));
                        let mut st = style.clone();
                        collect_clip_node(target, ctm, ids, rules, &mut st, contours, style_stack, diagnostics, errors, depth + 1);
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
                    collect_clip_node(el, ctm, ids, rules, &mut st, contours, style_stack, diagnostics, errors, depth + 1);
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
    let ascent = layout.metrics.map(|m| m.ascent).unwrap_or(style.font_size * 0.8);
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
    if !ctm.is_translation_scale() {
        diagnostics.push("SVG rotated/skewed text is rendered with an approximate transform".into());
    }
    let scale = ctm.scale_factor();
    let device_size = (style.font_size * scale).max(1.0);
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
        let alpha = match &paint {
            ResolvedPaint::Gradient(_) => color.a,
            _ => color.a,
        };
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
                        color[i] += tri[0].color[i] * w0
                            + tri[1].color[i] * w1
                            + tri[2].color[i] * w2;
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
    let (root_style, root_opacity, root_hidden, root_transform, root_clip_path) =
        compute_svg_style(&root, &defaults, &[], &rules, &mut diagnostics, &mut errors);
    if root_hidden {
        return Ok((
            ImageData {
                width: out_w,
                height: out_h,
                rgba,
            },
            diagnostics,
            errors,
        ));
    }
    let root_ctm = root_ctm.pre_concat(root_transform.unwrap_or(SvgMat::IDENTITY));
    let mut clip = ClipMask::full(out_w, out_h);
    if let Some(clip_id) = root_clip_path {
        let contours = clip_contours(&clip_id, root_ctm, &ids, &rules, &mut diagnostics, &mut errors, 0);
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
            rgba,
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
    if depth > 64 {
        return;
    }
    if matches!(node.name.as_str(), "defs" | "style" | "title" | "desc" | "metadata" | "linearGradient" | "radialGradient" | "clipPath" | "filter" | "script") {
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
        let (new_style, local_op, hidden, transform, clip_path) =
            compute_svg_style(node, &style, ancestors, rules, diagnostics, errors);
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
    let (style, local_opacity, hidden, transform, clip_path) =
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
            let Some(href) = node.attrs.get("href").or_else(|| node.attrs.get("xlink:href")) else {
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
                if let (Some(vb), Some(uw), Some(uh)) = (
                    target.attrs.get("viewbox"),
                    uw,
                    uh,
                ) {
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
            let Some(path) = node_shape_path(node) else { return };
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
            rasterize_svg_fill(
                rgba,
                width,
                height,
                &contours,
                style.fill_rule,
                &fill,
                clip,
            );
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
                let mut st = Stroke::new(
                    style.stroke_width * node_ctm.scale_factor(),
                    stroke_color,
                );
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
/// diagnostics (for example approximated radial focal points). Fatal
/// unsupported features such as filters are still returned as errors by the
/// regular decode APIs and are also reported through `diagnostics` here.
pub fn decode_svg_bytes_with_diagnostics(
    bytes: &[u8],
    width: Option<u32>,
    height: Option<u32>,
) -> Result<(ImageData, Vec<String>), ImageError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| ImageError::new("SVG is not valid UTF-8"))?;
    let limits = ImageDecodeLimits {
        max_dimension: 0,
        max_pixels: 0,
        downscale_max: None,
    };
    let (image, diagnostics, errors) =
        decode_svg_text_internal(text, width, height, &limits)?;
    let mut all = diagnostics;
    all.extend(errors);
    Ok((image, all))
}

#[allow(dead_code)]
fn rasterize_triangle(
    dst: &mut [u8],
    width: u32,
    height: u32,
    tri: &[crate::shape::TriVertex],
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
        cache.insert("a", ImageData { width: 1, height: 1, rgba: vec![0; 4] });
        cache.insert("b", ImageData { width: 1, height: 1, rgba: vec![0; 4] });
        cache.insert("c", ImageData { width: 1, height: 1, rgba: vec![0; 4] });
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
        cache.insert("a", ImageData { width: 1, height: 1, rgba: vec![0; 4] });
        cache.insert("b", ImageData { width: 1, height: 1, rgba: vec![0; 4] });
        // Touch `a` so `b` becomes the LRU victim.
        assert!(cache.get("a").is_some());
        cache.insert("c", ImageData { width: 2, height: 1, rgba: vec![0; 8] });
        assert!(cache.peek("b").is_none());
        assert!(cache.peek("a").is_some());
        assert!(cache.peek("c").is_some());
        assert!(cache.cached_bytes() <= 12);
        // Oversized entries are returned but not cached.
        let big = ImageData { width: 8, height: 8, rgba: vec![0; 256] };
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
                    rgba: vec![1, 2, 3, 4],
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
        ImageData { width: nw, height: nh, rgba: out }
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
            let img = ImageData { width: w, height: h, rgba };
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
                seed = seed.wrapping_mul(2862933555777941757).wrapping_add(3037000493);
                (seed >> 33) as u8
            })
            .collect();
        let img = ImageData { width: w, height: h, rgba: rgba.clone() };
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
