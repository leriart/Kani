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
                out[out_idx + c] = if count > 0 {
                    (acc[c] / count) as u8
                } else {
                    0
                };
            }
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

fn transform_svg_path(
    path: &ShapePath,
    min_x: f32,
    min_y: f32,
    sx: f32,
    sy: f32,
    stroke_scale: f32,
) -> ShapePath {
    let map = |p: [f32; 2]| -> [f32; 2] { [(p[0] - min_x) * sx, (p[1] - min_y) * sy] };
    let mut out = ShapePath::new(map(path.start));
    out.fill = path.fill;
    out.stroke = path.stroke.map(|mut stroke| {
        stroke.width = (stroke.width * stroke_scale).max(0.0);
        stroke
    });
    for cmd in &path.commands {
        out.commands.push(match *cmd {
            PathCommand::MoveTo(p) => PathCommand::MoveTo(map(p)),
            PathCommand::LineTo(p) => PathCommand::LineTo(map(p)),
            PathCommand::Arc {
                to,
                rx,
                ry,
                large_arc,
                sweep,
            } => PathCommand::Arc {
                to: map(to),
                rx: rx * sx,
                ry: ry * sy,
                large_arc,
                sweep,
            },
            PathCommand::CubicTo(a, b, c) => {
                PathCommand::CubicTo(map(a), map(b), map(c))
            }
            PathCommand::AngleArc {
                center,
                rx,
                ry,
                start_deg,
                sweep_deg,
            } => PathCommand::AngleArc {
                center: map(center),
                rx: rx * sx,
                ry: ry * sy,
                start_deg,
                sweep_deg,
            },
            PathCommand::Close => PathCommand::Close,
        });
    }
    out
}

