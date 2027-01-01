// SPDX-License-Identifier: AGPL-3.0-only
//! Pure-Rust software audio pipeline: PCM decoding (WAV/raw/FFmpeg pipe),
//! mixing with volume/mute/loop/position state, and deterministic injectable
//! sinks plus an optional real command-line playback sink.
//!
//! The default sink is [`NullAudioSink`] (no device access). Tests inject a
//! [`MemoryAudioSink`] to inspect the exact PCM buffers produced. Real
//! playback is only attempted when a caller explicitly constructs
//! [`CommandAudioSink::new`] (the runtime gates this on
//! `RuntimeConfig::allow_real_processes`), and the child process/FDs are
//! always killed/waited on drop.

use std::fmt;
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};

// ---------------------------------------------------------------------------
// Low-level SIMD/FMA kernels (containment: all `unsafe` lives here).
//
// Policy: exact arithmetic only. Audio gain/mix/clamp use plain IEEE f32
// ops (FMA `mul_add` where the target has FMA) so results match the scalar
// reference bit-for-bit on the gain products and within 1 ulp for mixes.
// No rsqrt/rcp approximations here: audio is a precise path.
// ---------------------------------------------------------------------------

/// Decodes little-endian i16 PCM into f32 (`v / 32768`), chunked.
pub(crate) fn decode_i16_le_f32(data: &[u8], out: &mut Vec<f32>) {
    let n = data.len() / 2;
    out.reserve(n);
    let needed = out.len() + n;
    out.resize(needed, 0.0);
    let dst = &mut out[needed - n..needed];
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") && n >= 8 {
            // Safety: feature-detected; both slices have exactly `n` elems.
            unsafe { decode_i16_avx2(&data[..n * 2], dst) };
            return;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if std::arch::is_aarch64_feature_detected!("neon") && n >= 4 {
            // Safety: feature-detected (always true on aarch64); lengths exact.
            unsafe { decode_i16_neon(&data[..n * 2], dst) };
            return;
        }
    }
    decode_i16_scalar(data, dst);
}

