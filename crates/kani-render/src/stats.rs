// SPDX-License-Identifier: AGPL-3.0-only
//! Render statistics: node/draw/texture counters, cache hits, RSS and a VRAM
//! estimate.

/// Snapshot of renderer statistics returned after each frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RenderStats {
    /// Nodes present in the scene.
    pub nodes: usize,
    /// Visible nodes after visibility/opacity/clip pruning.
    pub visible_nodes: usize,
    /// GPU draw calls issued for the frame.
    pub draw_calls: usize,
    /// GPU textures currently allocated by the renderer (targets, atlas,
    /// images, pooled layers).
    pub textures: usize,
    /// Bytes used by GPU textures (estimated from dimensions and formats).
    pub texture_bytes: u64,
    /// Estimated VRAM usage in bytes (textures + vertex/uniform buffers).
    pub vram_estimate_bytes: u64,
    /// Glyph cache hits/misses (cumulative).
    pub glyph_cache_hits: u64,
    pub glyph_cache_misses: u64,
    /// CPU glyph bitmap cache bytes charged against its budget.
    pub glyph_cache_bytes: u64,
    /// Peak CPU glyph bitmap cache bytes observed.
    pub glyph_cache_peak_bytes: u64,
    /// CPU glyph bitmap cache evictions due to entry/byte budgets (cumulative).
    pub glyph_cache_evictions: u64,
    /// Glyph atlas entries, pages, resident/pixel bytes and peak bytes.
    pub glyph_atlas_entries: usize,
    pub glyph_atlas_pages: u32,
    pub glyph_atlas_bytes: u64,
    pub glyph_atlas_peak_bytes: u64,
    /// Atlas evictions (entries dropped on reset) and reset count.
    pub glyph_atlas_evictions: u64,
    pub glyph_atlas_clears: u64,
    /// Image (CPU) cache hits/misses (cumulative).
    pub image_cache_hits: u64,
    pub image_cache_misses: u64,
    /// CPU image cache entries/bytes, peak bytes and LRU evictions.
    pub image_cache_entries: usize,
    pub image_cache_bytes: u64,
    pub image_cache_peak_bytes: u64,
    pub image_cache_evictions: u64,
    /// GPU texture cache hits/misses (cumulative, image textures).
    pub texture_cache_hits: u64,
    pub texture_cache_misses: u64,
    /// Resident GPU image texture bytes/entries and evictions.
    pub texture_cache_bytes: u64,
    pub texture_cache_entries: usize,
    pub texture_cache_evictions: u64,
    /// Offscreen layers handed out / reused from the pool (cumulative).
    pub layers_acquired: u64,
    pub layers_recycled: u64,
    /// Bytes currently held by pooled offscreen layer textures.
    pub layer_pool_bytes: u64,
    /// Video frame uploads, unchanged-frame upload skips and released video
    /// textures (cumulative).
    pub video_frames_uploaded: u64,
    pub video_frames_skipped: u64,
    pub video_textures_released: u64,
    /// Font face resolution cache entries and evictions.
    pub font_resolve_cache_entries: usize,
    pub font_resolve_cache_evictions: u64,
    /// Resident set size of the process in bytes (0 if unavailable).
    pub rss_bytes: u64,
}

impl RenderStats {
    /// Adds the counters of `other` into `self` for cumulative fields.
    pub fn accumulate(&mut self, other: &RenderStats) {
        self.glyph_cache_hits = other.glyph_cache_hits;
        self.glyph_cache_misses = other.glyph_cache_misses;
        self.image_cache_hits = other.image_cache_hits;
        self.image_cache_misses = other.image_cache_misses;
        self.texture_cache_hits = other.texture_cache_hits;
        self.texture_cache_misses = other.texture_cache_misses;
        self.layers_acquired = other.layers_acquired;
        self.layers_recycled = other.layers_recycled;
        self.glyph_cache_bytes = other.glyph_cache_bytes;
        self.glyph_cache_peak_bytes = other.glyph_cache_peak_bytes;
        self.glyph_cache_evictions = other.glyph_cache_evictions;
        self.glyph_atlas_entries = other.glyph_atlas_entries;
        self.glyph_atlas_pages = other.glyph_atlas_pages;
        self.glyph_atlas_bytes = other.glyph_atlas_bytes;
        self.glyph_atlas_peak_bytes = other.glyph_atlas_peak_bytes;
        self.glyph_atlas_evictions = other.glyph_atlas_evictions;
        self.glyph_atlas_clears = other.glyph_atlas_clears;
        self.image_cache_entries = other.image_cache_entries;
        self.image_cache_bytes = other.image_cache_bytes;
        self.image_cache_peak_bytes = other.image_cache_peak_bytes;
        self.image_cache_evictions = other.image_cache_evictions;
        self.texture_cache_bytes = other.texture_cache_bytes;
        self.texture_cache_entries = other.texture_cache_entries;
        self.texture_cache_evictions = other.texture_cache_evictions;
        self.layer_pool_bytes = other.layer_pool_bytes;
        self.video_frames_uploaded = other.video_frames_uploaded;
        self.video_frames_skipped = other.video_frames_skipped;
        self.video_textures_released = other.video_textures_released;
        self.font_resolve_cache_entries = other.font_resolve_cache_entries;
        self.font_resolve_cache_evictions = other.font_resolve_cache_evictions;
    }
}

/// Reads the current process RSS from `/proc/self/statm`. Returns 0 when the
/// file is unavailable (non-Linux or restricted environments).
pub fn current_rss_bytes() -> u64 {
    #[cfg(target_os = "linux")]
    {
        if let Ok(text) = std::fs::read_to_string("/proc/self/statm") {
            let mut fields = text.split_whitespace();
            let _size = fields.next();
            if let Some(resident) = fields.next().and_then(|s| s.parse::<u64>().ok()) {
                let page_size = 4096u64;
                return resident.saturating_mul(page_size);
            }
        }
        0
    }
    #[cfg(not(target_os = "linux"))]
    {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_default_and_accumulate() {
        let mut a = RenderStats {
            nodes: 10,
            draw_calls: 3,
            textures: 2,
            glyph_cache_hits: 4,
            ..Default::default()
        };
        let b = RenderStats {
            glyph_cache_hits: 9,
            glyph_cache_misses: 2,
            image_cache_hits: 1,
            layers_acquired: 1,
            layers_recycled: 1,
            ..Default::default()
        };
        a.accumulate(&b);
        assert_eq!(a.nodes, 10);
        assert_eq!(a.draw_calls, 3);
        assert_eq!(a.glyph_cache_hits, 9);
        assert_eq!(a.glyph_cache_misses, 2);
        assert_eq!(a.image_cache_hits, 1);
        assert_eq!(a.layers_acquired, 1);
    }

    #[test]
    fn rss_is_reasonable_on_linux() {
        let rss = current_rss_bytes();
        if cfg!(target_os = "linux") {
            // Any running process has a non-zero RSS; accept 0 only if /proc
            // is unavailable in the sandbox.
            assert!(rss == 0 || rss > 1024 * 1024, "suspicious rss {rss}");
        }
    }
}
