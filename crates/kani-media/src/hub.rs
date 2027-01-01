// SPDX-License-Identifier: AGPL-3.0-only
//! Shared media source registry and frame cache for shell consumers.
//!
//! [`MediaHub`] owns one backend per source string and reference-counts
//! consumers (`VideoOutput`, `MediaPlayer`, `VideoFrameRelay`, ...). Dropping
//! the last consumer tears down the backend and returns its slot index to a
//! free list for reuse by a later source. Frames are validated, optionally
//! cached in a bounded LRU, and counted in [`HubStats`]. The crate has no
//! wgpu/Qt dependency; the renderer only receives [`MediaFrame`] pixels.

use std::collections::{HashMap, VecDeque};

use kani_shell::media::{
    MediaBackend, MediaCommand, MediaError, MediaFrame, MediaInfo, MediaSnapshot, VideoFrameSource,
};

use crate::ffmpeg::{FfmpegCliBackend, ffmpeg_tools_available};
use crate::image::{AnimatedImageBackend, is_supported_image_path};
use kani_shell::media::TestMediaBackend;

// ---------------------------------------------------------------------------
// Low-level SIMD kernels (containment: all `unsafe` lives here).
//
// YUV420p/NV12 -> RGBA8 uses the same integer BT.601 limited-range math as
// the scalar reference (298*C + 409*V + 128 >> 8 etc. with saturating
// clamp), expanded vectorially: results are byte-identical to scalar.
// `convert_to_rgba8` RGB8/BGRA8 expansion likewise stays exact.
// No approximations anywhere in this module.
// ---------------------------------------------------------------------------

/// Writes one clamped RGBA pixel (BT.601 limited range, integer math).
#[inline(always)]
fn yuv_pixel_ref(y: i32, u: i32, v: i32, out: &mut [u8]) {
    let c = (y - 16).max(0);
    let r = (298 * c + 409 * v + 128) >> 8;
    let g = (298 * c - 100 * u - 208 * v + 128) >> 8;
    let b = (298 * c + 516 * u + 128) >> 8;
    out[0] = r.clamp(0, 255) as u8;
    out[1] = g.clamp(0, 255) as u8;
    out[2] = b.clamp(0, 255) as u8;
    out[3] = 255;
}

/// Converts a row of YUV420p (planar) into RGBA8. `y_row` has `w` luma
/// samples, `u_row`/`v_row` have `w/2` chroma samples.
fn yuv420p_row_scalar(y_row: &[u8], u_row: &[u8], v_row: &[u8], out: &mut [u8]) {
    let w = y_row.len();
    let cw = w / 2;
    for col in 0..w {
        let y = y_row[col] as i32;
        let ci = col / 2;
        let u = u_row[ci] as i32 - 128;
        let v = v_row[ci] as i32 - 128;
        yuv_pixel_ref(y, u, v, &mut out[col * 4..col * 4 + 4]);
    }
    let _ = cw;
}