fn decode_i16_scalar(data: &[u8], dst: &mut [f32]) {
    for (i, chunk) in data.chunks_exact(2).take(dst.len()).enumerate() {
        dst[i] = i16::from_le_bytes([chunk[0], chunk[1]]) as f32 * (1.0 / 32768.0);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn decode_i16_avx2(data: &[u8], dst: &mut [f32]) {
    use std::arch::x86_64::*;
    let inv = _mm256_set1_ps(1.0 / 32768.0);
    let mut i = 0usize;
    while i + 8 <= dst.len() {
        // 8 x i16 = 16 bytes. Widen low 4 and high 4 separately:
        // _mm256_cvtepi16_epi32 zero-extends the *high* 128-bit lane of a
        // 256-bit input, so a single 128-bit load leaves lanes 4..8 zero.
        let v = _mm_loadu_si128(data.as_ptr().add(i * 2) as *const __m128i);
        let lo32 = _mm256_cvtepi16_epi32(v);
        // High half: shift right by 64 bits to bring samples 4..8 low.
        let hi = _mm_srli_si128(v, 8);
        let hi32 = _mm256_cvtepi16_epi32(hi);
        let both = _mm256_inserti128_si256(lo32, _mm256_extracti128_si256(hi32, 0), 1);
        let w = _mm256_cvtepi32_ps(both);
        _mm256_storeu_ps(dst.as_mut_ptr().add(i), _mm256_mul_ps(w, inv));
        i += 8;
    }
    decode_i16_scalar(&data[i * 2..], &mut dst[i..]);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn decode_i16_neon(data: &[u8], dst: &mut [f32]) {
    use std::arch::aarch64::*;
    let inv = vdupq_n_f32(1.0 / 32768.0);
    let mut i = 0usize;
    while i + 4 <= dst.len() {
        let v = vld1_s16(data.as_ptr().add(i * 2) as *const i16);
        let w = vcvtq_f32_s32(vmovl_s16(v));
        vst1q_f32(dst.as_mut_ptr().add(i), vmulq_f32(w, inv));
        i += 4;
    }
    decode_i16_scalar(&data[i * 2..], &mut dst[i..]);
}

/// Decodes little-endian i32 PCM into f32 (`v / 2^31`), chunked.
pub(crate) fn decode_i32_le_f32(data: &[u8], out: &mut Vec<f32>) {
    let n = data.len() / 4;
    out.reserve(n);
    let needed = out.len() + n;
    out.resize(needed, 0.0);
    let dst = &mut out[needed - n..needed];
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") && n >= 8 {
            // Safety: feature-detected; exact lengths.
            unsafe { decode_i32_avx2(&data[..n * 4], dst) };
            return;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if std::arch::is_aarch64_feature_detected!("neon") && n >= 4 {
            // Safety: feature-detected; exact lengths.
            unsafe { decode_i32_neon(&data[..n * 4], dst) };
            return;
        }
    }
    decode_i32_scalar(data, dst);
}

fn decode_i32_scalar(data: &[u8], dst: &mut [f32]) {
    for (i, chunk) in data.chunks_exact(4).take(dst.len()).enumerate() {
        dst[i] = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as f32
            * (1.0 / 2147483648.0);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn decode_i32_avx2(data: &[u8], dst: &mut [f32]) {
    use std::arch::x86_64::*;
    let inv = _mm256_set1_ps(1.0 / 2147483648.0);
    let mut i = 0usize;
    while i + 8 <= dst.len() {
        let v = _mm256_loadu_si256(data.as_ptr().add(i * 4) as *const __m256i);
        _mm256_storeu_ps(
            dst.as_mut_ptr().add(i),
            _mm256_mul_ps(_mm256_cvtepi32_ps(v), inv),
        );
        i += 8;
    }
    decode_i32_scalar(&data[i * 4..], &mut dst[i..]);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn decode_i32_neon(data: &[u8], dst: &mut [f32]) {
    use std::arch::aarch64::*;
    let inv = vdupq_n_f32(1.0 / 2147483648.0);
    let mut i = 0usize;
    while i + 4 <= dst.len() {
        let v = vld1q_s32(data.as_ptr().add(i * 4) as *const i32);
        vst1q_f32(
            dst.as_mut_ptr().add(i),
            vmulq_f32(vcvtq_f32_s32(v), inv),
        );
        i += 4;
    }
    decode_i32_scalar(&data[i * 4..], &mut dst[i..]);
}

/// `dst[i] += src[i] * gain` in place (interleaved mix-add).
pub(crate) fn mix_add_gain(dst: &mut [f32], src: &[f32], gain: f32) {
    debug_assert_eq!(dst.len(), src.len());
    if gain == 0.0 || src.is_empty() {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") && dst.len() >= 8
        {
            // Safety: feature-detected; slices equal length (debug_assert).
            unsafe { mix_add_gain_avx2_fma(dst, src, gain) };
            return;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if std::arch::is_aarch64_feature_detected!("neon") && dst.len() >= 4 {
            // Safety: feature-detected; equal lengths.
            unsafe { mix_add_gain_neon(dst, src, gain) };
            return;
        }
    }
    mix_add_gain_scalar(dst, src, gain);
}

fn mix_add_gain_scalar(dst: &mut [f32], src: &[f32], gain: f32) {
    // FMA form: dst + src*gain with single rounding.
    for (d, s) in dst.iter_mut().zip(src.iter()) {
        *d = s.mul_add(gain, *d);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn mix_add_gain_avx2_fma(dst: &mut [f32], src: &[f32], gain: f32) {
    use std::arch::x86_64::*;
    let g = _mm256_set1_ps(gain);
    let n = dst.len();
    let mut i = 0usize;
    while i + 8 <= n {
        let d = _mm256_loadu_ps(dst.as_ptr().add(i));
        let s = _mm256_loadu_ps(src.as_ptr().add(i));
        let r = _mm256_fmadd_ps(s, g, d);
        _mm256_storeu_ps(dst.as_mut_ptr().add(i), r);
        i += 8;
    }
    mix_add_gain_scalar(&mut dst[i..], &src[i..], gain);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn mix_add_gain_neon(dst: &mut [f32], src: &[f32], gain: f32) {
    use std::arch::aarch64::*;
    let g = vdupq_n_f32(gain);
    let n = dst.len();
    let mut i = 0usize;
    while i + 4 <= n {
        let d = vld1q_f32(dst.as_ptr().add(i));
        let s = vld1q_f32(src.as_ptr().add(i));
        let r = vfmaq_f32(d, s, g);
        vst1q_f32(dst.as_mut_ptr().add(i), r);
        i += 4;
    }
    mix_add_gain_scalar(&mut dst[i..], &src[i..], gain);
}

/// Clamps/non-finite→0 flat sample buffer in place (final master clamp).
pub(crate) fn clamp_finite(buf: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") && buf.len() >= 8 {
            // Safety: feature-detected.
            unsafe { clamp_finite_avx2(buf) };
            return;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if std::arch::is_aarch64_feature_detected!("neon") && buf.len() >= 4 {
            // Safety: feature-detected.
            unsafe { clamp_finite_neon(buf) };
            return;
        }
    }
    clamp_finite_scalar(buf);
}

fn clamp_finite_scalar(buf: &mut [f32]) {
    for s in buf.iter_mut() {
        *s = if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 };
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn clamp_finite_avx2(buf: &mut [f32]) {
    use std::arch::x86_64::*;
    let lo = _mm256_set1_ps(-1.0);
    let hi = _mm256_set1_ps(1.0);
    let zero = _mm256_setzero_ps();
    let mut i = 0usize;
    while i + 8 <= buf.len() {
        let v = _mm256_loadu_ps(buf.as_ptr().add(i));
        // Non-finite (NaN/inf) → 0: compare ordered-equal-to-self is false
        // for NaN; infinities clamp via min/max but NaN needs the blend.
        let is_nan = _mm256_cmp_ps(v, v, _CMP_UNORD_Q);
        let c = _mm256_min_ps(hi, _mm256_max_ps(lo, v));
        let r = _mm256_blendv_ps(c, zero, is_nan);
        _mm256_storeu_ps(buf.as_mut_ptr().add(i), r);
        i += 8;
    }
    clamp_finite_scalar(&mut buf[i..]);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn clamp_finite_neon(buf: &mut [f32]) {
    use std::arch::aarch64::*;
    let lo = vdupq_n_f32(-1.0);
    let hi = vdupq_n_f32(1.0);
    let zero = vdupq_n_f32(0.0);
    let mut i = 0usize;
    while i + 4 <= buf.len() {
        let v = vld1q_f32(buf.as_ptr().add(i));
        let c = vmaxq_f32(lo, vminq_f32(hi, v));
        // NaN → 0: v != v mask (vceqq with itself is false only for NaN).
        let is_nan = vceqq_f32(v, v);
        let keep = veorq_u32(is_nan, vmovq_n_u32(u32::MAX));
        let r = vbslq_f32(keep, c, zero);
        vst1q_f32(buf.as_mut_ptr().add(i), r);
        i += 4;
    }
    clamp_finite_scalar(&mut buf[i..]);
}

/// Converts f32 samples to little-endian bytes without per-sample allocs.
pub(crate) fn f32_to_le_bytes_into(samples: &[f32], out: &mut Vec<u8>) {
    let start = out.len();
    out.resize(start + samples.len() * 4, 0);
    for (i, s) in samples.iter().enumerate() {
        out[start + i * 4..start + i * 4 + 4].copy_from_slice(&s.to_le_bytes());
    }
}

/// PCM sample format description (interleaved f32 samples).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

impl Default for AudioFormat {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
        }
    }
}

impl AudioFormat {
    pub fn new(sample_rate: u32, channels: u16) -> Self {
        Self {
            sample_rate: sample_rate.max(1),
            channels: channels.max(1),
        }
    }

    pub fn frame_count_from_ms(&self, ms: u64) -> usize {
        ((ms as u128 * self.sample_rate as u128) / 1000) as usize
    }
}

/// Decoded or synthesized interleaved f32 PCM clip in `0..=1` (or signed).
#[derive(Clone, Debug, PartialEq)]
pub struct PcmClip {
    pub format: AudioFormat,
    pub samples: Vec<f32>,
}

impl PcmClip {
    pub fn new(format: AudioFormat, samples: Vec<f32>) -> Self {
        let channels = format.channels.max(1) as usize;
        let usable = samples.len() - samples.len() % channels;
        Self {
            format,
            samples: samples[..usable].to_vec(),
        }
    }

    pub fn empty(format: AudioFormat) -> Self {
        Self {
            format,
            samples: Vec::new(),
        }
    }

    pub fn frames(&self) -> usize {
        self.samples.len() / self.format.channels.max(1) as usize
    }

    pub fn duration_ms(&self) -> u64 {
        let frames = self.frames() as u128;
        let rate = self.format.sample_rate.max(1) as u128;
        ((frames * 1000) / rate) as u64
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
}

/// Deterministic synthetic sine tone (useful for `test://` sources/tests).
pub fn synthesize_tone(format: AudioFormat, frequency_hz: f32, duration_ms: u64, amplitude: f32) -> PcmClip {
    let frames = format.frame_count_from_ms(duration_ms);
    let channels = format.channels.max(1) as usize;
    let rate = format.sample_rate.max(1) as f32;
    let mut samples = Vec::with_capacity(frames * channels);
    for frame in 0..frames {
        let t = frame as f32 / rate;
        let v = (2.0 * std::f32::consts::PI * frequency_hz * t).sin() * amplitude;
        for _ in 0..channels {
            samples.push(v);
        }
    }
    PcmClip { format, samples }
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*bytes.get(offset)?, *bytes.get(offset + 1)?]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *bytes.get(offset)?,
        *bytes.get(offset + 1)?,
        *bytes.get(offset + 2)?,
        *bytes.get(offset + 3)?,
    ]))
}

/// Decodes a RIFF/WAVE byte buffer (PCM 8/16/24/32-bit integer and 32-bit
/// float) into interleaved f32 samples.
pub fn decode_wav_bytes(bytes: &[u8]) -> Result<PcmClip, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".into());
    }
    let mut offset = 12usize;
    let mut format_tag = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits = 0u16;
    let mut data: Option<&[u8]> = None;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = read_u32(bytes, offset + 4).unwrap_or(0) as usize;
        let body_start = offset + 8;
        let body_end = body_start.saturating_add(size).min(bytes.len());
        let body = &bytes[body_start..body_end];
        if id == b"fmt " && body.len() >= 16 {
            format_tag = read_u16(body, 0).unwrap_or(0);
            channels = read_u16(body, 2).unwrap_or(0);
            sample_rate = read_u32(body, 4).unwrap_or(0);
            bits = read_u16(body, 14).unwrap_or(0);
            if format_tag == 0xFFFE && body.len() >= 26 {
                format_tag = read_u16(body, 24).unwrap_or(format_tag);
            }
        } else if id == b"data" {
            data = Some(body);
        }
        offset = body_start.saturating_add(size).saturating_add(size & 1);
    }
    if channels == 0 || sample_rate == 0 {
        return Err("WAV missing fmt chunk".into());
    }
    let data = data.ok_or_else(|| "WAV missing data chunk".to_string())?;
    let mut samples = Vec::new();
    match (format_tag, bits) {
        (1, 8) => {
            samples.reserve(data.len());
            for &b in data {
                samples.push((b as f32 - 128.0) * (1.0 / 128.0));
            }
        }
        (1, 16) => decode_i16_le_f32(data, &mut samples),
        (1, 24) => {
            samples.reserve(data.len() / 3);
            for chunk in data.chunks_exact(3) {
                let v = i32::from_le_bytes([0, chunk[0], chunk[1], chunk[2]]) >> 8;
                samples.push(v as f32 * (1.0 / 8_388_608.0));
            }
        }
        (1, 32) => decode_i32_le_f32(data, &mut samples),
        (3, 32) => {
            for chunk in data.chunks_exact(4) {
                samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
        }
        (tag, bits) => {
            return Err(format!(
                "unsupported WAV encoding tag={tag} bits={bits}"
            ));
        }
    }
    Ok(PcmClip::new(AudioFormat::new(sample_rate, channels), samples))
}

/// Decodes a local WAV file without spawning a process.
pub fn decode_wav_file(path: &str) -> Result<PcmClip, String> {
    let path = path.strip_prefix("file://").unwrap_or(path);
    let bytes = std::fs::read(path).map_err(|err| format!("read {path}: {err}"))?;
    decode_wav_bytes(&bytes)
}

/// Interprets raw interleaved f32 samples as a clip.
pub fn decode_raw_pcm(samples: Vec<f32>, format: AudioFormat) -> PcmClip {
    PcmClip::new(format, samples)
}

/// Maximum decoded audio size (64 MiB of f32 samples).
const MAX_AUDIO_BYTES: usize = 64 * 1024 * 1024;

/// Decodes an arbitrary media file to f32 PCM through the FFmpeg CLI pipe.
/// Returns an error when `ffmpeg` is not available or the source has no audio.
pub fn decode_audio_with_ffmpeg(source: &str, format: AudioFormat) -> Result<PcmClip, String> {
    let input = source.strip_prefix("file://").unwrap_or(source);
    if input.trim().is_empty() {
        return Err("empty audio source".into());
    }
    let input = if input.starts_with('-') {
        format!("./{input}")
    } else {
        input.to_string()
    };
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i", &input, "-vn", "-sn", "-dn"])
        .args(["-f", "f32le", "-ac", &format.channels.to_string()])
        .args(["-ar", &format.sample_rate.to_string(), "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("failed to spawn ffmpeg: {err}"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ffmpeg stdout unavailable".to_string())?;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match stdout.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if bytes.len() + n > MAX_AUDIO_BYTES {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("decoded audio exceeds size limit".into());
                }
                bytes.extend_from_slice(&chunk[..n]);
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("failed to read ffmpeg audio pipe: {err}"));
            }
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|err| format!("failed to wait for ffmpeg: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "ffmpeg audio decode failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let samples: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    Ok(PcmClip::new(format, samples))
}

/// Loads audio from a local source: `test://tone...` synthetic tones, WAV
/// files decoded in-process, and other formats through the optional FFmpeg
/// pipe.
pub fn decode_audio_source(source: &str, format: AudioFormat) -> Result<PcmClip, String> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err("empty audio source".into());
    }
    if let Some(rest) = trimmed.strip_prefix("test://") {
        let mut freq = 440.0f32;
        let mut duration_ms = 250u64;
        for part in rest.split(['.', ':', '-']) {
            if let Some(v) = part.strip_prefix("tone") {
                if let Ok(f) = v.parse::<f32>() {
                    freq = f;
                }
            }
            if let Some(v) = part.strip_prefix("audio") {
                if let Ok(ms) = v.parse::<u64>() {
                    duration_ms = ms;
                }
            }
            if let Ok(ms) = part.parse::<u64>() {
                if part.len() >= 3 || duration_ms == 250 {
                    duration_ms = ms;
                }
            }
        }
        return Ok(synthesize_tone(format, freq, duration_ms, 0.5));
    }
    let path = trimmed.strip_prefix("file://").unwrap_or(trimmed);
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".wav") || lower.ends_with(".wave") {
        return decode_wav_file(path);
    }
    decode_audio_with_ffmpeg(path, format)
}

