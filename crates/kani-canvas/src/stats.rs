// SPDX-License-Identifier: AGPL-3.0-only
//! Canvas recording and rasterization statistics.

/// Counters accumulated by a [`crate::Canvas`] across recording and frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CanvasStats {
    /// Display-list commands recorded (state, path and draw commands).
    pub commands_recorded: u64,
    /// Display-list commands replayed by the rasterizer.
    pub commands_replayed: u64,
    /// Paths converted to tiny-skia form (fills, strokes, clips, text).
    pub paths_built: u64,
    /// Fill/stroke/image/text/clear operations executed by the rasterizer.
    pub draw_calls: u64,
    /// Clip operations applied.
    pub clips: u64,
    /// Text runs shaped/rasterized.
    pub text_runs: u64,
    /// Glyphs emitted into paths.
    pub glyphs: u64,
    /// `drawImage` operations executed.
    pub image_draws: u64,
    /// Dirty frames rasterized (cache misses).
    pub frames_rasterized: u64,
    /// Cached frame reuse without re-rasterization (cache hits).
    pub cache_hits: u64,
    /// Cache misses (dirty frames rasterized on demand).
    pub cache_misses: u64,
    /// Bytes produced by rasterized frames.
    pub bytes_rasterized: u64,
}