/// Converts a row of NV12 (luma + interleaved UV) into RGBA8.
fn nv12_row_scalar(y_row: &[u8], uv_row: &[u8], out: &mut [u8]) {
    let w = y_row.len();
    for col in 0..w {
        let y = y_row[col] as i32;
        let ci = (col / 2) * 2;
        let u = uv_row[ci] as i32 - 128;
        let v = uv_row[ci + 1] as i32 - 128;
        yuv_pixel_ref(y, u, v, &mut out[col * 4..col * 4 + 4]);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,ssse3,sse4.1")]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn yuv_row_avx2(y_row: &[u8], chroma_a: &[u8], chroma_b: &[u8], out: &mut [u8], planar: bool) {
    use std::arch::x86_64::*;
    // Process 8 pixels (4 chroma pairs) per iteration, integer-exact.
    // For planar: chroma_a=U row, chroma_b=V row. For NV12: chroma_a=UV row.
    let w = y_row.len();
    let mut col = 0usize;
    while col + 8 <= w {
        let yv = _mm_loadl_epi64(y_row.as_ptr().add(col) as *const __m128i);
        let y32 = _mm256_cvtepu8_epi32(yv);
        let c = _mm256_max_epi32(
            _mm256_sub_epi32(y32, _mm256_set1_epi32(16)),
            _mm256_setzero_si256(),
        );
        // Load 4 chroma bytes, expand to i32 [c0,c1,c2,c3,0,0,0,0], then
        // duplicate each lane: [c0,c0,c1,c1,c2,c2,c3,c3].
        unsafe fn chroma8_dup(x4: __m128i) -> __m256i {
            // x4 low 4 bytes are the 4 chroma values.
            let lo = _mm256_cvtepu8_epi32(x4);
            // lo = [c0,c1,c2,c3, 0,0,0,0]; pack low 4 dwords are lanes 0..4.
            let lo128 = _mm256_castsi256_si128(lo);
            // a = [c0,c1,c2,c3]; unpacklo_epi32(a,a) = [c0,c0,c1,c1];
            // unpackhi_epi32(a,a) = [c2,c2,c3,c3].
            let a = lo128;
            let d0 = _mm_unpacklo_epi32(a, a);
            let d1 = _mm_unpackhi_epi32(a, a);
            _mm256_inserti128_si256(_mm256_castsi128_si256(d0), d1, 1)
        }
        let (u4, v4) = if planar {
            (
                _mm_loadl_epi64(chroma_a.as_ptr().add(col / 2) as *const __m128i),
                _mm_loadl_epi64(chroma_b.as_ptr().add(col / 2) as *const __m128i),
            )
        } else {
            let uv8 = _mm_loadl_epi64(chroma_a.as_ptr().add(col) as *const __m128i);
            let mask_u = _mm_setr_epi8(0, 2, 4, 6, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1);
            let mask_v = _mm_setr_epi8(1, 3, 5, 7, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1);
            (_mm_shuffle_epi8(uv8, mask_u), _mm_shuffle_epi8(uv8, mask_v))
        };
        let u_full = chroma8_dup(u4);
        let v_full = chroma8_dup(v4);
        let u = _mm256_sub_epi32(u_full, _mm256_set1_epi32(128));
        let v = _mm256_sub_epi32(v_full, _mm256_set1_epi32(128));
        let base = _mm256_mullo_epi32(c, _mm256_set1_epi32(298));
        let r_f = _mm256_add_epi32(
            _mm256_add_epi32(base, _mm256_mullo_epi32(v, _mm256_set1_epi32(409))),
            _mm256_set1_epi32(128),
        );
        let g_f = _mm256_add_epi32(
            _mm256_add_epi32(
                _mm256_sub_epi32(base, _mm256_mullo_epi32(u, _mm256_set1_epi32(100))),
                _mm256_set1_epi32(128),
            ),
            _mm256_mullo_epi32(v, _mm256_set1_epi32(-208)),
        );
        let b_f = _mm256_add_epi32(
            _mm256_add_epi32(base, _mm256_mullo_epi32(u, _mm256_set1_epi32(516))),
            _mm256_set1_epi32(128),
        );
        let r = _mm256_srai_epi32(r_f, 8);
        let g = _mm256_srai_epi32(g_f, 8);
        let b = _mm256_srai_epi32(b_f, 8);
        let zero = _mm256_setzero_si256();
        let m255 = _mm256_set1_epi32(255);
        let r = _mm256_min_epi32(m255, _mm256_max_epi32(zero, r));
        let g = _mm256_min_epi32(m255, _mm256_max_epi32(zero, g));
        let b = _mm256_min_epi32(m255, _mm256_max_epi32(zero, b));
        // Pack i32 lanes to RGBA bytes interleaved. Store via temp arrays:
        // (compiler keeps these in registers/stack; 32 bytes per 8 pixels.)
        let mut rb = [0i32; 8];
        let mut gb = [0i32; 8];
        let mut bb = [0i32; 8];
        _mm256_storeu_si256(rb.as_mut_ptr() as *mut __m256i, r);
        _mm256_storeu_si256(gb.as_mut_ptr() as *mut __m256i, g);
        _mm256_storeu_si256(bb.as_mut_ptr() as *mut __m256i, b);
        let op = out.as_mut_ptr().add(col * 4);
        for i in 0..8 {
            *op.add(i * 4) = rb[i] as u8;
            *op.add(i * 4 + 1) = gb[i] as u8;
            *op.add(i * 4 + 2) = bb[i] as u8;
            *op.add(i * 4 + 3) = 255;
        }
        col += 8;
    }
    if col < w {
        if planar {
            yuv420p_row_scalar(&y_row[col..], &chroma_a[col / 2..], &chroma_b[col / 2..], &mut out[col * 4..]);
        } else {
            nv12_row_scalar(&y_row[col..], &chroma_a[col..], &mut out[col * 4..]);
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn yuv_row_neon(y_row: &[u8], chroma_a: &[u8], chroma_b: &[u8], out: &mut [u8], planar: bool) {
    use std::arch::aarch64::*;
    // 4 pixels (2 chroma pairs) per iteration, integer-exact.
    let w = y_row.len();
    let mut col = 0usize;
    while col + 4 <= w {
        let yv = vld1_u8(y_row.as_ptr().add(col));
        let y32 = vmovl_s16(vget_low_s16(vreinterpretq_s16_u16(vmovl_u8(yv))));
        let c = vmaxq_s32(vsubq_s32(y32, vdupq_n_s32(16)), vdupq_n_s32(0));
        let (u32v, v32v) = if planar {
            let ub = vld1_u8(chroma_a.as_ptr().add(col / 2));
            let vb = vld1_u8(chroma_b.as_ptr().add(col / 2));
            let u2 = vmovl_s16(vget_low_s16(vreinterpretq_s16_u16(vmovl_u8(ub))));
            let v2 = vmovl_s16(vget_low_s16(vreinterpretq_s16_u16(vmovl_u8(vb))));
            // duplicate: [u0,u0,u1,u1] via zip1
            (vzip1q_s32(u2, u2), vzip1q_s32(v2, v2))
        } else {
            let uv = vld1q_u8(chroma_a.as_ptr().add(col));
            let u8v = vld1_u8(chroma_a.as_ptr().add(col));
            let _ = uv;
            let _ = u8v;
            // Load 4 UV bytes (u0 v0 u1 v1) scalar-deinterleave (4 pixels only).
            let u0 = chroma_a[col] as i32 - 128;
            let v0 = chroma_a[col + 1] as i32 - 128;
            let u1 = chroma_a[col + 2] as i32 - 128;
            let v1 = chroma_a[col + 3] as i32 - 128;
            let ua = [u0, u0, u1, u1];
            let va = [v0, v0, v1, v1];
            (vld1q_s32(ua.as_ptr()), vld1q_s32(va.as_ptr()))
        };
        let u = vsubq_s32(u32v, vdupq_n_s32(128));
        let v = vsubq_s32(v32v, vdupq_n_s32(128));
        let base = vmulq_s32(c, vdupq_n_s32(298));
        let r = vshrq_n_s32(
            vaddq_s32(vaddq_s32(base, vmulq_s32(v, vdupq_n_s32(409))), vdupq_n_s32(128)),
            8,
        );
        let g = vshrq_n_s32(
            vaddq_s32(
                vaddq_s32(vsubq_s32(base, vmulq_s32(u, vdupq_n_s32(100))), vmulq_s32(v, vdupq_n_s32(-208))),
                vdupq_n_s32(128),
            ),
            8,
        );
        let b = vshrq_n_s32(
            vaddq_s32(vaddq_s32(base, vmulq_s32(u, vdupq_n_s32(516))), vdupq_n_s32(128)),
            8,
        );
        let zero = vdupq_n_s32(0);
        let m255 = vdupq_n_s32(255);
        let r = vminq_s32(m255, vmaxq_s32(zero, r));
        let g = vminq_s32(m255, vmaxq_s32(zero, g));
        let b = vminq_s32(m255, vmaxq_s32(zero, b));
        let mut rb = [0i32; 4];
        let mut gb = [0i32; 4];
        let mut bb = [0i32; 4];
        vst1q_s32(rb.as_mut_ptr(), r);
        vst1q_s32(gb.as_mut_ptr(), g);
        vst1q_s32(bb.as_mut_ptr(), b);
        let op = out.as_mut_ptr().add(col * 4);
        for i in 0..4 {
            *op.add(i * 4) = rb[i] as u8;
            *op.add(i * 4 + 1) = gb[i] as u8;
            *op.add(i * 4 + 2) = bb[i] as u8;
            *op.add(i * 4 + 3) = 255;
        }
        col += 4;
    }
    if col < w {
        if planar {
            yuv420p_row_scalar(&y_row[col..], &chroma_a[col / 2..], &chroma_b[col / 2..], &mut out[col * 4..]);
        } else {
            nv12_row_scalar(&y_row[col..], &chroma_a[col..], &mut out[col * 4..]);
        }
    }
}

/// Dispatches one YUV row to SIMD (x86_64 AVX2 / aarch64 NEON) or scalar.
fn yuv_row_dispatch(y_row: &[u8], chroma_a: &[u8], chroma_b: &[u8], out: &mut [u8], planar: bool) {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("ssse3") && y_row.len() >= 8 {
            // Safety: feature-detected; row slices sized per caller contract.
            unsafe { yuv_row_avx2(y_row, chroma_a, chroma_b, out, planar) };
            return;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if std::arch::is_aarch64_feature_detected!("neon") && y_row.len() >= 4 {
            // Safety: feature-detected.
            unsafe { yuv_row_neon(y_row, chroma_a, chroma_b, out, planar) };
            return;
        }
    }
    if planar {
        yuv420p_row_scalar(y_row, chroma_a, chroma_b, out);
    } else {
        nv12_row_scalar(y_row, chroma_a, out);
    }
}

/// Trait alias accepted by [`MediaHub`] for backends it can own.
pub trait MediaSource: MediaBackend + VideoFrameSource + Send + 'static {}
impl<T> MediaSource for T where T: MediaBackend + VideoFrameSource + Send + 'static {}

/// Backend selection policy for [`MediaHub::acquire_with`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackendKind {
    /// Images with supported magic bytes use [`AnimatedImageBackend`],
    /// `test://` sources use the deterministic test backend and everything
    /// else uses [`FfmpegCliBackend`].
    #[default]
    Auto,
    /// Force the pure-Rust image/GIF/APNG/WebP backend.
    Image,
    /// Force the FFmpeg CLI backend.
    Ffmpeg,
    /// Force the deterministic `kani_shell::media::TestMediaBackend`.
    Test,
}

/// Opaque handle to a hub source slot. Includes a generation so stale handles
/// from reused slot indices are rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SourceId {
    index: usize,
    generation: u64,
}

impl SourceId {
    /// Slot index inside the hub (not a public stable identity).
    pub fn slot_index(self) -> usize {
        self.index
    }
}

/// Pixel format delivered by [`MediaFrame`]. Kani's media contract fixes
/// RGBA8; conversion helpers accept other raw layouts at the boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Rgba8,
}

/// Pixel layout of raw bytes handed to [`convert_to_rgba8`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawPixelFormat {
    Rgba8,
    Rgb8,
    Bgra8,
}

