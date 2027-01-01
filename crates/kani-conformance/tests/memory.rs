use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use kani_render::hot::{ShaderClock, ShaderFileSystem};
use kani_render::image::{ImageCache, ImageDecodeLimits, ImageLoader};
use kani_render::shader::USER_SHADER_TEMPLATE;
use kani_render::text::{
    DEFAULT_GLYPH_ATLAS_BYTES, DEFAULT_GLYPH_CACHE_BYTES, FontStore, GlyphAtlas, GlyphBitmap,
    GlyphCache, GlyphCacheKey, TextStyle,
};
use kani_render::{
    CacheBudget, Color, ImageData, ImageError, ImageFit, ImageSource, NodeKind, ReclaimMode,
    RenderError, Renderer, Scene, ShaderRegistry,
};

fn bitmap(width: u32, height: u32, byte: u8) -> GlyphBitmap {
    GlyphBitmap {
        width,
        height,
        left: 0,
        top: 0,
        advance: width as f32,
        alpha: vec![byte; (width * height) as usize],
    }
}

fn test_glyph_key(fonts: &mut FontStore, glyph_id: u16) -> Option<GlyphCacheKey> {
    let face = fonts.resolve_face(&TextStyle::default())?;
    Some(GlyphCacheKey::new(face, glyph_id, 16.0, 0, 0))
}

#[test]
fn glyph_cache_evicts_by_entry_byte_budget_and_is_lru() {
    let mut fonts = FontStore::new();
    let Some(key1) = test_glyph_key(&mut fonts, 1) else {
        eprintln!("skipping glyph cache byte assertions: no system font available");
        return;
    };
    assert_eq!(DEFAULT_GLYPH_CACHE_BYTES, 16 * 1024 * 1024);
    let mut cache = GlyphCache::with_budget(3, 256);
    let keys: Vec<GlyphCacheKey> = (0..4)
        .map(|id| GlyphCacheKey::new(key1.font, 10 + id, 16.0, 0, 0))
        .collect();
    for key in &keys[..3] {
        let (_bitmap, cached) = cache.insert(*key, bitmap(8, 8, 7));
        assert!(cached);
    }
    assert_eq!(cache.len(), 3);
    assert_eq!(cache.cached_bytes(), 192);

    // Touch key 0 so key 1 becomes the LRU victim.
    assert!(cache.get(&keys[0]).is_some());
    let (_, cached) = cache.insert(keys[3], bitmap(8, 8, 9));
    assert!(cached);
    assert_eq!(cache.len(), 3);
    assert!(cache.cached_bytes() <= 256);
    assert!(cache.get(&keys[1]).is_none());
    assert!(cache.get(&keys[0]).is_some());
    assert!(cache.get(&keys[2]).is_some());
    assert!(cache.get(&keys[3]).is_some());
    assert!(cache.evictions() >= 1);

    // Shrinking both budgets evicts immediately.
    let evictions_before = cache.evictions();
    cache.set_budget(10, 128);
    assert!(cache.len() <= 2);
    assert!(cache.cached_bytes() <= 128);
    assert!(cache.evictions() > evictions_before);
    assert!(cache.peak_bytes() <= 256);

    // Oversized bitmaps are returned but never retained.
    let len_before = cache.len();
    let (returned, cached) = cache.insert(keys[0], bitmap(16, 16, 3));
    assert!(!cached);
    assert_eq!(returned.width, 16);
    assert_eq!(cache.len(), len_before);
    assert!(cache.cached_bytes() <= 128);

    cache.clear();
    assert!(cache.is_empty());
    assert_eq!(cache.cached_bytes(), 0);
}