fn decode_svg_text(
    text: &str,
    forced_width: Option<u32>,
    forced_height: Option<u32>,
    limits: &ImageDecodeLimits,
) -> Result<ImageData, ImageError> {
    let mut svg_attrs: HashMap<String, String> = HashMap::new();
    let mut raw_paths: Vec<ShapePath> = Vec::new();
    let mut default_fill = Some(Color::BLACK);
    let mut default_stroke: Option<(Color, f32)> = None;
    let mut pos = 0usize;
    while let Some(rel) = text[pos..].find('<') {
        let start = pos + rel;
        let Some(end_rel) = text[start..].find('>') else {
            break;
        };
        let mut body = &text[start + 1..start + end_rel];
        pos = start + end_rel + 1;
        if body.starts_with('!') || body.starts_with('?') {
            if body.starts_with("!--") {
                if let Some(comment_end) = text.find("-->") {
                    pos = comment_end + 3;
                }
            }
            continue;
        }
        let closing = body.starts_with('/');
        if closing {
            continue;
        }
        // Handle simple self-closing marker.
        let _self_closing = body.trim_end().ends_with('/');
        if let Some(stripped) = body.strip_suffix('/') {
            body = stripped;
        }
        let (name, attrs) = parse_svg_attrs(body);
        if name == "svg" {
            svg_attrs.extend(attrs);
            continue;
        }
        let inherited_fill = svg_color(attrs.get("fill").map(|s| s.as_str()), default_fill);
        let has_fill_attr = attrs.contains_key("fill");
        let fill = if has_fill_attr { inherited_fill } else { default_fill };
        let stroke_color = svg_color(
            attrs.get("stroke").map(|s| s.as_str()),
            default_stroke.map(|(c, _)| c),
        );
        let stroke_width = parse_svg_number(attrs.get("stroke-width").map(|s| s.as_str()))
            .unwrap_or_else(|| default_stroke.map(|(_, w)| w).unwrap_or(1.0));
        let opacity = parse_svg_number(attrs.get("opacity").map(|s| s.as_str()))
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        let fill_opacity = parse_svg_number(attrs.get("fill-opacity").map(|s| s.as_str()))
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        let stroke_opacity = parse_svg_number(attrs.get("stroke-opacity").map(|s| s.as_str()))
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        let paint_fill = fill.map(|c| c.with_alpha(c.a * opacity * fill_opacity));
        let paint_stroke = stroke_color.filter(|_| stroke_width > 0.0).map(|c| Stroke {
            width: stroke_width,
            color: c.with_alpha(c.a * opacity * stroke_opacity),
            cap: LineCap::Flat,
            join: LineJoin::Miter,
            miter_limit: 4.0,
            dash: [0.0; 32],
            dash_len: 0,
            dash_offset: 0.0,
        });
        let mut paths: Vec<ShapePath> = Vec::new();
        match name.as_str() {
            "rect" => {
                let x = parse_svg_number(attrs.get("x").map(|s| s.as_str())).unwrap_or(0.0);
                let y = parse_svg_number(attrs.get("y").map(|s| s.as_str())).unwrap_or(0.0);
                let w = parse_svg_number(attrs.get("width").map(|s| s.as_str())).unwrap_or(0.0);
                let h = parse_svg_number(attrs.get("height").map(|s| s.as_str())).unwrap_or(0.0);
                if w > 0.0 && h > 0.0 {
                    let mut path = ShapePath::new([x, y])
                        .line_to([x + w, y])
                        .line_to([x + w, y + h])
                        .line_to([x, y + h])
                        .close();
                    path.fill = paint_fill;
                    path.stroke = paint_stroke;
                    paths.push(path);
                }
            }
            "circle" | "ellipse" => {
                let cx = parse_svg_number(attrs.get("cx").map(|s| s.as_str())).unwrap_or(0.0);
                let cy = parse_svg_number(attrs.get("cy").map(|s| s.as_str())).unwrap_or(0.0);
                let mut rx = parse_svg_number(attrs.get("r").map(|s| s.as_str())).unwrap_or(0.0);
                let mut ry = rx;
                if name == "ellipse" {
                    rx = parse_svg_number(attrs.get("rx").map(|s| s.as_str())).unwrap_or(0.0);
                    ry = parse_svg_number(attrs.get("ry").map(|s| s.as_str())).unwrap_or(0.0);
                }
                if rx > 0.0 && ry > 0.0 {
                    let mut path = ShapePath::new([cx + rx, cy]);
                    path.commands.push(PathCommand::AngleArc {
                        center: [cx, cy],
                        rx,
                        ry,
                        start_deg: 0.0,
                        sweep_deg: 360.0,
                    });
                    path.commands.push(PathCommand::Close);
                    path.fill = paint_fill;
                    path.stroke = paint_stroke;
                    paths.push(path);
                }
            }
            "line" => {
                let x1 = parse_svg_number(attrs.get("x1").map(|s| s.as_str())).unwrap_or(0.0);
                let y1 = parse_svg_number(attrs.get("y1").map(|s| s.as_str())).unwrap_or(0.0);
                let x2 = parse_svg_number(attrs.get("x2").map(|s| s.as_str())).unwrap_or(0.0);
                let y2 = parse_svg_number(attrs.get("y2").map(|s| s.as_str())).unwrap_or(0.0);
                let mut path = ShapePath::new([x1, y1]).line_to([x2, y2]);
                path.fill = None;
                path.stroke = paint_stroke;
                paths.push(path);
            }
            "path" => {
                if let Some(d) = attrs.get("d") {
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
                    path.fill = paint_fill;
                    path.stroke = paint_stroke;
                    paths.push(path);
                }
            }
            "polygon" | "polyline" => {
                if let Some(points) = attrs.get("points") {
                    let nums: Vec<f32> = points
                        .split(|c: char| c.is_whitespace() || c == ',')
                        .filter(|s| !s.is_empty())
                        .filter_map(|s| s.parse::<f32>().ok())
                        .collect();
                    if nums.len() >= 4 {
                        let mut path = ShapePath::new([nums[0], nums[1]]);
                        for pair in nums[2..].chunks_exact(2) {
                            path.commands.push(PathCommand::LineTo([pair[0], pair[1]]));
                        }
                        if name == "polygon" {
                            path.commands.push(PathCommand::Close);
                            path.fill = paint_fill;
                        } else {
                            path.fill = None;
                        }
                        path.stroke = paint_stroke;
                        paths.push(path);
                    }
                }
            }
            "g" => {
                if has_fill_attr {
                    default_fill = inherited_fill;
                }
                if attrs.contains_key("stroke") {
                    default_stroke = stroke_color.map(|c| (c, stroke_width));
                } else if attrs.contains_key("stroke-width") {
                    if let Some((c, _)) = default_stroke {
                        default_stroke = Some((c, stroke_width));
                    }
                }
            }
            _ => {}
        }
        raw_paths.extend(paths);
    }
    if raw_paths.is_empty() && svg_attrs.is_empty() {
        return Err(ImageError::new("SVG document contains no <svg> element"));
    }
    let attr_w = parse_svg_number(svg_attrs.get("width").map(|s| s.as_str()));
    let attr_h = parse_svg_number(svg_attrs.get("height").map(|s| s.as_str()));
    let view_box = svg_attrs.get("viewbox").map(|v| {
        let nums: Vec<f32> = v
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f32>().ok())
            .collect();
        nums
    });
    let (mut min_x, mut min_y, mut vb_w, mut vb_h) = if let Some(vb) = view_box.as_ref() {
        if vb.len() >= 4 && vb[2] > 0.0 && vb[3] > 0.0 {
            (vb[0], vb[1], vb[2], vb[3])
        } else {
            (0.0, 0.0, attr_w.unwrap_or(100.0), attr_h.unwrap_or(100.0))
        }
    } else {
        (0.0, 0.0, attr_w.unwrap_or(100.0), attr_h.unwrap_or(100.0))
    };
    if min_x.is_nan() {
        min_x = 0.0;
    }
    if min_y.is_nan() {
        min_y = 0.0;
    }
    let natural_w = forced_width
        .map(|w| w as f32)
        .or(attr_w)
        .unwrap_or(vb_w)
        .max(1.0);
    let natural_h = forced_height
        .map(|h| h as f32)
        .or(attr_h)
        .unwrap_or(vb_h)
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
    if view_box.is_none() {
        vb_w = attr_w.unwrap_or(vb_w);
        vb_h = attr_h.unwrap_or(vb_h);
    }
    let sx = out_w as f32 / vb_w.max(1e-6);
    let sy = out_h as f32 / vb_h.max(1e-6);
    let stroke_scale = (sx + sy) * 0.5;
    let mut rgba = vec![0u8; (out_w as usize) * (out_h as usize) * 4];
    for path in raw_paths {
        let scaled = transform_svg_path(&path, min_x, min_y, sx, sy, stroke_scale);
        let triangles = tessellate(&scaled, 1.0);
        for tri in triangles.chunks_exact(3) {
            rasterize_triangle(&mut rgba, out_w, out_h, tri);
        }
    }
    Ok(ImageData {
        width: out_w,
        height: out_h,
        rgba,
    })
}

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