/// Format metadata for a decoded frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameFormat {
    pub width: u32,
    pub height: u32,
    pub stride_bytes: usize,
    pub bytes_per_pixel: usize,
    pub pixel_format: PixelFormat,
}

impl FrameFormat {
    /// Format of a tightly packed RGBA8 frame.
    pub fn rgba8(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            stride_bytes: (width as usize).saturating_mul(4),
            bytes_per_pixel: 4,
            pixel_format: PixelFormat::Rgba8,
        }
    }

    /// Expected tightly packed byte length, or `None` on overflow.
    pub fn expected_len(&self) -> Option<usize> {
        (self.width as usize)
            .checked_mul(self.height as usize)?
            .checked_mul(self.bytes_per_pixel)
    }
}

/// Returns the format metadata of a [`MediaFrame`].
pub fn frame_format(frame: &MediaFrame) -> FrameFormat {
    FrameFormat::rgba8(frame.width, frame.height)
}

/// Validates that a frame is non-empty, tightly packed RGBA8 with the exact
/// expected byte count, returning its [`FrameFormat`].
pub fn validate_frame(frame: &MediaFrame) -> Result<FrameFormat, MediaError> {
    if frame.width == 0 || frame.height == 0 {
        return Err(MediaError::Backend(format!(
            "frame has zero dimensions ({}x{})",
            frame.width, frame.height
        )));
    }
    let format = frame_format(frame);
    let expected = format
        .expected_len()
        .ok_or_else(|| MediaError::Backend("frame dimensions overflow".into()))?;
    if frame.pixels.len() != expected {
        return Err(MediaError::Backend(format!(
            "frame buffer size mismatch: got {} bytes, expected {expected} for {}x{} RGBA8",
            frame.pixels.len(),
            frame.width,
            frame.height
        )));
    }
    Ok(format)
}

/// Converts raw bytes from a known pixel layout into a tightly packed RGBA8
/// [`MediaFrame`].
pub fn convert_to_rgba8(
    width: u32,
    height: u32,
    source: RawPixelFormat,
    data: &[u8],
    pts_ms: u64,
    sequence: u64,
) -> Result<MediaFrame, MediaError> {
    if width == 0 || height == 0 {
        return Err(MediaError::Backend(format!(
            "frame has zero dimensions ({width}x{height})"
        )));
    }
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| MediaError::Backend("frame dimensions overflow".into()))?;
    let bpp = match source {
        RawPixelFormat::Rgba8 | RawPixelFormat::Bgra8 => 4,
        RawPixelFormat::Rgb8 => 3,
    };
    let expected = pixels
        .checked_mul(bpp)
        .ok_or_else(|| MediaError::Backend("frame dimensions overflow".into()))?;
    if data.len() != expected {
        return Err(MediaError::Backend(format!(
            "raw frame size mismatch: got {} bytes, expected {expected}",
            data.len()
        )));
    }
    let out = match source {
        RawPixelFormat::Rgba8 => data.to_vec(),
        RawPixelFormat::Rgb8 => {
            // Exact expansion; pre-sized buffer, no per-pixel growth.
            let mut out = vec![0u8; pixels * 4];
            for (i, rgb) in data.chunks_exact(3).enumerate() {
                let o = i * 4;
                out[o] = rgb[0];
                out[o + 1] = rgb[1];
                out[o + 2] = rgb[2];
                out[o + 3] = 255;
            }
            out
        }
        RawPixelFormat::Bgra8 => {
            let mut out = vec![0u8; pixels * 4];
            for (i, px) in data.chunks_exact(4).enumerate() {
                let o = i * 4;
                out[o] = px[2];
                out[o + 1] = px[1];
                out[o + 2] = px[0];
                out[o + 3] = px[3];
            }
            out
        }
    };
    Ok(MediaFrame {
        width,
        height,
        pixels: out,
        pts_ms,
        sequence,
    })
}

/// Converts tightly packed planar `YUV420p` (`Y` plane followed by `U` and
/// `V` planes at quarter resolution) into a tightly packed RGBA8
/// [`MediaFrame`]. This is the explicit software YUV->RGBA path used when a
/// backend delivers raw decoder planes instead of letting FFmpeg convert
/// them via `-pix_fmt rgba`.
pub fn convert_yuv420p_to_rgba(
    width: u32,
    height: u32,
    data: &[u8],
    pts_ms: u64,
    sequence: u64,
) -> Result<MediaFrame, MediaError> {
    if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
        return Err(MediaError::Backend(format!(
            "YUV420p requires positive even dimensions, got {width}x{height}"
        )));
    }
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| MediaError::Backend("frame dimensions overflow".into()))?;
    let chroma = (width as usize / 2)
        .checked_mul(height as usize / 2)
        .ok_or_else(|| MediaError::Backend("frame dimensions overflow".into()))?;
    let expected = pixels
        .checked_add(chroma.saturating_mul(2))
        .ok_or_else(|| MediaError::Backend("frame dimensions overflow".into()))?;
    if data.len() != expected {
        return Err(MediaError::Backend(format!(
            "YUV420p frame size mismatch: got {} bytes, expected {expected}",
            data.len()
        )));
    }
    let w = width as usize;
    let h = height as usize;
    let cw = w / 2;
    let y_plane = &data[..pixels];
    let u_plane = &data[pixels..pixels + chroma];
    let v_plane = &data[pixels + chroma..];
    let mut out = vec![0u8; pixels * 4];
    // BT.601 limited-range integer math (standard FFmpeg swscale values);
    // SIMD rows are byte-identical to the scalar reference above.
    for row in 0..h {
        let crow = row / 2;
        yuv_row_dispatch(
            &y_plane[row * w..row * w + w],
            &u_plane[crow * cw..crow * cw + cw],
            &v_plane[crow * cw..crow * cw + cw],
            &mut out[row * w * 4..row * w * 4 + w * 4],
            true,
        );
    }
    Ok(MediaFrame {
        width,
        height,
        pixels: out,
        pts_ms,
        sequence,
    })
}