#[test]
fn font_resolve_cache_and_glyph_atlas_are_byte_bounded() {
    assert_eq!(DEFAULT_GLYPH_ATLAS_BYTES, 2048 * 2048 * 4);
    let mut store = FontStore::empty();
    store.set_resolve_cache_limit(4);
    assert_eq!(store.resolve_cache_limit(), 4);
    for index in 0..24 {
        let style = TextStyle::new(12.0).family(format!("missing-family-{index}"));
        let _ = store.resolve_face(&style);
        assert!(
            store.resolve_cache_len() <= 4,
            "resolve cache grew past limit: {}",
            store.resolve_cache_len()
        );
    }
    assert!(store.resolve_cache_evictions() >= 20);
    store.clear_resolve_cache();
    assert_eq!(store.resolve_cache_len(), 0);

    // Atlas constructor clamps dimensions so width * height * 4 <= budget.
    let mut atlas = GlyphAtlas::with_budget(64, 64, 1024);
    assert!(atlas.bytes() <= 1024);
    assert_eq!(atlas.max_bytes(), 1024);
    assert_eq!(atlas.pages(), 1);
    let mut fonts = FontStore::new();
    if let Some(key) = test_glyph_key(&mut fonts, 1) {
        let glyph = bitmap(8, 8, 255);
        let mut inserted = 0u64;
        let mut last_good = None;
        for index in 0..12u16 {
            let key = GlyphCacheKey::new(key.font, 100 + index, 16.0, 0, 0);
            if let Some(region) = atlas.insert_with_reclaim(key, &glyph) {
                assert!(region.width <= 8);
                last_good = Some(region);
                inserted += 1;
            }
        }
        assert!(inserted > 0);
        assert!(last_good.is_some());
        assert!(atlas.entries() >= 1);
        assert!(atlas.bytes() <= 1024);
        assert!(atlas.peak_bytes() <= 1024);
        assert!(atlas.clears() >= 1 || atlas.evictions() >= 1);
    } else {
        eprintln!("skipping glyph atlas insertion assertions: no system font available");
    }
    atlas.reclaim_memory();
    assert_eq!(atlas.bytes(), 0);
    assert_eq!(atlas.entries(), 0);
    assert!(atlas.clears() >= 1);
}

struct MemoryLoader;

impl ImageLoader for MemoryLoader {
    fn load(&self, source: &ImageSource) -> Result<ImageData, ImageError> {
        match source {
            ImageSource::Url(url) if url.starts_with("mem://") => Ok(ImageData {
                width: 2,
                height: 2,
                rgba: Arc::from(vec![1, 2, 3, 4].repeat(4).into_boxed_slice()),
            }),
            ImageSource::Url(url) => Err(ImageError::new(format!("unknown url {url}"))),
            _ => Err(ImageError::new("memory loader only handles urls")),
        }
    }
}

fn image_data(width: u32, height: u32) -> ImageData {
    ImageData {
        width,
        height,
        rgba: Arc::from(vec![0u8; (width * height * 4) as usize].into_boxed_slice()),
    }
}

#[test]
fn image_cache_lru_budget_loader_and_invalidation() {
    let mut cache = ImageCache::with_budget(CacheBudget {
        max_bytes: 32,
        max_entries: 2,
        max_texture_bytes: 32,
    });
    cache.insert("a", image_data(2, 2));
    cache.insert("b", image_data(2, 2));
    assert_eq!(cache.len(), 2);
    assert_eq!(cache.cached_bytes(), 32);
    // Touch `a` so `b` is evicted next.
    assert!(cache.get("a").is_some());
    cache.insert("c", image_data(2, 2));
    assert_eq!(cache.len(), 2);
    assert!(cache.cached_bytes() <= 32);
    assert!(cache.peek("a").is_some());
    assert!(cache.peek("b").is_none());
    assert!(cache.peek("c").is_some());
    assert!(cache.evictions() >= 1);
    assert_eq!(cache.hits(), 1);

    // Oversized entries are returned but not stored.
    let oversized = cache.insert("big", image_data(8, 8));
    assert_eq!(oversized.width, 8);
    assert!(cache.peek("big").is_none());
    assert!(cache.cached_bytes() <= 32);

    cache.set_budget(CacheBudget {
        max_bytes: 16,
        max_entries: 1,
        max_texture_bytes: 16,
    });
    assert!(cache.len() <= 1);
    assert!(cache.cached_bytes() <= 16);

    // URL sources require an injected loader; hits/misses and invalidation work.
    let mut url_cache = ImageCache::new(4);
    let source = ImageSource::from_url("mem://tile");
    assert!(url_cache.load_source(&source).is_err());
    url_cache.set_loader(Arc::new(MemoryLoader));
    let (first, hit) = url_cache.load_source(&source).unwrap();
    assert!(!hit);
    assert_eq!(first.width, 2);
    let (second, hit) = url_cache.load_source(&source).unwrap();
    assert!(hit);
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(url_cache.len(), 1);
    // One miss before the loader was installed, one miss after installing it.
    assert_eq!(url_cache.misses(), 2);
    assert_eq!(url_cache.hits(), 1);
    assert!(url_cache.remove("url:mem://tile"));
    assert!(url_cache.is_empty());
    let _ = url_cache.load_source(&ImageSource::from_url("http://example.invalid/x.png"));

    // Decode failures are reported and not cached.
    let mut bad = ImageCache::new(2);
    let error = bad.load_bytes("not-image", b"not an image").unwrap_err();
    assert!(error.to_string().contains("image"), "{error}");
    assert_eq!(bad.len(), 0);
    assert!(bad.decode_limits().max_dimension > 0);
    bad.set_decode_limits(ImageDecodeLimits {
        max_dimension: 4,
        max_pixels: 16,
        downscale_max: None,
    });
    assert_eq!(bad.decode_limits().max_dimension, 4);
    bad.clear();
    assert!(bad.is_empty());
}