/// Observable state of an [`AudioSink`] (backend label, real-device flag,
/// cumulative frames and failure state) for diagnostics and tests.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioSinkStats {
    pub label: String,
    pub is_real: bool,
    pub written_frames: u64,
    pub failed: bool,
}

impl AudioSinkStats {
    pub fn capture_null() -> Self {
        Self {
            label: "capture/null".to_string(),
            is_real: false,
            written_frames: 0,
            failed: false,
        }
    }
}

/// Audio output sink abstraction. Implementations receive interleaved f32
/// samples in `AudioFormat`; `write` must never block forever and must be
/// safe in tests (the deterministic memory sink simply appends).
pub trait AudioSink: fmt::Debug {
    fn write(&mut self, format: AudioFormat, samples: &[f32]);
    fn flush(&mut self) {}
    /// True for real device/process backed sinks.
    fn is_real(&self) -> bool {
        false
    }
    /// Backend state snapshot for diagnostics/tests.
    fn stats(&self) -> AudioSinkStats {
        AudioSinkStats {
            label: "custom".to_string(),
            is_real: self.is_real(),
            written_frames: 0,
            failed: false,
        }
    }
    /// Release real resources (process sinks kill/reap their child). The
    /// default implementation (memory/null sinks) has nothing to release;
    /// dropping the sink always performs the same cleanup.
    fn shutdown(&mut self) {}
}