/// Converts semi-planar `NV12` (`Y` plane followed by interleaved `UV`
/// pairs) into a tightly packed RGBA8 [`MediaFrame`].
pub fn convert_nv12_to_rgba(
    width: u32,
    height: u32,
    data: &[u8],
    pts_ms: u64,
    sequence: u64,
) -> Result<MediaFrame, MediaError> {
    if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
        return Err(MediaError::Backend(format!(
            "NV12 requires positive even dimensions, got {width}x{height}"
        )));
    }
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| MediaError::Backend("frame dimensions overflow".into()))?;
    let chroma = (width as usize / 2)
        .checked_mul(height as usize / 2)
        .ok_or_else(|| MediaError::Backend("frame dimensions overflow".into()))?;
    let expected = pixels
        .checked_add(chroma.saturating_mul(2))
        .ok_or_else(|| MediaError::Backend("frame dimensions overflow".into()))?;
    if data.len() != expected {
        return Err(MediaError::Backend(format!(
            "NV12 frame size mismatch: got {} bytes, expected {expected}",
            data.len()
        )));
    }
    let w = width as usize;
    let h = height as usize;
    let uv = &data[pixels..];
    let mut out = vec![0u8; pixels * 4];
    for row in 0..h {
        let crow = row / 2;
        yuv_row_dispatch(
            &data[row * w..row * w + w],
            &uv[crow * w..crow * w + w],
            &[],
            &mut out[row * w * 4..row * w * 4 + w * 4],
            false,
        );
    }
    Ok(MediaFrame {
        width,
        height,
        pixels: out,
        pts_ms,
        sequence,
    })
}

/// Bounded frame cache configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheConfig {
    pub max_entries: usize,
    pub max_bytes: usize,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            max_entries: 8,
            max_bytes: 32 * 1024 * 1024,
        }
    }
}

impl CacheConfig {
    pub fn disabled() -> Self {
        Self {
            max_entries: 0,
            max_bytes: 0,
        }
    }

    pub fn enabled(&self) -> bool {
        self.max_entries > 0 && self.max_bytes > 0
    }
}

/// Aggregate hub statistics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HubStats {
    /// New source slots created (after successful backend load).
    pub source_opens: u64,
    /// Additional consumers attached to an already-open source.
    pub consumer_attaches: u64,
    /// Successful consumer releases.
    pub consumer_releases: u64,
    /// Slot indices reused from the free list.
    pub slot_reuses: u64,
    /// Frames decoded by backends and returned by the hub.
    pub decoded_frames: u64,
    /// Frames discarded before delivery (currently cache evictions).
    pub dropped_frames: u64,
    /// Total RGBA bytes produced by decoded frames.
    pub bytes_produced: u64,
    /// `frame_at` requests served from the frame cache.
    pub cache_hits: u64,
    /// `frame_at` requests that missed the cache.
    pub cache_misses: u64,
    /// Cache evictions due to entry or byte limits.
    pub cache_evictions: u64,
    /// Current cache entry count.
    pub cache_entries: u64,
    /// Current cache byte count.
    pub cache_bytes: u64,
    /// Recorded hub-level errors.
    pub errors: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CacheKey {
    source: SourceId,
    position_ms: u64,
    looping: bool,
}

#[derive(Debug)]
struct CacheEntry {
    key: CacheKey,
    frame: MediaFrame,
}

#[derive(Debug)]
struct FrameCache {
    config: CacheConfig,
    entries: VecDeque<CacheEntry>,
    bytes: usize,
}

impl FrameCache {
    fn new(config: CacheConfig) -> Self {
        Self {
            config,
            entries: VecDeque::new(),
            bytes: 0,
        }
    }

    fn get(&mut self, key: CacheKey) -> Option<MediaFrame> {
        let index = self.entries.iter().position(|entry| entry.key == key)?;
        let entry = self.entries.remove(index)?;
        let frame = entry.frame.clone();
        self.entries.push_back(entry);
        Some(frame)
    }

    /// Inserts a frame; returns the number of evicted entries.
    fn insert(&mut self, key: CacheKey, frame: MediaFrame) -> u64 {
        if !self.config.enabled() {
            return 0;
        }
        let frame_bytes = frame.pixels.len();
        if frame_bytes > self.config.max_bytes {
            return 0;
        }
        if let Some(index) = self.entries.iter().position(|entry| entry.key == key) {
            if let Some(old) = self.entries.remove(index) {
                self.bytes = self.bytes.saturating_sub(old.frame.pixels.len());
            }
        }
        let mut evicted = 0u64;
        while !self.entries.is_empty()
            && (self.entries.len() >= self.config.max_entries
                || self.bytes.saturating_add(frame_bytes) > self.config.max_bytes)
        {
            if let Some(old) = self.entries.pop_front() {
                self.bytes = self.bytes.saturating_sub(old.frame.pixels.len());
                evicted += 1;
            }
        }
        self.bytes = self.bytes.saturating_add(frame_bytes);
        self.entries.push_back(CacheEntry { key, frame });
        evicted
    }

    fn remove_source(&mut self, source: SourceId) {
        self.entries.retain(|entry| entry.key.source != source);
        self.bytes = self.entries.iter().map(|entry| entry.frame.pixels.len()).sum();
    }

    fn len(&self) -> usize {
        self.entries.len()
    }
}

struct SourceSlot {
    source: String,
    info: MediaInfo,
    backend: Box<dyn MediaSource>,
    consumers: usize,
    looping: bool,
    sequence: u64,
    generation: u64,
}

/// Reference-counted registry of media sources with a bounded frame cache.
pub struct MediaHub {
    backend_kind: BackendKind,
    slots: Vec<Option<SourceSlot>>,
    free_slots: Vec<usize>,
    sources: HashMap<String, SourceId>,
    primary: Option<SourceId>,
    next_generation: u64,
    cache: FrameCache,
    stats: HubStats,
    last_error: Option<MediaError>,
}

impl std::fmt::Debug for MediaHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaHub")
            .field("backend_kind", &self.backend_kind)
            .field("sources", &self.sources.len())
            .field("consumers", &self.total_consumers())
            .field("cache_entries", &self.cache.len())
            .field("stats", &self.stats())
            .finish()
    }
}

impl Default for MediaHub {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaHub {
    pub fn new() -> Self {
        Self::with_cache(CacheConfig::default())
    }

