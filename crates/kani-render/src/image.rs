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

use crate::scene::ImageSource;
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