/// Deterministic in-memory sink for tests (records produced PCM frames).
#[derive(Default)]
pub struct MemoryAudioSink {
    format: Option<AudioFormat>,
    samples: Vec<f32>,
    writes: u64,
    write_frames: u64,
}

impl fmt::Debug for MemoryAudioSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryAudioSink")
            .field("format", &self.format)
            .field("samples", &self.samples.len())
            .field("writes", &self.writes)
            .field("frames_written", &self.write_frames)
            .finish()
    }
}

impl MemoryAudioSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn format(&self) -> Option<AudioFormat> {
        self.format
    }

    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    pub fn take_samples(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.samples)
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    pub fn write_count(&self) -> u64 {
        self.writes
    }

    pub fn frames_written(&self) -> u64 {
        self.write_frames
    }

    pub fn peak_amplitude(&self) -> f32 {
        self.samples
            .iter()
            .fold(0.0f32, |acc, v| acc.max(v.abs()))
    }

    pub fn rms(&self) -> f32 {
        if self.samples.is_empty() {
            return 0.0;
        }
        // f64 accumulation (exact path; no approximation permitted).
        let sum: f64 = self
            .samples
            .iter()
            .map(|v| (*v as f64) * (*v as f64))
            .sum();
        (sum / self.samples.len() as f64).sqrt() as f32
    }
}

impl AudioSink for MemoryAudioSink {
    fn write(&mut self, format: AudioFormat, samples: &[f32]) {
        self.format = Some(format);
        self.writes += 1;
        self.write_frames += (samples.len() / format.channels.max(1) as usize) as u64;
        self.samples.extend_from_slice(samples);
    }

    fn stats(&self) -> AudioSinkStats {
        AudioSinkStats {
            label: "memory".to_string(),
            is_real: false,
            written_frames: self.write_frames,
            failed: false,
        }
    }
}

/// Sink that discards audio (default headless behavior).
#[derive(Debug, Default, Clone, Copy)]
pub struct NullAudioSink;

impl AudioSink for NullAudioSink {
    fn write(&mut self, _format: AudioFormat, _samples: &[f32]) {}

    fn stats(&self) -> AudioSinkStats {
        AudioSinkStats::capture_null()
    }
}

/// Supported external player command for optional real audio output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlayerCommandKind {
    PwCat,
    PwPlay,
    PaPlay,
    Ffplay,
    APlay,
    /// Generic raw-player invocation used when a caller supplies an explicit
    /// executable path (e.g. a test mock) without a known argument profile:
    /// no arguments are passed, raw f32le PCM is written to stdin.
    Generic,
}

impl PlayerCommandKind {
    /// Stable lowercase backend label used in diagnostics/stats.
    pub fn label(&self) -> &'static str {
        match self {
            PlayerCommandKind::PwCat => "pw-cat",
            PlayerCommandKind::PwPlay => "pw-play",
            PlayerCommandKind::PaPlay => "paplay",
            PlayerCommandKind::Ffplay => "ffplay",
            PlayerCommandKind::APlay => "aplay",
            PlayerCommandKind::Generic => "generic",
        }
    }

    /// Resolves a backend label (`pw-cat`, `pw-play`, `paplay`, `ffplay`,
    /// `aplay`, `cat`, `generic`) to its argument profile. Unknown labels
    /// return `None`.
    pub fn from_label(label: &str) -> Option<Self> {
        match label.trim().to_ascii_lowercase().as_str() {
            "pw-cat" | "pwcat" => Some(PlayerCommandKind::PwCat),
            "pw-play" | "pwplay" => Some(PlayerCommandKind::PwPlay),
            "paplay" | "pa-play" => Some(PlayerCommandKind::PaPlay),
            "ffplay" => Some(PlayerCommandKind::Ffplay),
            "aplay" => Some(PlayerCommandKind::APlay),
            "cat" | "generic" | "mock" => Some(PlayerCommandKind::Generic),
            _ => None,
        }
    }

    /// Default executable name for this profile.
    pub fn program_name(&self) -> &'static str {
        match self {
            PlayerCommandKind::PwCat => "pw-cat",
            PlayerCommandKind::PwPlay => "pw-play",
            PlayerCommandKind::PaPlay => "paplay",
            PlayerCommandKind::Ffplay => "ffplay",
            PlayerCommandKind::APlay => "aplay",
            PlayerCommandKind::Generic => "cat",
        }
    }
}

/// Returns the first available command-line PCM player on `PATH`.
pub fn available_player_command() -> Option<(PlayerCommandKind, String)> {
    available_player_command_in_path(None)
}

/// Searches for a PCM player executable, optionally restricted to an
/// explicit `PATH` string (used by tests to point at a mock directory
/// without mutating the process environment or touching a live device).
/// Detection only inspects file existence; it never spawns a process.
pub fn available_player_command_in_path(
    path_override: Option<&str>,
) -> Option<(PlayerCommandKind, String)> {
    for (kind, name) in [
        (PlayerCommandKind::PwCat, "pw-cat"),
        (PlayerCommandKind::PwPlay, "pw-play"),
        (PlayerCommandKind::PaPlay, "paplay"),
        (PlayerCommandKind::Ffplay, "ffplay"),
        (PlayerCommandKind::APlay, "aplay"),
        (PlayerCommandKind::Generic, "cat"),
    ] {
        if command_available_in_path(name, path_override) {
            return Some((kind, name.to_string()));
        }
    }
    None
}

fn command_available_in_path(name: &str, path_override: Option<&str>) -> bool {
    let paths = match path_override {
        Some(raw) => std::env::split_paths(raw).collect::<Vec<_>>(),
        None => {
            let Some(paths) = std::env::var_os("PATH") else {
                return false;
            };
            std::env::split_paths(&paths).collect()
        }
    };
    paths.iter().any(|dir| dir.join(name).is_file())
}

/// Resolved production audio backend (see [`resolve_audio_backend`]).
#[derive(Clone, Debug, PartialEq)]
pub enum AudioBackendKind {
    /// No real device: deterministic capture/null sink only.
    Capture,
    /// Explicitly selected external PCM player process.
    Command {
        kind: PlayerCommandKind,
        program: String,
    },
}

impl AudioBackendKind {
    pub fn label(&self) -> String {
        match self {
            AudioBackendKind::Capture => "capture".to_string(),
            AudioBackendKind::Command { kind, program } => {
                format!("{}:{}", kind.label(), program)
            }
        }
    }