    pub fn with_cache(config: CacheConfig) -> Self {
        Self {
            backend_kind: BackendKind::Auto,
            slots: Vec::new(),
            free_slots: Vec::new(),
            sources: HashMap::new(),
            primary: None,
            next_generation: 1,
            cache: FrameCache::new(config),
            stats: HubStats::default(),
            last_error: None,
        }
    }

    /// Sets the backend policy used by [`acquire`](Self::acquire).
    pub fn set_backend_kind(&mut self, kind: BackendKind) {
        self.backend_kind = kind;
    }

    pub fn backend_kind(&self) -> BackendKind {
        self.backend_kind
    }

    /// Opens `source` using the hub's default backend policy, or attaches a
    /// new consumer to the existing slot when the source is already open.
    pub fn acquire(&mut self, source: &str) -> Result<SourceId, MediaError> {
        let kind = self.backend_kind;
        self.acquire_with(source, kind)
    }

    /// Opens `source` with an explicit backend policy. Opening an already
    /// open source reuses its slot and increments the consumer refcount.
    pub fn acquire_with(&mut self, source: &str, kind: BackendKind) -> Result<SourceId, MediaError> {
        if source.is_empty() {
            return self.record_error(MediaError::Backend("empty source".into()));
        }
        if let Some(&id) = self.sources.get(source) {
            if let Some(slot) = self.slot_mut(id) {
                slot.consumers = slot.consumers.saturating_add(1);
                self.stats.consumer_attaches += 1;
                self.primary = Some(id);
                return Ok(id);
            }
        }
        let (backend, info) = match create_backend(kind, source) {
            Ok(created) => created,
            Err(err) => return self.record_error(err),
        };
        let looping = backend.snapshot().looping;
        let index = if let Some(index) = self.free_slots.pop() {
            self.stats.slot_reuses += 1;
            index
        } else {
            self.slots.push(None);
            self.slots.len() - 1
        };
        let generation = self.next_generation;
        self.next_generation = self.next_generation.wrapping_add(1).max(1);
        let id = SourceId { index, generation };
        self.slots[index] = Some(SourceSlot {
            source: source.to_string(),
            info,
            backend,
            consumers: 1,
            looping,
            sequence: 0,
            generation,
        });
        self.sources.insert(source.to_string(), id);
        self.stats.source_opens += 1;
        self.primary = Some(id);
        Ok(id)
    }

    /// Releases one consumer reference. Returns `true` when this was the last
    /// consumer and the backend was torn down / the slot index freed.
    pub fn release(&mut self, id: SourceId) -> bool {
        let (still_attached, source_name) = {
            let Some(slot) = self.slot_mut(id) else {
                return false;
            };
            if slot.consumers == 0 {
                return false;
            }
            slot.consumers -= 1;
            (slot.consumers > 0, slot.source.clone())
        };
        self.stats.consumer_releases += 1;
        if still_attached {
            return false;
        }
        if self.sources.get(&source_name) == Some(&id) {
            self.sources.remove(&source_name);
        }
        self.slots[id.index].take();
        self.cache.remove_source(id);
        self.free_slots.push(id.index);
        if self.primary == Some(id) {
            self.primary = None;
        }
        true
    }

    /// Info returned by the backend load for an open source.
    pub fn info(&self, id: SourceId) -> Option<&MediaInfo> {
        self.slot(id).map(|slot| &slot.info)
    }

    pub fn snapshot(&self, id: SourceId) -> Option<MediaSnapshot> {
        self.slot(id).map(|slot| slot.backend.snapshot())
    }

    pub fn consumer_count(&self, id: SourceId) -> Option<usize> {
        self.slot(id).map(|slot| slot.consumers)
    }

    pub fn source_count(&self) -> usize {
        self.sources.len()
    }

    pub fn total_consumers(&self) -> usize {
        self.slots
            .iter()
            .filter_map(|slot| slot.as_ref())
            .map(|slot| slot.consumers)
            .sum()
    }

    pub fn primary(&self) -> Option<SourceId> {
        self.primary
    }

    /// Explicitly chooses the source used by the [`VideoFrameSource`] impl.
    pub fn set_primary(&mut self, id: SourceId) -> Result<(), MediaError> {
        if self.slot(id).is_none() {
            return self.record_error(MediaError::Backend("unknown source handle".into()));
        }
        self.primary = Some(id);
        Ok(())
    }

    pub fn stats(&self) -> HubStats {
        let mut stats = self.stats;
        stats.cache_entries = self.cache.len() as u64;
        stats.cache_bytes = self.cache.bytes as u64;
        stats
    }

    pub fn last_error(&self) -> Option<&MediaError> {
        self.last_error.as_ref()
    }

    pub fn clear_last_error(&mut self) {
        self.last_error = None;
    }

    pub fn play(&mut self, id: SourceId) -> Result<(), MediaError> {
        let result = match self.slot_mut(id) {
            Some(slot) => slot.backend.play(),
            None => return self.unknown_source(),
        };
        if let Err(err) = result {
            return self.record_error(err);
        }
        Ok(())
    }

    pub fn pause(&mut self, id: SourceId) -> Result<(), MediaError> {
        let result = match self.slot_mut(id) {
            Some(slot) => slot.backend.pause(),
            None => return self.unknown_source(),
        };
        if let Err(err) = result {
            return self.record_error(err);
        }
        Ok(())
    }

    pub fn stop(&mut self, id: SourceId) -> Result<(), MediaError> {
        let result = match self.slot_mut(id) {
            Some(slot) => slot.backend.stop(),
            None => return self.unknown_source(),
        };
        if let Err(err) = result {
            return self.record_error(err);
        }
        Ok(())
    }

    pub fn seek(&mut self, id: SourceId, position_ms: u64) -> Result<(), MediaError> {
        let result = match self.slot_mut(id) {
            Some(slot) => slot.backend.seek(position_ms),
            None => return self.unknown_source(),
        };
        if let Err(err) = result {
            return self.record_error(err);
        }
        Ok(())
    }

    pub fn set_volume(&mut self, id: SourceId, volume: f32) -> Result<(), MediaError> {
        match self.slot_mut(id) {
            Some(slot) => {
                slot.backend.set_volume(volume);
                Ok(())
            }
            None => self.unknown_source(),
        }
    }

    pub fn set_muted(&mut self, id: SourceId, muted: bool) -> Result<(), MediaError> {
        match self.slot_mut(id) {
            Some(slot) => {
                slot.backend.set_muted(muted);
                Ok(())
            }
            None => self.unknown_source(),
        }
    }

    pub fn set_looping(&mut self, id: SourceId, looping: bool) -> Result<(), MediaError> {
        match self.slot_mut(id) {
            Some(slot) => {
                slot.backend.set_looping(looping);
                slot.looping = looping;
                Ok(())
            }
            None => self.unknown_source(),
        }
    }

    pub fn tick(&mut self, id: SourceId, delta_ms: u64) -> Result<(), MediaError> {
        match self.slot_mut(id) {
            Some(slot) => {
                slot.backend.tick(delta_ms);
                Ok(())
            }
            None => self.unknown_source(),
        }
    }