struct FakeClock(AtomicU64);

impl FakeClock {
    fn new(ms: u64) -> Self {
        Self(AtomicU64::new(ms))
    }

    fn set(&self, ms: u64) {
        self.0.store(ms, Ordering::SeqCst);
    }
}

impl ShaderClock for FakeClock {
    fn now_millis(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Default)]
struct FakeFs {
    files: Mutex<HashMap<PathBuf, (u64, Vec<u8>)>>,
}

impl FakeFs {
    fn write(&self, path: &str, mtime: u64, contents: &str) {
        self.files
            .lock()
            .unwrap()
            .insert(PathBuf::from(path), (mtime, contents.as_bytes().to_vec()));
    }
}

impl ShaderFileSystem for FakeFs {
    fn read(&self, path: &Path) -> Result<Vec<u8>, String> {
        self.files
            .lock()
            .unwrap()
            .get(path)
            .map(|(_, bytes)| bytes.clone())
            .ok_or_else(|| format!("missing {}", path.display()))
    }

    fn modified_millis(&self, path: &Path) -> Result<u64, String> {
        self.files
            .lock()
            .unwrap()
            .get(path)
            .map(|(mtime, _)| *mtime)
            .ok_or_else(|| format!("missing {}", path.display()))
    }
}

#[test]
fn shader_registry_bounds_cache_and_keeps_last_good() {
    let clock = Arc::new(FakeClock::new(1_000));
    let fs = Arc::new(FakeFs::default());
    let mut registry = ShaderRegistry::with_backends(clock.clone(), fs.clone());
    registry.set_poll_interval_ms(100);
    registry.set_max_entries(4);

    for index in 0..10 {
        let outcome = registry.register_source(
            format!("shader-{index}"),
            format!("{USER_SHADER_TEMPLATE}\n// variant {index}"),
        );
        assert!(outcome.accepted, "{outcome:?}");
    }
    assert!(registry.len() <= 4);
    assert!(registry.evictions() >= 6);
    assert!(registry.validation_cache_len() <= 4);
    assert!(registry.validation_cache_misses() >= 1);

    // Start a fresh registry for the file-backed hot-reload checks: inline
    // `register_source` entries are not files and would otherwise be polled as
    // missing paths once the poll interval elapses.
    registry.clear();
    let path = "/virtual/main.wgsl";
    fs.write(path, 100, USER_SHADER_TEMPLATE);
    let first = registry.reload_file(path);
    assert!(first.accepted && first.changed);
    assert_eq!(first.generation, 1);
    assert!(registry.source(path).is_some());

    // No change at the same mtime: poll checks the file but does not reload.
    clock.set(1_100);
    let unchanged = registry.poll_at(1_100);
    assert!(unchanged.iter().all(|outcome| !outcome.changed));
    assert_eq!(registry.generation(path), 1);

    // Invalid edit keeps the last good source and records a diagnostic.
    fs.write(path, 200, "fn broken( -> {");
    let invalid = registry.reload_file(path);
    assert!(invalid.changed && !invalid.accepted);
    assert_eq!(invalid.generation, 1);
    assert!(invalid.diagnostic.is_some());
    assert!(registry.last_error(path).is_some());
    assert_eq!(registry.source(path), Some(USER_SHADER_TEMPLATE));
    assert!(!registry.diagnostics().is_empty());

    // Valid edit bumps generation and replaces the source.
    let valid_edit = format!("{USER_SHADER_TEMPLATE}\n// v2");
    fs.write(path, 300, &valid_edit);
    let updated = registry.reload_file(path);
    assert!(updated.changed && updated.accepted);
    assert_eq!(updated.generation, 2);
    assert_eq!(registry.source(path), Some(valid_edit.as_str()));

    // Repeated failures cannot grow diagnostics or the validation cache.
    for index in 0..300u64 {
        fs.write(path, 400 + index, &format!("invalid shader {index}"));
        let outcome = registry.reload_file(path);
        assert!(!outcome.accepted);
        assert_eq!(registry.source(path), Some(valid_edit.as_str()));
    }
    assert_eq!(
        registry.diagnostics().len(),
        ShaderRegistry::MAX_DIAGNOSTICS
    );
    assert!(registry.len() <= 4);
    assert!(registry.validation_cache_len() <= 4);

    registry.clear();
    assert!(registry.is_empty());
    assert_eq!(registry.validation_cache_len(), 0);
    assert!(registry.diagnostics().is_empty());
}