    pub fn is_real(&self) -> bool {
        matches!(self, AudioBackendKind::Command { .. })
    }
}

/// Environment override variables honoured by [`resolve_audio_backend`] /
/// [`audio_backend_from_environment`]:
///
/// * `KANI_AUDIO_BACKEND` — `capture`/`null`/`off`/`memory`, a known player
///   label (`pw-cat`, `pw-play`, `paplay`, `ffplay`, `aplay`), or `auto`.
/// * `KANI_AUDIO_SINK` — explicit executable path/name for the player
///   process (takes precedence over backend-label program resolution).
pub const AUDIO_BACKEND_ENV: &str = "KANI_AUDIO_BACKEND";
pub const AUDIO_SINK_ENV: &str = "KANI_AUDIO_SINK";

fn audio_env_value(name: &str) -> Option<String> {
    std::env::var(name).ok().and_then(|v| {
        let trimmed = v.trim().to_string();
        (!trimmed.is_empty()).then_some(trimmed)
    })
}

/// Resolves the production audio backend from explicit overrides.
///
/// Precedence: `KANI_AUDIO_SINK` (explicit program; kind inferred from the
/// file name when recognisable, otherwise generic raw-cat) >
/// `KANI_AUDIO_BACKEND` (`capture`/`off`/`null`/`memory` force capture;
/// a player label selects that program; `auto`/unknown falls through to
/// PATH detection) > first available player on `PATH` when `allow_real`
/// is true. When `allow_real` is false (isolated/tests) the result is
/// always [`AudioBackendKind::Capture`] and no device/process is touched.
/// Detection never spawns a process; spawning happens only in
/// [`CommandAudioSink::with_command`].
pub fn resolve_audio_backend(allow_real: bool) -> AudioBackendKind {
    resolve_audio_backend_with(
        allow_real,
        audio_env_value(AUDIO_BACKEND_ENV).as_deref(),
        audio_env_value(AUDIO_SINK_ENV).as_deref(),
        None,
    )
}

/// [`resolve_audio_backend`] with injectable override values and an optional
/// explicit `PATH` string (for deterministic tests with mock commands).
pub fn resolve_audio_backend_with(
    allow_real: bool,
    backend_env: Option<&str>,
    sink_env: Option<&str>,
    path_override: Option<&str>,
) -> AudioBackendKind {
    if !allow_real {
        return AudioBackendKind::Capture;
    }
    if let Some(program) = sink_env.map(str::trim).filter(|v| !v.is_empty()) {
        let file_name = std::path::Path::new(program)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(program);
        let kind = PlayerCommandKind::from_label(file_name)
            .unwrap_or(PlayerCommandKind::Generic);
        return AudioBackendKind::Command {
            kind,
            program: program.to_string(),
        };
    }
    if let Some(raw) = backend_env.map(str::trim).filter(|v| !v.is_empty()) {
        let lower = raw.to_ascii_lowercase();
        match lower.as_str() {
            "capture" | "off" | "null" | "memory" | "none" => {
                return AudioBackendKind::Capture;
            }
            "auto" | "detect" => {}
            _ => {
                if let Some(kind) = PlayerCommandKind::from_label(&lower) {
                    let program = kind.program_name().to_string();
                    let available = if program.contains('/') {
                        std::path::Path::new(&program).is_file()
                    } else {
                        command_available_in_path(&program, path_override)
                    };
                    if available {
                        return AudioBackendKind::Command { kind, program };
                    }
                    return AudioBackendKind::Capture;
                }
                // Unknown label: deterministic capture fallback.
                return AudioBackendKind::Capture;
            }
        }
    }
    match available_player_command_in_path(path_override) {
        Some((kind, program)) => AudioBackendKind::Command { kind, program },
        None => AudioBackendKind::Capture,
    }
}

/// Resolves the backend from the process environment (see
/// [`resolve_audio_backend`]); kept as a named entry point for embedders.
pub fn audio_backend_from_environment(allow_real: bool) -> AudioBackendKind {
    resolve_audio_backend(allow_real)
}

/// Optional real playback sink writing raw f32le PCM to an external player
/// process. The child is killed and reaped on drop; a broken pipe degrades to
/// silent discarding rather than panicking or leaking a process.
pub struct CommandAudioSink {
    child: Child,
    stdin: Option<ChildStdin>,
    format: AudioFormat,
    backend: PlayerCommandKind,
    command: String,
    written_frames: u64,
    failed: bool,
}

impl fmt::Debug for CommandAudioSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommandAudioSink")
            .field("command", &self.command)
            .field("backend", &self.backend)
            .field("format", &self.format)
            .field("written_frames", &self.written_frames)
            .field("failed", &self.failed)
            .finish()
    }
}

impl CommandAudioSink {
    /// Spawns an available PCM player. Returns `None` if no player is found.
    pub fn new(format: AudioFormat) -> Option<Self> {
        let (kind, name) = available_player_command()?;
        Self::with_command(format, kind, &name)
    }