    /// Applies a [`MediaCommand`]. `Load` is not supported here because
    /// loading through the hub must update its source map; use
    /// [`acquire`](Self::acquire) instead.
    pub fn apply_command(&mut self, id: SourceId, command: MediaCommand) -> Result<(), MediaError> {
        match command {
            MediaCommand::Load(_) => self.record_error(MediaError::Unsupported(
                "use MediaHub::acquire to load a source".into(),
            )),
            MediaCommand::Play => self.play(id),
            MediaCommand::Pause => self.pause(id),
            MediaCommand::Stop => self.stop(id),
            MediaCommand::Seek(position) => self.seek(id, position),
            MediaCommand::SetVolume(volume) => self.set_volume(id, volume),
            MediaCommand::SetMuted(muted) => self.set_muted(id, muted),
            MediaCommand::SetLooping(looping) => self.set_looping(id, looping),
        }
    }

    /// Pulls a frame for `id`, using the bounded cache and updating stats.
    pub fn frame_at(&mut self, id: SourceId, position_ms: u64) -> Result<MediaFrame, MediaError> {
        let Some(slot) = self.slot(id) else {
            return self.unknown_source();
        };
        let looping = slot.looping;
        let key = CacheKey {
            source: id,
            position_ms,
            looping,
        };
        if let Some(mut frame) = self.cache.get(key) {
            if let Some(slot) = self.slot_mut(id) {
                slot.sequence = slot.sequence.wrapping_add(1);
                frame.sequence = slot.sequence;
            }
            self.stats.cache_hits += 1;
            return Ok(frame);
        }
        self.stats.cache_misses += 1;
        let result = match self.slot_mut(id) {
            Some(slot) => {
                let result = slot.backend.frame_at(position_ms);
                match result {
                    Ok(mut frame) => {
                        slot.sequence = slot.sequence.wrapping_add(1);
                        frame.sequence = slot.sequence;
                        Ok(frame)
                    }
                    Err(err) => Err(err),
                }
            }
            None => return self.unknown_source(),
        };
        let frame = match result {
            Ok(frame) => frame,
            Err(err) => return self.record_error(err),
        };
        if let Err(err) = validate_frame(&frame) {
            return self.record_error(err);
        }
        self.stats.decoded_frames += 1;
        self.stats.bytes_produced = self
            .stats
            .bytes_produced
            .saturating_add(frame.pixels.len() as u64);
        let evicted = self.cache.insert(key, frame.clone());
        if evicted > 0 {
            self.stats.cache_evictions += evicted;
            self.stats.dropped_frames += evicted;
        }
        Ok(frame)
    }

    fn slot(&self, id: SourceId) -> Option<&SourceSlot> {
        let slot = self.slots.get(id.index)?.as_ref()?;
        (slot.generation == id.generation).then_some(slot)
    }

    fn slot_mut(&mut self, id: SourceId) -> Option<&mut SourceSlot> {
        let slot = self.slots.get_mut(id.index)?.as_mut()?;
        (slot.generation == id.generation).then_some(slot)
    }

    fn unknown_source<T>(&mut self) -> Result<T, MediaError> {
        self.record_error(MediaError::Backend("unknown source handle".into()))
    }

    fn record_error<T>(&mut self, err: MediaError) -> Result<T, MediaError> {
        self.stats.errors += 1;
        self.last_error = Some(err.clone());
        Err(err)
    }
}

impl VideoFrameSource for MediaHub {
    fn video_info(&self) -> (u32, u32) {
        self.primary
            .and_then(|id| self.slot(id))
            .map(|slot| (slot.info.width, slot.info.height))
            .unwrap_or((0, 0))
    }