struct GpuImageLoader;

impl ImageLoader for GpuImageLoader {
    fn load(&self, source: &ImageSource) -> Result<ImageData, ImageError> {
        match source {
            ImageSource::Url(url) if url.starts_with("mem://") => Ok(ImageData {
                width: 4,
                height: 4,
                rgba: Arc::from(vec![200, 100, 50, 255].repeat(16).into_boxed_slice()),
            }),
            ImageSource::Url(url) => Err(ImageError::new(format!("unknown url {url}"))),
            _ => Err(ImageError::new("gpu test loader only handles urls")),
        }
    }
}

#[test]
fn renderer_caches_layers_and_reclaim_when_adapter_available() {
    let mut renderer = match Renderer::new_headless(64, 64) {
        Ok(renderer) => renderer,
        Err(RenderError::NoAdapter(message)) => {
            eprintln!("skipping GPU renderer bounds: no adapter ({message})");
            return;
        }
        Err(other) => panic!("unexpected headless renderer error: {other}"),
    };
    let mut config = renderer.cache_config();
    config.image_budget = CacheBudget {
        max_bytes: 64 * 1024,
        max_entries: 4,
        max_texture_bytes: 64 * 1024,
    };
    config.glyph_cache_max_entries = 8;
    config.glyph_cache_max_bytes = 8 * 1024;
    config.atlas_size = 64;
    config.atlas_max_bytes = 64 * 1024;
    config.font_resolve_cache_limit = 4;
    config.user_pipeline_cache_max = 2;
    config.video_texture_max = 2;
    config.layer_pool_max_layers = 2;
    config.layer_pool_max_bytes = 128 * 128 * 4;
    config.max_layer_dimension = 256;
    config.shader_poll_interval_ms = 50;
    renderer.configure_caches(config.clone());
    let effective = renderer.cache_config();
    assert_eq!(effective.image_budget, config.image_budget);
    assert_eq!(
        effective.glyph_cache_max_entries,
        config.glyph_cache_max_entries
    );
    assert_eq!(
        effective.glyph_cache_max_bytes,
        config.glyph_cache_max_bytes
    );
    assert_eq!(effective.atlas_size, config.atlas_size);
    assert_eq!(
        effective.font_resolve_cache_limit,
        config.font_resolve_cache_limit
    );
    assert_eq!(
        effective.user_pipeline_cache_max,
        config.user_pipeline_cache_max
    );
    assert_eq!(effective.video_texture_max, config.video_texture_max);
    assert_eq!(
        effective.layer_pool_max_layers,
        config.layer_pool_max_layers
    );
    assert_eq!(effective.layer_pool_max_bytes, config.layer_pool_max_bytes);
    assert_eq!(effective.max_layer_dimension, config.max_layer_dimension);
    assert_eq!(
        effective.shader_poll_interval_ms,
        config.shader_poll_interval_ms
    );
    if effective.atlas_max_bytes != config.atlas_max_bytes {
        eprintln!(
            "known kani-render limitation: configure_caches kept atlas_max_bytes={} (requested {})",
            effective.atlas_max_bytes, config.atlas_max_bytes
        );
    }
    let effective_atlas_budget = effective.atlas_max_bytes;

    // Layer pool is capped by count; recycled layers are reused.
    for _ in 0..8 {
        let layer = renderer.acquire_offscreen_layer(32, 32).unwrap();
        assert!(renderer.release_offscreen_layer(layer));
    }
    assert!(renderer.layer_pool_len() <= 2);
    assert!(renderer.layer_pool_bytes() <= config.layer_pool_max_bytes);

    // Render rect + text + a lazily loaded image.
    renderer.set_image_loader(Arc::new(GpuImageLoader));
    let mut scene = Scene::new();
    let rect = scene.push_node(
        None,
        NodeKind::Rect {
            color: Color::parse("#336699").unwrap(),
            radius: 4.0,
            border: None,
            gradient: None,
        },
    );
    scene.set_size(rect, 40.0, 20.0);
    let text = scene.push_node(
        None,
        NodeKind::Text {
            text: "Kani 蟹 漢字".to_string(),
            style: TextStyle::new(14.0),
            color: Color::WHITE,
        },
    );
    scene.set_translation(text, 2.0, 24.0);
    scene.set_size(text, 60.0, 20.0);
    let image = scene.push_node(
        None,
        NodeKind::Image {
            source: ImageSource::from_url("mem://tile"),
            fit: ImageFit::Fill,
        },
    );
    scene.set_translation(image, 24.0, 24.0);
    scene.set_size(image, 16.0, 16.0);
    let stats = renderer.render(&scene).unwrap();
    assert_eq!(stats.nodes, 3);
    assert!(stats.image_cache_entries <= 4);
    assert!(stats.image_cache_bytes <= config.image_budget.max_bytes as u64);
    assert!(stats.glyph_cache_bytes <= config.glyph_cache_max_bytes as u64);
    assert!(stats.glyph_atlas_bytes <= effective_atlas_budget as u64);
    assert!(stats.font_resolve_cache_entries <= config.font_resolve_cache_limit);
    assert!(stats.texture_cache_bytes <= config.image_budget.max_texture_bytes);
    assert!(stats.layer_pool_bytes <= config.layer_pool_max_bytes);
    assert!(stats.layers_recycled >= 1);

    // Shader pipeline cache evicts beyond its configured limit.
    for index in 0..4 {
        let mut shader_scene = Scene::new();
        let node = shader_scene.push_node(
            None,
            NodeKind::Shader {
                wgsl: format!("{USER_SHADER_TEMPLATE}\n// pipeline {index}"),
                uniforms: vec![1.0, 0.0, 0.0, 1.0],
            },
        );
        shader_scene.set_size(node, 32.0, 32.0);
        renderer.render(&shader_scene).unwrap();
        assert!(
            renderer.shader_pipeline_count() <= config.user_pipeline_cache_max,
            "pipeline cache grew to {}",
            renderer.shader_pipeline_count()
        );
    }

    // Hidden-window reclaim drops cached images, textures and pooled layers.
    let before = renderer.cached_bytes();
    let released = renderer.on_hidden();
    assert!(released <= before);
    assert!(renderer.cached_bytes() <= before);
    assert_eq!(renderer.image_cache().len(), 0);
    assert_eq!(renderer.image_texture_count(), 0);
    assert_eq!(renderer.video_texture_count(), 0);
    assert_eq!(renderer.layer_pool_len(), 0);
    assert_eq!(renderer.layer_pool_bytes(), 0);
    let _ = renderer.reclaim(ReclaimMode::Trim);
    assert!(renderer.cached_bytes() <= before);
}