    pub fn with_command(
        format: AudioFormat,
        kind: PlayerCommandKind,
        program: &str,
    ) -> Option<Self> {
        let mut command = Command::new(program);
        match kind {
            PlayerCommandKind::PwCat => {
                command.args([
                    "--playback",
                    "--format",
                    "f32",
                    "--rate",
                    &format.sample_rate.to_string(),
                    "--channels",
                    &format.channels.to_string(),
                    "-",
                ]);
            }
            PlayerCommandKind::PwPlay => {
                command.args([
                    "--format",
                    "f32",
                    "--rate",
                    &format.sample_rate.to_string(),
                    "--channels",
                    &format.channels.to_string(),
                    "-",
                ]);
            }
            PlayerCommandKind::PaPlay => {
                command.args([
                    "--raw",
                    "--format=float32le",
                    &format!("--rate={}", format.sample_rate),
                    &format!("--channels={}", format.channels),
                ]);
            }
            PlayerCommandKind::Ffplay => {
                command.args([
                    "-v",
                    "error",
                    "-nodisp",
                    "-autoexit",
                    "-f",
                    "f32le",
                    "-ar",
                    &format.sample_rate.to_string(),
                    "-ac",
                    &format.channels.to_string(),
                    "-i",
                    "pipe:0",
                ]);
            }
            PlayerCommandKind::APlay => {
                command.args([
                    "-q",
                    "-t",
                    "raw",
                    "-f",
                    "FLOAT_LE",
                    "-r",
                    &format.sample_rate.to_string(),
                    "-c",
                    &format.channels.to_string(),
                    "-",
                ]);
            }
            PlayerCommandKind::Generic => {}
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = command.spawn().ok()?;
        let stdin = child.stdin.take();
        Some(Self {
            child,
            stdin,
            format,
            backend: kind,
            command: program.to_string(),
            written_frames: 0,
            failed: false,
        })
    }

    pub fn backend(&self) -> &PlayerCommandKind {
        &self.backend
    }

    pub fn command_name(&self) -> &str {
        &self.command
    }

    pub fn written_frames(&self) -> u64 {
        self.written_frames
    }

    pub fn has_failed(&self) -> bool {
        self.failed
    }

    /// Child process id (for diagnostics/tests; `0` once reaped).
    pub fn child_pid(&self) -> u32 {
        self.child.id()
    }

    /// True while the child has not yet been observed to exit.
    pub fn child_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn shutdown(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl AudioSink for CommandAudioSink {
    fn write(&mut self, format: AudioFormat, samples: &[f32]) {
        if self.failed || self.format.channels != format.channels {
            return;
        }
        let Some(stdin) = self.stdin.as_mut() else {
            self.failed = true;
            return;
        };
        let mut bytes = Vec::with_capacity(samples.len() * 4);
        f32_to_le_bytes_into(samples, &mut bytes);
        match stdin.write_all(&bytes).and_then(|_| stdin.flush()) {
            Ok(()) => {
                self.written_frames +=
                    (samples.len() / format.channels.max(1) as usize) as u64;
            }
            Err(_) => {
                self.failed = true;
                self.shutdown();
            }
        }
    }

    fn flush(&mut self) {
        if let Some(stdin) = self.stdin.as_mut() {
            if stdin.flush().is_err() {
                self.failed = true;
            }
        }
    }

    fn is_real(&self) -> bool {
        true
    }

    fn stats(&self) -> AudioSinkStats {
        AudioSinkStats {
            label: format!("{}:{}", self.backend.label(), self.command),
            is_real: true,
            written_frames: self.written_frames,
            failed: self.failed,
        }
    }

    fn shutdown(&mut self) {
        self.shutdown_take();
    }
}

impl CommandAudioSink {
    fn shutdown_take(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for CommandAudioSink {
    fn drop(&mut self) {
        self.shutdown_take();
    }
}

/// One mixed audio voice with independent position, gain, mute and loop count.
#[derive(Clone, Debug)]
pub struct AudioVoice {
    pub clip: PcmClip,
    pub position_frames: usize,
    /// -1 = infinite, 0 = play once, n = additional loops.
    pub loops: i64,
    pub loops_completed: i64,
    pub volume: f32,
    pub muted: bool,
    pub playing: bool,
}

impl AudioVoice {
    pub fn new(clip: PcmClip) -> Self {
        Self {
            clip,
            position_frames: 0,
            loops: 0,
            loops_completed: 0,
            volume: 1.0,
            muted: false,
            playing: false,
        }
    }

    pub fn set_loops(&mut self, loops: i64) {
        self.loops = loops;
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 0.0 };
    }

    pub fn duration_ms(&self) -> u64 {
        self.clip.duration_ms()
    }

    pub fn position_ms(&self) -> u64 {
        let frames = self.position_frames as u128;
        let rate = self.clip.format.sample_rate.max(1) as u128;
        ((frames * 1000) / rate) as u64
    }

    pub fn seek_ms(&mut self, ms: u64) {
        let frames = self.clip.format.frame_count_from_ms(ms);
        let total = self.clip.frames();
        self.position_frames = if total == 0 { 0 } else { frames.min(total.saturating_sub(1)) };
    }

    pub fn finished(&self) -> bool {
        !self.playing && self.position_frames >= self.clip.frames() && self.clip.frames() > 0
    }

    /// Mixes `frames` frames into `out` (interleaved f32), advancing position
    /// and handling loop counts. Returns true if the voice is still playing.
    ///
    /// Fast path: when the clip can fill whole segments without wrapping
    /// (channels agree, gain non-zero) the contiguous run is handed to
    /// [`mix_add_gain`] (AVX2+FMA / NEON where available, scalar FMA
    /// otherwise). Loop/edge bookkeeping stays in this function and the
    /// observable state transitions are identical to the per-frame loop.
    pub fn mix_into(&mut self, out: &mut [f32], channels: usize, frames: usize) -> bool {
        if !self.playing || self.clip.is_empty() {
            return self.playing;
        }
        let clip_channels = self.clip.format.channels.max(1) as usize;
        let total_frames = self.clip.frames();
        let gain = if self.muted { 0.0 } else { self.volume.clamp(0.0, 1.0) };
        let mut still_playing = true;
        let mut frame = 0usize;
        // Contiguous fast path (same channel count, non-zero gain).
        if channels == clip_channels && gain != 0.0 && total_frames > 0 {
            while frame < frames {
                if self.position_frames >= total_frames {
                    if self.loops < 0 || self.loops_completed < self.loops {
                        if self.loops >= 0 {
                            self.loops_completed += 1;
                        }
                        self.position_frames = 0;
                    } else {
                        self.playing = false;
                        break;
                    }
                }
                let avail = (total_frames - self.position_frames).min(frames - frame);
                let src_start = self.position_frames * clip_channels;
                let dst_start = frame * channels;
                mix_add_gain(
                    &mut out[dst_start..dst_start + avail * channels],
                    &self.clip.samples[src_start..src_start + avail * clip_channels],
                    gain,
                );
                self.position_frames += avail;
                frame += avail;
                if self.position_frames >= total_frames
                    && !(self.loops < 0 || self.loops_completed < self.loops)
                {
                    self.playing = false;
                    break;
                }
            }
            return if frame >= frames {
                self.playing
            } else {
                false
            };
        }
        for frame in frame..frames {
            if !self.playing {
                still_playing = false;
                break;
            }
            if total_frames == 0 {
                self.playing = false;
                still_playing = false;
                break;
            }
            if self.position_frames >= total_frames {
                if self.loops < 0 || self.loops_completed < self.loops {
                    if self.loops >= 0 {
                        self.loops_completed += 1;
                    }
                    self.position_frames = 0;
                } else {
                    self.playing = false;
                    still_playing = false;
                    break;
                }
            }
            let src_frame = self.position_frames.min(total_frames - 1);
            for ch in 0..channels.min(clip_channels) {
                let src = self.clip.samples[src_frame * clip_channels + ch];
                out[frame * channels + ch] = src.mul_add(gain, out[frame * channels + ch]);
            }
            self.position_frames += 1;
            if self.position_frames >= total_frames
                && !(self.loops < 0 || self.loops_completed < self.loops)
            {
                self.playing = false;
                still_playing = false;
                break;
            }
        }
        still_playing
    }
}

/// Multi-voice software mixer writing mixed f32 PCM to an injectable sink.
pub struct AudioMixer {
    pub format: AudioFormat,
    pub sink: Box<dyn AudioSink>,
    voices: Vec<AudioVoice>,
    total_frames_rendered: u64,
}

impl fmt::Debug for AudioMixer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AudioMixer")
            .field("format", &self.format)
            .field("voices", &self.voices.len())
            .field("total_frames_rendered", &self.total_frames_rendered)
            .finish()
    }
}

impl AudioMixer {
    pub fn new(format: AudioFormat, sink: Box<dyn AudioSink>) -> Self {
        Self {
            format,
            sink,
            voices: Vec::new(),
            total_frames_rendered: 0,
        }
    }

    pub fn with_null_sink(format: AudioFormat) -> Self {
        Self::new(format, Box::new(NullAudioSink))
    }

    pub fn add_voice(&mut self, clip: PcmClip) -> usize {
        self.voices.push(AudioVoice::new(clip));
        self.voices.len() - 1
    }

    pub fn voice(&self, index: usize) -> Option<&AudioVoice> {
        self.voices.get(index)
    }

    pub fn voice_mut(&mut self, index: usize) -> Option<&mut AudioVoice> {
        self.voices.get_mut(index)
    }

    pub fn voice_count(&self) -> usize {
        self.voices.len()
    }

    pub fn clear(&mut self) {
        self.voices.clear();
    }

    pub fn total_frames_rendered(&self) -> u64 {
        self.total_frames_rendered
    }

    pub fn any_playing(&self) -> bool {
        self.voices.iter().any(|v| v.playing)
    }

    /// Renders `frames` mixed frames (interleaved f32), clamps to `-1..=1`,
    /// writes them to the sink and advances all voices.
    pub fn render(&mut self, frames: usize) -> Vec<f32> {
        let channels = self.format.channels.max(1) as usize;
        let mut out = vec![0.0f32; frames * channels];
        for voice in &mut self.voices {
            if voice.playing {
                voice.mix_into(&mut out, channels, frames);
            }
        }
        clamp_finite(&mut out);
        self.sink.write(self.format, &out);
        self.total_frames_rendered += frames as u64;
        out
    }

    /// Renders the number of frames corresponding to `delta_ms`.
    pub fn render_ms(&mut self, delta_ms: u64) -> Vec<f32> {
        let frames = self.format.frame_count_from_ms(delta_ms);
        self.render(frames)
    }

    /// Stop/pause all voices without clearing loaded clips.
    pub fn set_all_playing(&mut self, playing: bool) {
        for voice in &mut self.voices {
            voice.playing = playing;
        }
    }

    /// Backend state snapshot of the underlying sink.
    pub fn sink_stats(&self) -> AudioSinkStats {
        self.sink.stats()
    }

    /// Kill/reap any real child process behind the sink (no-op for
    /// memory/null sinks).
    pub fn shutdown_sink(&mut self) {
        self.sink.shutdown();
    }
}

/// Software single-clip audio player used by SoundEffect/MediaPlayer style
/// controllers. Always produces deterministic PCM to an injectable sink.
#[derive(Debug)]
pub struct SoftwareAudioPlayer {
    pub mixer: AudioMixer,
    clip: Option<PcmClip>,
    loops: i64,
    volume: f32,
    muted: bool,
}

impl SoftwareAudioPlayer {
    pub fn new(format: AudioFormat, sink: Box<dyn AudioSink>) -> Self {
        Self {
            mixer: AudioMixer::new(format, sink),
            clip: None,
            loops: 0,
            volume: 1.0,
            muted: false,
        }
    }

    pub fn load_clip(&mut self, clip: PcmClip) {
        self.clip = Some(clip);
        self.mixer.clear();
    }

    pub fn load_source(&mut self, source: &str) -> Result<(), String> {
        let clip = decode_audio_source(source, self.mixer.format)?;
        self.load_clip(clip);
        Ok(())
    }

    pub fn play(&mut self) {
        let Some(clip) = self.clip.clone() else {
            return;
        };
        if self.mixer.voice_count() == 0 {
            let index = self.mixer.add_voice(clip);
            if let Some(voice) = self.mixer.voice_mut(index) {
                voice.loops = self.loops;
                voice.playing = true;
                voice.volume = self.volume;
                voice.muted = self.muted;
            }
        } else if let Some(voice) = self.mixer.voice_mut(0) {
            if voice.position_frames >= voice.clip.frames() {
                voice.position_frames = 0;
                voice.loops_completed = 0;
            }
            voice.loops = self.loops;
            voice.playing = true;
            voice.volume = self.volume;
            voice.muted = self.muted;
        }
    }

    pub fn stop(&mut self) {
        if let Some(voice) = self.mixer.voice_mut(0) {
            voice.playing = false;
            voice.position_frames = 0;
            voice.loops_completed = 0;
        }
    }

    pub fn pause(&mut self) {
        if let Some(voice) = self.mixer.voice_mut(0) {
            voice.playing = false;
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 0.0 };
        if let Some(voice) = self.mixer.voice_mut(0) {
            voice.set_volume(self.volume);
        }
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        if let Some(voice) = self.mixer.voice_mut(0) {
            voice.muted = muted;
        }
    }

    pub fn set_loops(&mut self, loops: i64) {
        self.loops = loops;
        if let Some(voice) = self.mixer.voice_mut(0) {
            voice.set_loops(loops);
        }
    }

    pub fn is_playing(&self) -> bool {
        self.mixer.any_playing()
    }

    pub fn position_ms(&self) -> u64 {
        self.mixer.voice(0).map(|v| v.position_ms()).unwrap_or(0)
    }

    pub fn duration_ms(&self) -> u64 {
        self.clip.as_ref().map(|c| c.duration_ms()).unwrap_or(0)
    }

    pub fn render_ms(&mut self, delta_ms: u64) -> Vec<f32> {
        self.mixer.render_ms(delta_ms)
    }

    /// Seeks the active voice (clamped to the clip); resets loop counters
    /// when seeking strictly inside the clip.
    pub fn seek_ms(&mut self, ms: u64) {
        if let Some(voice) = self.mixer.voice_mut(0) {
            voice.seek_ms(ms);
            voice.loops_completed = 0;
        }
    }

    pub fn seek_fraction(&mut self, fraction: f32) {
        let duration = self.duration_ms();
        if duration == 0 {
            return;
        }
        let clamped = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.seek_ms(((duration as f32) * clamped).round() as u64);
    }

    pub fn loops_completed(&self) -> i64 {
        self.mixer.voice(0).map(|v| v.loops_completed).unwrap_or(0)
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn muted(&self) -> bool {
        self.muted
    }

    pub fn loops(&self) -> i64 {
        self.loops
    }

    /// Backend state snapshot of the underlying sink.
    pub fn sink_stats(&self) -> AudioSinkStats {
        self.mixer.sink_stats()
    }

    /// Kill/reap any real child process behind the sink.
    pub fn shutdown(&mut self) {
        self.mixer.shutdown_sink();
    }

    /// Drops the loaded clip and voice and kills/reaps any real child
    /// process behind the sink (reload/destroy cleanup path).
    pub fn clear_and_shutdown(&mut self) {
        self.mixer.clear();
        self.clip = None;
        self.mixer.shutdown_sink();
    }
}

#[cfg(test)]
mod simd_kernel_tests {
    use super::*;

    fn reference_mix(dst: &mut [f32], src: &[f32], gain: f32) {
        for (d, s) in dst.iter_mut().zip(src.iter()) {
            *d = s.mul_add(gain, *d);
        }
    }

    #[test]
    fn mix_add_gain_matches_scalar_all_lengths() {
        // Exercises AVX2+tail and scalar paths (lengths 0,1,7,8,9,1000).
        for n in [0usize, 1, 3, 7, 8, 9, 15, 16, 1000] {
            let src: Vec<f32> = (0..n).map(|i| (i as f32 - 17.0) * 0.013).collect();
            let mut got: Vec<f32> = (0..n).map(|i| i as f32 * 0.001).collect();
            let mut want = got.clone();
            mix_add_gain(&mut got, &src, 0.75);
            reference_mix(&mut want, &src, 0.75);
            for (g, w) in got.iter().zip(&want) {
                assert!((g - w).abs() <= 1e-6, "n={n} {g} vs {w}");
            }
        }
    }

    #[test]
    fn mix_add_gain_zero_gain_is_noop() {
        let mut dst = vec![1.0f32, -2.0, 3.0];
        let before = dst.clone();
        mix_add_gain(&mut dst, &[9.0, 9.0, 9.0], 0.0);
        assert_eq!(dst, before);
    }

    #[test]
    fn clamp_finite_handles_nan_inf_and_extremes() {
        let mut buf = vec![
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            2.0,
            -2.0,
            0.5,
            -0.5,
            0.0,
            1.0,
            -1.0,
            123.0,
            -456.0,
        ];
        clamp_finite(&mut buf);
        assert!(buf.iter().all(|v| v.is_finite()));
        assert_eq!(buf[0], 0.0);
        assert_eq!(buf[1], 1.0);
        assert_eq!(buf[2], -1.0);
        assert_eq!(buf[3], 1.0);
        assert_eq!(buf[4], -1.0);
        assert_eq!(buf[5], 0.5);
    }

    #[test]
    fn clamp_finite_odd_lengths() {
        for n in [0usize, 1, 7, 8, 9, 31] {
            let mut buf: Vec<f32> = (0..n).map(|i| i as f32 * 0.5 - 3.0).collect();
            let mut want = buf.clone();
            clamp_finite_scalar(&mut want);
            clamp_finite(&mut buf);
            assert_eq!(buf, want, "n={n}");
        }
    }

    #[test]
    fn decode_i16_i32_matches_scalar() {
        let data16: Vec<u8> = (0..513u32)
            .flat_map(|i| ((i * 37) as i16).to_le_bytes())
            .collect();
        let mut got = Vec::new();
        decode_i16_le_f32(&data16, &mut got);
        let mut want = vec![0.0f32; got.len()];
        decode_i16_scalar(&data16, &mut want);
        assert_eq!(got, want);

        let data32: Vec<u8> = (0..257u32)
            .flat_map(|i| ((i as i32 * 1_000_003) - 500_000).to_le_bytes())
            .collect();
        let mut got = Vec::new();
        decode_i32_le_f32(&data32, &mut got);
        let mut want = vec![0.0f32; got.len()];
        decode_i32_scalar(&data32, &mut want);
        assert_eq!(got, want);
    }

    #[test]
    fn mixer_loop_boundaries_match_state_machine() {
        // 4-frame clip, loops=1, render 10 frames: 4 + 4 + 2 silent + stop.
        let fmt = AudioFormat::new(48_000, 2);
        let clip = PcmClip::new(fmt, vec![0.5, -0.5, 0.25, -0.25, 0.125, -0.125, 1.0, -1.0]);
        let mut mixer = AudioMixer::new(fmt, Box::new(NullAudioSink));
        let idx = mixer.add_voice(clip);
        {
            let v = mixer.voice_mut(idx).unwrap();
            v.loops = 1;
            v.volume = 1.0;
            v.playing = true;
        }
        let out = mixer.render(10);
        assert_eq!(out.len(), 20);
        // frames 0..3, loop 0..3, remaining 2 frames silent.
        assert!((out[0] - 0.5).abs() < 1e-6 && (out[1] + 0.5).abs() < 1e-6);
        assert!((out[8] - 0.5).abs() < 1e-6, "loop restart {out:?}");
        assert_eq!(out[16], 0.0);
        assert_eq!(out[18], 0.0);
        assert!(!mixer.any_playing());
        assert_eq!(mixer.voice(idx).unwrap().loops_completed, 1);
    }

    #[test]
    fn mixer_infinite_loop_and_mute_silence() {
        let fmt = AudioFormat::new(48_000, 1);
        let clip = PcmClip::new(fmt, vec![1.0, 1.0]);
        let mut mixer = AudioMixer::new(fmt, Box::new(NullAudioSink));
        let idx = mixer.add_voice(clip);
        {
            let v = mixer.voice_mut(idx).unwrap();
            v.loops = -1;
            v.playing = true;
        }
        let out = mixer.render(5);
        assert!(out.iter().all(|v| *v == 1.0), "{out:?}");
        assert!(mixer.any_playing());
        mixer.voice_mut(idx).unwrap().muted = true;
        let out = mixer.render(2);
        assert!(out.iter().all(|v| *v == 0.0), "{out:?}");
    }

    #[test]
    fn f32_to_le_bytes_roundtrip() {
        let samples = vec![0.0f32, 1.0, -1.0, 0.5, f32::NAN];
        let mut bytes = Vec::new();
        f32_to_le_bytes_into(&samples, &mut bytes);
        assert_eq!(bytes.len(), samples.len() * 4);
        for (i, s) in samples.iter().enumerate() {
            assert_eq!(
                f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap()).to_bits(),
                s.to_bits()
            );
        }
    }

    #[test]
    fn simd_kernels_benchmark_smoke() {
        // Micro-benchmark guard: timing printed (not asserted; CI-friendly).
        // Fails only on panic/mismatch. Run with --nocapture to see numbers.
        let n = 1_000_000usize;
        let src: Vec<f32> = (0..n).map(|i| ((i % 997) as f32) * 0.001 - 0.5).collect();
        let mut dst = vec![0.0f32; n];
        let t0 = std::time::Instant::now();
        mix_add_gain(&mut dst, &src, 0.8);
        let simd_us = t0.elapsed().as_micros();
        let mut dst2 = vec![0.0f32; n];
        let t1 = std::time::Instant::now();
        mix_add_gain_scalar(&mut dst2, &src, 0.8);
        let scalar_us = t1.elapsed().as_micros();
        eprintln!(
            "mix_add_gain n={n}: simd={simd_us}us scalar={scalar_us}us (host AVX2={})",
            is_x86_feature_detected!("avx2")
        );
        assert!(dst.iter().zip(&dst2).all(|(a, b)| (a - b).abs() < 1e-5));
    }
}