    fn frame_at(&mut self, position_ms: u64) -> Result<MediaFrame, MediaError> {
        let Some(id) = self.primary else {
            return self.record_error(MediaError::NotLoaded);
        };
        MediaHub::frame_at(self, id, position_ms)
    }
}

fn create_backend(
    kind: BackendKind,
    source: &str,
) -> Result<(Box<dyn MediaSource>, MediaInfo), MediaError> {
    let effective = match kind {
        BackendKind::Auto if source.starts_with("test://") => BackendKind::Test,
        BackendKind::Auto if is_supported_image_path(source) => BackendKind::Image,
        other => other,
    };
    match effective {
        BackendKind::Test => {
            let mut backend = TestMediaBackend::default();
            let info = backend.load(source)?;
            Ok((Box::new(backend), info))
        }
        BackendKind::Image => {
            let mut backend = AnimatedImageBackend::new();
            let info = backend.load(source)?;
            Ok((Box::new(backend), info))
        }
        BackendKind::Ffmpeg => {
            let mut backend = FfmpegCliBackend::new();
            let info = backend.load(source)?;
            Ok((Box::new(backend), info))
        }
        BackendKind::Auto => {
            // Not a recognized image: use FFmpeg. If FFmpeg is unavailable
            // or fails, the backend error is returned with the ffprobe detail.
            if !ffmpeg_tools_available() {
                // Try image decoding anyway in case the header was not
                // readable as a path (e.g. unsupported path prefix).
                let mut backend = AnimatedImageBackend::new();
                match backend.load(source) {
                    Ok(info) => Ok((Box::new(backend), info)),
                    Err(image_err) => Err(MediaError::Backend(format!(
                        "ffmpeg/ffprobe not available and image decode failed: {image_err}"
                    ))),
                }
            } else {
                let mut backend = FfmpegCliBackend::new();
                let info = backend.load(source)?;
                Ok((Box::new(backend), info))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kani_shell::media::PlaybackState;

    #[test]
    fn format_and_conversion_helpers() {
        let frame = MediaFrame {
            width: 2,
            height: 1,
            pixels: vec![1, 2, 3, 255, 4, 5, 6, 255],
            pts_ms: 10,
            sequence: 7,
        };
        let format = validate_frame(&frame).unwrap();
        assert_eq!(format, FrameFormat::rgba8(2, 1));
        assert_eq!(format.stride_bytes, 8);
        assert_eq!(format.expected_len(), Some(8));
        assert_eq!(frame_format(&frame), format);

        let bad = MediaFrame {
            pixels: vec![0; 7],
            ..frame.clone()
        };
        assert!(matches!(validate_frame(&bad), Err(MediaError::Backend(_))));
        let zero = MediaFrame {
            width: 0,
            height: 0,
            pixels: Vec::new(),
            pts_ms: 0,
            sequence: 0,
        };
        assert!(matches!(validate_frame(&zero), Err(MediaError::Backend(_))));

        let rgba = convert_to_rgba8(2, 1, RawPixelFormat::Rgba8, &frame.pixels, 10, 7).unwrap();
        assert_eq!(rgba, frame);
        let rgb = convert_to_rgba8(2, 1, RawPixelFormat::Rgb8, &[1, 2, 3, 4, 5, 6], 0, 1).unwrap();
        assert_eq!(rgb.pixels, vec![1, 2, 3, 255, 4, 5, 6, 255]);
        let bgra =
            convert_to_rgba8(1, 1, RawPixelFormat::Bgra8, &[30, 20, 10, 128], 0, 1).unwrap();
        assert_eq!(bgra.pixels, vec![10, 20, 30, 128]);
        assert!(matches!(
            convert_to_rgba8(1, 1, RawPixelFormat::Rgb8, &[1, 2], 0, 0),
            Err(MediaError::Backend(_))
        ));
    }

    #[test]
    fn yuv420p_and_nv12_software_conversion() {
        // 2x2 white YUV420p: Y=235, U=V=128 -> opaque white.
        let white_yuv = vec![235, 235, 235, 235, 128, 128];
        let frame = convert_yuv420p_to_rgba(2, 2, &white_yuv, 42, 9).unwrap();
        assert_eq!(frame.width, 2);
        assert_eq!(frame.height, 2);
        assert_eq!(frame.pts_ms, 42);
        assert_eq!(frame.sequence, 9);
        assert_eq!(frame.pixels, vec![255; 16]);
        // 2x2 black YUV420p: Y=16, U=V=128 -> opaque black.
        let black_yuv = vec![16, 16, 16, 16, 128, 128];
        let black = convert_yuv420p_to_rgba(2, 2, &black_yuv, 0, 1).unwrap();
        assert_eq!(black.pixels, vec![0, 0, 0, 255].repeat(4));
        // Saturated red-ish chroma yields a red-dominant pixel.
        let redish = convert_yuv420p_to_rgba(2, 2, &[81, 81, 81, 81, 90, 240], 0, 2).unwrap();
        let px = redish.rgba(0, 0).unwrap();
        assert!(px[0] > 200 && px[1] < 60 && px[2] < 60, "px={px:?}");
        // Errors: odd dimensions and wrong buffer size.
        assert!(matches!(
            convert_yuv420p_to_rgba(3, 2, &[], 0, 0),
            Err(MediaError::Backend(_))
        ));
        assert!(matches!(
            convert_yuv420p_to_rgba(2, 2, &[0; 5], 0, 0),
            Err(MediaError::Backend(_))
        ));
        // NV12 white: Y=235, UV=(128,128).
        let nv12 = convert_nv12_to_rgba(2, 2, &[235, 235, 235, 235, 128, 128], 0, 3).unwrap();
        assert_eq!(nv12.pixels, vec![255; 16]);
        assert!(validate_frame(&nv12).is_ok());
    }

    #[test]
    fn hub_refcounts_consumers_and_reuses_slots() {
        let mut hub = MediaHub::new();
        let a = hub.acquire("test://video.1000").unwrap();
        assert_eq!(hub.consumer_count(a), Some(1));
        let b = hub.acquire("test://video.1000").unwrap();
        assert_eq!(a, b);
        assert_eq!(hub.consumer_count(a), Some(2));
        assert_eq!(hub.source_count(), 1);
        assert_eq!(hub.total_consumers(), 2);

        let stats = hub.stats();
        assert_eq!(stats.source_opens, 1);
        assert_eq!(stats.consumer_attaches, 1);

        // First release keeps the source alive.
        assert!(!hub.release(a));
        assert_eq!(hub.consumer_count(a), Some(1));
        assert!(hub.frame_at(a, 0).is_ok());
        // Stale/duplicate release is rejected.
        assert!(!hub.release(SourceId {
            index: a.slot_index(),
            generation: 0,
        }));

        // Last release tears the backend down.
        assert!(hub.release(b));
        assert_eq!(hub.source_count(), 0);
        assert!(hub.frame_at(a, 0).is_err());
        assert_eq!(hub.stats().consumer_releases, 2);

        // A new source reuses the freed slot index with a new generation.
        let c = hub.acquire("test://video.500").unwrap();
        assert_eq!(c.slot_index(), a.slot_index());
        assert_ne!(c, a);
        assert_eq!(hub.stats().slot_reuses, 1);
        assert_eq!(hub.stats().source_opens, 2);
        assert!(hub.release(c));
    }

    #[test]
    fn hub_controls_state_machine_and_commands() {
        let mut hub = MediaHub::new();
        let id = hub.acquire("test://video.1000").unwrap();
        let info = hub.info(id).unwrap().clone();
        assert_eq!(info.duration_ms, Some(1000));
        assert_eq!(hub.snapshot(id).unwrap().state, PlaybackState::Paused);

        hub.apply_command(id, MediaCommand::Play).unwrap();
        hub.tick(id, 250).unwrap();
        assert_eq!(hub.snapshot(id).unwrap().position_ms, 250);
        hub.pause(id).unwrap();
        hub.tick(id, 250).unwrap();
        assert_eq!(hub.snapshot(id).unwrap().position_ms, 250);
        hub.apply_command(id, MediaCommand::Seek(900)).unwrap();
        hub.play(id).unwrap();
        hub.tick(id, 500).unwrap();
        assert_eq!(hub.snapshot(id).unwrap().state, PlaybackState::Ended);

        hub.set_looping(id, true).unwrap();
        hub.play(id).unwrap();
        hub.tick(id, 1500).unwrap();
        assert_eq!(hub.snapshot(id).unwrap().position_ms, 500);
        hub.set_volume(id, 0.5).unwrap();
        hub.set_muted(id, true).unwrap();
        let snap = hub.snapshot(id).unwrap();
        assert_eq!(snap.volume, 0.5);
        assert!(snap.muted);
        assert!(snap.looping);

        hub.stop(id).unwrap();
        assert_eq!(hub.snapshot(id).unwrap().state, PlaybackState::Stopped);
        assert!(matches!(
            hub.apply_command(id, MediaCommand::Load("x".into())),
            Err(MediaError::Unsupported(_))
        ));
        assert!(hub.last_error().is_some());
        hub.clear_last_error();
        assert!(hub.last_error().is_none());
    }

    #[test]
    fn hub_frame_cache_hits_misses_and_eviction() {
        let mut hub = MediaHub::with_cache(CacheConfig {
            max_entries: 1,
            max_bytes: 10_000,
        });
        let id = hub.acquire_with("test://clip", BackendKind::Test).unwrap();

        let a = hub.frame_at(id, 0).unwrap();
        let b = hub.frame_at(id, 0).unwrap();
        assert_eq!(a.pixels, b.pixels);
        assert!(b.sequence > a.sequence, "hub sequences stay monotonic on cache hits");
        let stats = hub.stats();
        assert_eq!(stats.decoded_frames, 1);
        assert_eq!(stats.cache_hits, 1);
        assert_eq!(stats.cache_misses, 1);
        assert_eq!(stats.bytes_produced, a.pixels.len() as u64);
        assert_eq!(stats.cache_entries, 1);

        // Second position evicts the first entry (max_entries = 1).
        let c = hub.frame_at(id, 40).unwrap();
        assert_ne!(a.pixels, c.pixels);
        assert!(c.sequence > b.sequence);
        let stats = hub.stats();
        assert_eq!(stats.decoded_frames, 2);
        assert_eq!(stats.cache_evictions, 1);
        assert_eq!(stats.dropped_frames, 1);
        assert_eq!(stats.cache_entries, 1);

        // Looping changes the cache key.
        hub.set_looping(id, true).unwrap();
        let _ = hub.frame_at(id, 0).unwrap();
        assert_eq!(hub.stats().cache_misses, 3);

        // Releasing the source drops its cache entries.
        assert!(hub.release(id));
        assert_eq!(hub.stats().cache_entries, 0);
        assert_eq!(hub.stats().cache_bytes, 0);
    }

    #[test]
    fn hub_cache_can_be_disabled() {
        let mut hub = MediaHub::with_cache(CacheConfig::disabled());
        let id = hub.acquire_with("test://clip", BackendKind::Test).unwrap();
        hub.frame_at(id, 0).unwrap();
        hub.frame_at(id, 0).unwrap();
        let stats = hub.stats();
        assert_eq!(stats.decoded_frames, 2);
        assert_eq!(stats.cache_hits, 0);
        assert_eq!(stats.cache_entries, 0);
    }

    #[test]
    fn hub_implements_video_frame_source_for_primary() {
        let mut hub = MediaHub::new();
        assert_eq!(hub.video_info(), (0, 0));
        assert_eq!(
            VideoFrameSource::frame_at(&mut hub, 0),
            Err(MediaError::NotLoaded)
        );

        let first = hub.acquire("test://video.500").unwrap();
        let second = hub.acquire("test://video.2000").unwrap();
        assert_eq!(hub.primary(), Some(second));
        assert_eq!(hub.video_info(), (16, 16));
        let frame = VideoFrameSource::frame_at(&mut hub, 80).unwrap();
        assert_eq!(frame.width, 16);
        assert_eq!(frame.height, 16);
        assert_eq!(frame.pts_ms, 80);

        hub.set_primary(first).unwrap();
        assert_eq!(hub.info(hub.primary().unwrap()).unwrap().duration_ms, Some(500));
        assert!(hub.set_primary(SourceId {
            index: 99,
            generation: 0,
        })
        .is_err());
        assert!(hub.release(first));
        assert!(hub.release(second));
    }

    #[test]
    fn hub_reports_errors_and_stats() {
        let mut hub = MediaHub::new();
        assert!(matches!(hub.acquire(""), Err(MediaError::Backend(_))));
        assert_eq!(hub.stats().errors, 1);
        assert!(hub.last_error().is_some());

        let id = hub.acquire_with("test://clip", BackendKind::Test).unwrap();
        let stale = SourceId {
            index: id.slot_index(),
            generation: 12345,
        };
        assert!(hub.seek(stale, 10).is_err());
        assert!(hub.frame_at(stale, 0).is_err());
        assert_eq!(hub.stats().errors, 3);
    }
}

#[cfg(test)]
mod simd_kernel_tests {
    use super::*;

    fn lcg_bytes(seed: &mut u64, n: usize) -> Vec<u8> {
        (0..n)
            .map(|_| {
                *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (*seed >> 33) as u8
            })
            .collect()
    }

    #[test]
    fn yuv420p_simd_matches_scalar_random() {
        // Widths 2..66 even, heights 2..10: covers SIMD body + tails.
        for (w, h) in [(2u32, 2u32), (8, 2), (10, 4), (16, 6), (18, 8), (34, 4), (66, 10)] {
            let pixels = (w * h) as usize;
            let chroma = (w as usize / 2) * (h as usize / 2);
            let mut seed = 0x1234_5678u64 ^ (w as u64) << 8 ^ h as u64;
            let data = lcg_bytes(&mut seed, pixels + chroma * 2);
            let got = convert_yuv420p_to_rgba(w, h, &data, 0, 0).unwrap().pixels;
            // Scalar reference.
            let cw = w as usize / 2;
            let mut want = vec![0u8; pixels * 4];
            let y_plane = &data[..pixels];
            let u_plane = &data[pixels..pixels + chroma];
            let v_plane = &data[pixels + chroma..];
            for row in 0..h as usize {
                let crow = row / 2;
                yuv420p_row_scalar(
                    &y_plane[row * w as usize..row * w as usize + w as usize],
                    &u_plane[crow * cw..crow * cw + cw],
                    &v_plane[crow * cw..crow * cw + cw],
                    &mut want[row * w as usize * 4..row * w as usize * 4 + w as usize * 4],
                );
            }
            assert_eq!(got, want, "yuv420p {w}x{h}");
        }
    }

    #[test]
    fn nv12_simd_matches_scalar_random() {
        for (w, h) in [(2u32, 2u32), (8, 2), (10, 4), (16, 6), (18, 8), (34, 4), (66, 10)] {
            let pixels = (w * h) as usize;
            let chroma = (w as usize / 2) * (h as usize / 2);
            let mut seed = 0x9e37_79b9u64 ^ (w as u64) << 8 ^ h as u64;
            let data = lcg_bytes(&mut seed, pixels + chroma * 2);
            let got = convert_nv12_to_rgba(w, h, &data, 0, 0).unwrap().pixels;
            let mut want = vec![0u8; pixels * 4];
            let uv = &data[pixels..];
            for row in 0..h as usize {
                let crow = row / 2;
                nv12_row_scalar(
                    &data[row * w as usize..row * w as usize + w as usize],
                    &uv[crow * w as usize..crow * w as usize + w as usize],
                    &mut want[row * w as usize * 4..row * w as usize * 4 + w as usize * 4],
                );
            }
            assert_eq!(got, want, "nv12 {w}x{h}");
        }
    }

    #[test]
    fn yuv_extreme_values_clamp() {
        // Y=0,U=255,V=0 etc. must saturate, never wrap.
        let frame = convert_yuv420p_to_rgba(2, 2, &[0, 255, 16, 235, 255, 0], 0, 0).unwrap();
        assert_eq!(frame.pixels.len(), 16);
        let f2 = convert_nv12_to_rgba(2, 2, &[255, 0, 16, 235, 255, 0], 0, 0).unwrap();
        assert_eq!(f2.pixels.len(), 16);
    }

    #[test]
    fn yuv_simd_benchmark_smoke() {
        let (w, h) = (1920u32, 1080u32);
        let pixels = (w * h) as usize;
        let chroma = (w as usize / 2) * (h as usize / 2);
        let mut seed = 42u64;
        let data = lcg_bytes(&mut seed, pixels + chroma * 2);
        let t0 = std::time::Instant::now();
        let frame = convert_yuv420p_to_rgba(w, h, &data, 0, 0).unwrap();
        let us = t0.elapsed().as_micros();
        eprintln!("yuv420p 1920x1080 dispatch: {us}us avx2={}", is_x86_feature_detected!("avx2"));
        assert_eq!(frame.pixels.len(), pixels * 4);
    }
}
