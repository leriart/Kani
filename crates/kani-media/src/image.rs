// SPDX-License-Identifier: AGPL-3.0-only
//! Pure-Rust image and animated-image backend.
//!
//! Decodes static PNG/JPEG/WebP/BMP images and animated GIF/APNG/WebP files
//! entirely in process with the `image` crate (which uses `gif` for GIFs)
//! and exposes the result through the `kani_shell::media` traits. No FFmpeg
//! binary, display, audio server or network access is required.

use std::io::Cursor;
use std::time::Duration;

use image::AnimationDecoder;
use image::codecs::gif::GifDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use kani_shell::media::{
    MediaBackend, MediaError, MediaFrame, MediaInfo, MediaSnapshot, VideoFrameSource,
};

use crate::transport::Transport;

/// GIF/APNG encoders commonly write a zero delay; browsers and Qt treat that
/// as a 10 fps fallback, so do the same here.
const ZERO_DELAY_FALLBACK_MS: u64 = 100;
/// Upper bound for the RGBA buffers held by one animated image.
const MAX_TOTAL_PIXEL_BYTES: usize = 512 * 1024 * 1024;
/// Guard against absurd frame counts in malformed files.
const MAX_FRAMES: usize = 100_000;

#[derive(Debug, Clone)]
struct ImageFrame {
    pixels: Vec<u8>,
    start_ms: u64,
    delay_ms: u64,
}

/// Decoded supported image formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormatKind {
    Png,
    Gif,
    Jpeg,
    WebP,
    Bmp,
}

/// Sniffs a supported image format from its magic bytes.
pub fn sniff_image_format(bytes: &[u8]) -> Option<ImageFormatKind> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormatKind::Png)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(ImageFormatKind::Gif)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageFormatKind::Jpeg)
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(ImageFormatKind::WebP)
    } else if bytes.starts_with(b"BM") {
        Some(ImageFormatKind::Bmp)
    } else {
        None
    }
}

/// Returns true if `bytes` look like an image format this backend handles.
pub fn is_supported_image_bytes(bytes: &[u8]) -> bool {
    sniff_image_format(bytes).is_some()
}

/// Returns true if `path` is a readable file whose header is a supported
/// image format. Used by [`crate::MediaHub`] to route sources.
pub fn is_supported_image_path(path: &str) -> bool {
    let Some(path) = normalize_local_path(path) else {
        return false;
    };
    let mut header = [0u8; 12];
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    use std::io::Read;
    let Ok(read) = file.read(&mut header) else {
        return false;
    };
    is_supported_image_bytes(&header[..read])
}

/// Strips an optional `file://` prefix for local paths.
pub(crate) fn normalize_local_path(source: &str) -> Option<String> {
    if source.is_empty() {
        return None;
    }
    if let Some(rest) = source.strip_prefix("file://") {
        if rest.is_empty() {
            return None;
        }
        Some(rest.to_string())
    } else {
        Some(source.to_string())
    }
}

/// Pure-Rust image/animated-image backend.
///
/// All frames are decoded at load time and kept in memory as tightly packed
/// RGBA8. [`frame_at`](VideoFrameSource::frame_at) is therefore a cheap
/// bounded copy that is safe to call from the UI/render side; loading and
/// animated images without FFmpeg do not spawn any process or thread.
#[derive(Debug)]
pub struct AnimatedImageBackend {
    transport: Transport,
    frames: Vec<ImageFrame>,
    width: u32,
    height: u32,
    animated: bool,
}

impl Default for AnimatedImageBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimatedImageBackend {
    pub fn new() -> Self {
        Self {
            transport: Transport::new(),
            frames: Vec::new(),
            width: 0,
            height: 0,
            animated: false,
        }
    }

    /// Loads an image or animated image from the local filesystem.
    ///
    /// A `file://` prefix is accepted; URLs and remote sources are rejected
    /// because this backend never performs network I/O.
    pub fn load_file(&mut self, source: &str) -> Result<MediaInfo, MediaError> {
        if source.is_empty() {
            return Err(MediaError::Backend("empty source".into()));
        }
        let path = normalize_local_path(source)
            .ok_or_else(|| MediaError::Backend("empty source".into()))?;
        let bytes = std::fs::read(&path).map_err(|err| {
            MediaError::Backend(format!("failed to read image '{source}': {err}"))
        })?;
        self.load_bytes(source, &bytes)
    }

    /// Decodes already-loaded image bytes. `source` is stored verbatim in
    /// [`MediaInfo::source`] and in snapshots.
    pub fn load_bytes(&mut self, source: &str, bytes: &[u8]) -> Result<MediaInfo, MediaError> {
        if source.is_empty() {
            return Err(MediaError::Backend("empty source".into()));
        }
        let (width, height, frames, animated) = decode_image(source, bytes)?;
        let duration_ms = if animated {
            let total: u64 = frames
                .iter()
                .map(|frame| frame.delay_ms)
                .fold(0u64, u64::saturating_add);
            if total > 0 { Some(total) } else { None }
        } else {
            None
        };
        let info = MediaInfo {
            source: source.to_string(),
            duration_ms,
            width,
            height,
            has_video: true,
            has_audio: false,
            title: None,
        };
        self.transport.set_loaded(info.clone());
        self.frames = frames;
        self.width = width;
        self.height = height;
        self.animated = animated;
        Ok(info)
    }

    /// Number of decoded frames (1 for a static image).
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// Per-frame delays in milliseconds (empty when unloaded).
    pub fn frame_delays_ms(&self) -> Vec<u64> {
        self.frames.iter().map(|frame| frame.delay_ms).collect()
    }

    /// True when the loaded source has more than one frame.
    pub fn is_animated(&self) -> bool {
        self.animated
    }

    /// Frame index shown at `position_ms`, or `None` when unloaded.
    pub fn frame_index_at(&self, position_ms: u64) -> Option<usize> {
        if self.frames.is_empty() {
            return None;
        }
        if !self.animated || self.frames.len() == 1 {
            return Some(0);
        }
        let total = self.transport.info.duration_ms.unwrap_or(0);
        let mut pos = position_ms;
        if total > 0 {
            if self.transport.looping {
                pos %= total;
            } else if pos >= total {
                pos = total.saturating_sub(1);
            }
        }
        let mut index = self.frames.len() - 1;
        for (i, frame) in self.frames.iter().enumerate() {
            if pos < frame.start_ms.saturating_add(frame.delay_ms) {
                index = i;
                break;
            }
        }
        Some(index)
    }
}

impl MediaBackend for AnimatedImageBackend {
    fn load(&mut self, source: &str) -> Result<MediaInfo, MediaError> {
        self.load_file(source)
    }

    fn play(&mut self) -> Result<(), MediaError> {
        self.transport.play()
    }

    fn pause(&mut self) -> Result<(), MediaError> {
        self.transport.pause()
    }

    fn stop(&mut self) -> Result<(), MediaError> {
        self.transport.stop()
    }

    fn seek(&mut self, position_ms: u64) -> Result<(), MediaError> {
        self.transport.seek(position_ms)
    }

    fn set_volume(&mut self, volume: f32) {
        self.transport.set_volume(volume);
    }

    fn set_muted(&mut self, muted: bool) {
        self.transport.set_muted(muted);
    }

    fn set_looping(&mut self, looping: bool) {
        self.transport.set_looping(looping);
    }

    fn tick(&mut self, delta_ms: u64) {
        self.transport.tick(delta_ms);
    }

    fn snapshot(&self) -> MediaSnapshot {
        self.transport.snapshot()
    }
}

impl VideoFrameSource for AnimatedImageBackend {
    fn video_info(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn frame_at(&mut self, position_ms: u64) -> Result<MediaFrame, MediaError> {
        self.transport.require_loaded()?;
        let index = self
            .frame_index_at(position_ms)
            .ok_or(MediaError::NotLoaded)?;
        let frame = &self.frames[index];
        let pts_ms = if self.animated { frame.start_ms } else { 0 };
        let sequence = self.transport.next_sequence();
        Ok(MediaFrame {
            width: self.width,
            height: self.height,
            pixels: frame.pixels.clone(),
            pts_ms,
            sequence,
        })
    }
}

fn decode_image(
    source: &str,
    bytes: &[u8],
) -> Result<(u32, u32, Vec<ImageFrame>, bool), MediaError> {
    let kind = sniff_image_format(bytes).ok_or_else(|| {
        MediaError::Unsupported(format!("unrecognized image data for '{source}'"))
    })?;
    let decoded = match kind {
        ImageFormatKind::Png => decode_png(source, bytes)?,
        ImageFormatKind::Gif => decode_animation(source, bytes, AnimationKind::Gif)?,
        ImageFormatKind::WebP => decode_webp(source, bytes)?,
        ImageFormatKind::Jpeg | ImageFormatKind::Bmp => {
            let image = image::load_from_memory(bytes).map_err(|err| {
                MediaError::Backend(format!("failed to decode image '{source}': {err}"))
            })?;
            let rgba = image.to_rgba8();
            let (width, height) = rgba.dimensions();
            (
                width,
                height,
                vec![ImageFrame {
                    pixels: rgba.into_raw(),
                    start_ms: 0,
                    delay_ms: 0,
                }],
                false,
            )
        }
    };
    validate_decoded(source, decoded)
}

fn decode_png(
    source: &str,
    bytes: &[u8],
) -> Result<(u32, u32, Vec<ImageFrame>, bool), MediaError> {
    let decoder = PngDecoder::new(Cursor::new(bytes)).map_err(|err| {
        MediaError::Backend(format!("failed to decode PNG '{source}': {err}"))
    })?;
    let is_apng = decoder.is_apng().map_err(|err| {
        MediaError::Backend(format!("failed to inspect PNG '{source}': {err}"))
    })?;
    if is_apng {
        let decoder = PngDecoder::new(Cursor::new(bytes)).map_err(|err| {
            MediaError::Backend(format!("failed to decode APNG '{source}': {err}"))
        })?;
        let apng = decoder.apng().map_err(|err| {
            MediaError::Backend(format!("failed to decode APNG '{source}': {err}"))
        })?;
        decode_frames(source, apng.into_frames())
    } else {
        let image = image::load_from_memory(bytes).map_err(|err| {
            MediaError::Backend(format!("failed to decode PNG '{source}': {err}"))
        })?;
        let rgba = image.to_rgba8();
        let (width, height) = rgba.dimensions();
        Ok((
            width,
            height,
            vec![ImageFrame {
                pixels: rgba.into_raw(),
                start_ms: 0,
                delay_ms: 0,
            }],
            false,
        ))
    }
}

enum AnimationKind {
    Gif,
}

fn decode_animation(
    source: &str,
    bytes: &[u8],
    kind: AnimationKind,
) -> Result<(u32, u32, Vec<ImageFrame>, bool), MediaError> {
    match kind {
        AnimationKind::Gif => {
            let decoder = GifDecoder::new(Cursor::new(bytes)).map_err(|err| {
                MediaError::Backend(format!("failed to decode GIF '{source}': {err}"))
            })?;
            decode_frames(source, decoder.into_frames())
        }
    }
}

fn decode_webp(
    source: &str,
    bytes: &[u8],
) -> Result<(u32, u32, Vec<ImageFrame>, bool), MediaError> {
    let decoder = WebPDecoder::new(Cursor::new(bytes)).map_err(|err| {
        MediaError::Backend(format!("failed to decode WebP '{source}': {err}"))
    })?;
    if decoder.has_animation() {
        decode_frames(source, decoder.into_frames())
    } else {
        let image = image::load_from_memory(bytes).map_err(|err| {
            MediaError::Backend(format!("failed to decode WebP '{source}': {err}"))
        })?;
        let rgba = image.to_rgba8();
        let (width, height) = rgba.dimensions();
        Ok((
            width,
            height,
            vec![ImageFrame {
                pixels: rgba.into_raw(),
                start_ms: 0,
                delay_ms: 0,
            }],
            false,
        ))
    }
}

fn decode_frames(
    source: &str,
    frames: image::Frames<'_>,
) -> Result<(u32, u32, Vec<ImageFrame>, bool), MediaError> {
    let mut out = Vec::new();
    let mut width = 0;
    let mut height = 0;
    let mut start_ms = 0u64;
    for (index, frame) in frames.enumerate() {
        if index >= MAX_FRAMES {
            return Err(MediaError::Backend(format!(
                "animated image '{source}' has too many frames"
            )));
        }
        let frame = frame.map_err(|err| {
            MediaError::Backend(format!("failed to decode frame {index} of '{source}': {err}"))
        })?;
        let delay: Duration = frame.delay().into();
        let mut delay_ms = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX);
        if delay_ms == 0 {
            delay_ms = ZERO_DELAY_FALLBACK_MS;
        }
        let buffer = frame.into_buffer();
        let (w, h) = buffer.dimensions();
        if index == 0 {
            width = w;
            height = h;
        } else if (w, h) != (width, height) {
            // image's animation decoders composite to canvas dimensions; a
            // mismatch means a malformed/cropped stream we cannot present
            // consistently.
            return Err(MediaError::Backend(format!(
                "animated image '{source}' changed dimensions mid-stream"
            )));
        }
        out.push(ImageFrame {
            pixels: buffer.into_raw(),
            start_ms,
            delay_ms,
        });
        start_ms = start_ms.saturating_add(delay_ms);
    }
    if out.is_empty() {
        return Err(MediaError::Backend(format!(
            "animated image '{source}' contains no frames"
        )));
    }
    // A single-frame animation is just a static image.
    let animated = out.len() > 1;
    if !animated {
        out[0].start_ms = 0;
        out[0].delay_ms = 0;
    }
    Ok((width, height, out, animated))
}

fn validate_decoded(
    source: &str,
    (width, height, frames, animated): (u32, u32, Vec<ImageFrame>, bool),
) -> Result<(u32, u32, Vec<ImageFrame>, bool), MediaError> {
    if width == 0 || height == 0 {
        return Err(MediaError::Backend(format!(
            "image '{source}' has zero dimensions"
        )));
    }
    let frame_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| MediaError::Backend(format!("image '{source}' is too large")))?;
    let total = frame_bytes
        .checked_mul(frames.len())
        .ok_or_else(|| MediaError::Backend(format!("image '{source}' is too large")))?;
    if total > MAX_TOTAL_PIXEL_BYTES {
        return Err(MediaError::Backend(format!(
            "image '{source}' exceeds the decoded memory limit"
        )));
    }
    for frame in &frames {
        if frame.pixels.len() != frame_bytes {
            return Err(MediaError::Backend(format!(
                "image '{source}' produced a frame with unexpected size"
            )));
        }
    }
    Ok((width, height, frames, animated))
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::io::Write;

    use image::{ImageFormat, RgbaImage};

    use super::*;

    fn encode_static(image: &RgbaImage, format: ImageFormat) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image.clone())
            .write_to(&mut cursor, format)
            .unwrap();
        cursor.into_inner()
    }

    fn solid_png(width: u32, height: u32, pixel: [u8; 4]) -> Vec<u8> {
        let image = RgbaImage::from_pixel(width, height, image::Rgba(pixel));
        encode_static(&image, ImageFormat::Png)
    }

    fn encode_gif(frames: &[([u8; 3], u16)], width: u16, height: u16) -> Vec<u8> {
        let mut palette = Vec::new();
        for (color, _) in frames {
            palette.extend_from_slice(color);
        }
        let mut out = Vec::new();
        {
            let mut encoder = gif::Encoder::new(&mut out, width, height, &palette).unwrap();
            encoder.set_repeat(gif::Repeat::Infinite).unwrap();
            for (index, (_, delay_cs)) in frames.iter().enumerate() {
                let mut frame = gif::Frame::default();
                frame.width = width;
                frame.height = height;
                frame.buffer = Cow::Owned(vec![index as u8; width as usize * height as usize]);
                frame.delay = *delay_cs;
                frame.dispose = gif::DisposalMethod::Keep;
                encoder.write_frame(&frame).unwrap();
            }
            encoder.into_inner().unwrap().flush().unwrap();
        }
        out
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in data {
            crc ^= byte as u32;
            for _ in 0..8 {
                if crc & 1 != 0 {
                    crc = (crc >> 1) ^ 0xEDB8_8320;
                } else {
                    crc >>= 1;
                }
            }
        }
        !crc
    }

    fn adler32(data: &[u8]) -> u32 {
        let mut a = 1u32;
        let mut b = 0u32;
        for &byte in data {
            a = (a + byte as u32) % 65521;
            b = (b + a) % 65521;
        }
        (b << 16) | a
    }

    fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut crc_data = Vec::new();
        crc_data.extend_from_slice(kind);
        crc_data.extend_from_slice(data);
        out.extend_from_slice(&crc32(&crc_data).to_be_bytes());
        out
    }

    fn zlib_store(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x78, 0x01, 0x01];
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(&(!(data.len() as u16)).to_le_bytes());
        out.extend_from_slice(data);
        out.extend_from_slice(&adler32(data).to_be_bytes());
        out
    }

    fn rgba_scanlines(width: u16, height: u16, pixel: [u8; 4]) -> Vec<u8> {
        let mut raw = Vec::new();
        for _ in 0..height {
            raw.push(0);
            for _ in 0..width {
                raw.extend_from_slice(&pixel);
            }
        }
        raw
    }

    fn fctl(seq: u32, width: u32, height: u32, delay_num: u16, delay_den: u16) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(&seq.to_be_bytes());
        data.extend_from_slice(&width.to_be_bytes());
        data.extend_from_slice(&height.to_be_bytes());
        data.extend_from_slice(&0u32.to_be_bytes());
        data.extend_from_slice(&0u32.to_be_bytes());
        data.extend_from_slice(&delay_num.to_be_bytes());
        data.extend_from_slice(&delay_den.to_be_bytes());
        data.push(0);
        data.push(0);
        data
    }

    fn encode_apng(frames: &[([u8; 4], u16, u16)]) -> Vec<u8> {
        let width = 2u32;
        let height = 2u32;
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        out.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
        let mut actl = Vec::new();
        actl.extend_from_slice(&(frames.len() as u32).to_be_bytes());
        actl.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&png_chunk(b"acTL", &actl));
        let mut seq = 0u32;
        for (index, (pixel, delay_num, delay_den)) in frames.iter().enumerate() {
            out.extend_from_slice(&png_chunk(
                b"fcTL",
                &fctl(seq, width, height, *delay_num, *delay_den),
            ));
            seq += 1;
            let compressed = zlib_store(&rgba_scanlines(2, 2, *pixel));
            if index == 0 {
                out.extend_from_slice(&png_chunk(b"IDAT", &compressed));
            } else {
                let mut fdat = Vec::new();
                fdat.extend_from_slice(&seq.to_be_bytes());
                seq += 1;
                fdat.extend_from_slice(&compressed);
                out.extend_from_slice(&png_chunk(b"fdAT", &fdat));
            }
        }
        out.extend_from_slice(&png_chunk(b"IEND", &[]));
        out
    }

    #[test]
    fn apng_animation_decodes_all_frames_and_delays() {
        let apng = encode_apng(&[
            ([255, 0, 0, 255], 1, 10),
            ([0, 0, 255, 255], 2, 10),
        ]);
        assert_eq!(sniff_image_format(&apng), Some(ImageFormatKind::Png));
        let mut backend = AnimatedImageBackend::new();
        let info = backend.load_bytes("mem://anim.png", &apng).unwrap();
        assert_eq!((info.width, info.height), (2, 2));
        assert_eq!(info.duration_ms, Some(300));
        assert!(backend.is_animated());
        assert_eq!(backend.frame_count(), 2);
        assert_eq!(backend.frame_delays_ms(), vec![100, 200]);
        assert_eq!(backend.frame_at(0).unwrap().rgba(0, 0), Some([255, 0, 0, 255]));
        assert_eq!(backend.frame_at(100).unwrap().rgba(0, 0), Some([0, 0, 255, 255]));
        assert_eq!(backend.frame_at(250).unwrap().rgba(1, 1), Some([0, 0, 255, 255]));
    }

    #[test]
    fn sniff_formats() {
        assert_eq!(sniff_image_format(&solid_png(2, 2, [1, 2, 3, 4])), Some(ImageFormatKind::Png));
        let gif = encode_gif(&[([255, 0, 0], 10)], 2, 2);
        assert_eq!(sniff_image_format(&gif), Some(ImageFormatKind::Gif));
        assert_eq!(sniff_image_format(b"not an image"), None);
        assert!(!is_supported_image_bytes(b""));
    }

    #[test]
    fn static_png_is_durationless_and_exact() {
        let bytes = solid_png(3, 2, [10, 20, 30, 255]);
        let mut backend = AnimatedImageBackend::new();
        assert_eq!(backend.frame_at(0), Err(MediaError::NotLoaded));
        assert_eq!(backend.play(), Err(MediaError::NotLoaded));
        let info = backend.load_bytes("mem://png", &bytes).unwrap();
        assert_eq!(info.width, 3);
        assert_eq!(info.height, 2);
        assert_eq!(info.duration_ms, None);
        assert!(info.has_video);
        assert!(!info.has_audio);
        assert_eq!(backend.video_info(), (3, 2));
        assert_eq!(backend.frame_count(), 1);
        assert!(!backend.is_animated());

        let frame = backend.frame_at(0).unwrap();
        assert_eq!(frame.width, 3);
        assert_eq!(frame.height, 2);
        assert_eq!(frame.len_bytes(), 3 * 2 * 4);
        assert_eq!(frame.rgba(0, 0), Some([10, 20, 30, 255]));
        assert_eq!(frame.rgba(2, 1), Some([10, 20, 30, 255]));
        assert_eq!(frame.pts_ms, 0);

        let later = backend.frame_at(5000).unwrap();
        assert_eq!(frame.pixels, later.pixels);
        assert_eq!(later.pts_ms, 0);
        assert_ne!(frame.sequence, later.sequence);

        // Transport works for duration-less sources.
        backend.play().unwrap();
        backend.tick(250);
        assert_eq!(backend.snapshot().position_ms, 250);
        assert_eq!(backend.snapshot().state, kani_shell::media::PlaybackState::Playing);
    }

    #[test]
    fn jpeg_bmp_and_webp_decode_to_rgba8() {
        let rgb = RgbaImage::from_pixel(4, 3, image::Rgba([200, 50, 25, 255]));
        for (format, name) in [
            (ImageFormat::Jpeg, "jpeg"),
            (ImageFormat::Bmp, "bmp"),
            (ImageFormat::WebP, "webp"),
        ] {
            let bytes = encode_static(&rgb, format);
            let mut backend = AnimatedImageBackend::new();
            let info = backend.load_bytes(name, &bytes).unwrap();
            assert_eq!((info.width, info.height), (4, 3), "{name}");
            assert_eq!(info.duration_ms, None, "{name}");
            let frame = backend.frame_at(0).unwrap();
            assert_eq!(frame.len_bytes(), 4 * 3 * 4, "{name}");
            let [r, g, b, a] = frame.rgba(1, 1).unwrap();
            assert_eq!(a, 255, "{name}");
            assert!(r > 150 && g < 120 && b < 100, "{name}: {r},{g},{b}");
        }
    }

    #[test]
    fn gif_animation_loops_and_reports_pts() {
        let gif = encode_gif(
            &[([255, 0, 0], 10), ([0, 255, 0], 20), ([0, 0, 255], 30)],
            2,
            2,
        );
        let mut backend = AnimatedImageBackend::new();
        let info = backend.load_bytes("mem://anim.gif", &gif).unwrap();
        assert_eq!((info.width, info.height), (2, 2));
        assert_eq!(info.duration_ms, Some(600));
        assert!(backend.is_animated());
        assert_eq!(backend.frame_count(), 3);
        assert_eq!(backend.frame_delays_ms(), vec![100, 200, 300]);

        let f0 = backend.frame_at(0).unwrap();
        assert_eq!(f0.rgba(0, 0), Some([255, 0, 0, 255]));
        assert_eq!(f0.pts_ms, 0);
        let f1 = backend.frame_at(100).unwrap();
        assert_eq!(f1.rgba(0, 0), Some([0, 255, 0, 255]));
        assert_eq!(f1.pts_ms, 100);
        let f2 = backend.frame_at(350).unwrap();
        assert_eq!(f2.rgba(0, 0), Some([0, 0, 255, 255]));
        assert_eq!(f2.pts_ms, 300);
        // Deterministic at the same position.
        assert_eq!(backend.frame_at(100).unwrap().pixels, f1.pixels);

        // Without looping, positions past the end clamp to the last frame.
        let end = backend.frame_at(5000).unwrap();
        assert_eq!(end.rgba(0, 0), Some([0, 0, 255, 255]));
        assert_eq!(end.pts_ms, 300);

        // With looping, positions wrap modulo the total duration.
        backend.set_looping(true);
        let wrapped = backend.frame_at(700).unwrap();
        assert_eq!(wrapped.rgba(0, 0), Some([0, 255, 0, 255]));
        assert_eq!(wrapped.pts_ms, 100);
        let wrapped_again = backend.frame_at(1200).unwrap();
        assert_eq!(wrapped_again.rgba(0, 0), Some([255, 0, 0, 255]));
        assert_eq!(wrapped_again.pts_ms, 0);

        backend.play().unwrap();
        backend.tick(750);
        assert_eq!(backend.snapshot().position_ms, 150);
        assert_eq!(backend.snapshot().state, kani_shell::media::PlaybackState::Playing);
    }

    #[test]
    fn gif_with_zero_delay_uses_fallback() {
        let gif = encode_gif(&[([255, 0, 0], 0), ([0, 255, 0], 0)], 1, 1);
        let mut backend = AnimatedImageBackend::new();
        let info = backend.load_bytes("mem://zero.gif", &gif).unwrap();
        assert_eq!(info.duration_ms, Some(200));
        assert_eq!(backend.frame_delays_ms(), vec![100, 100]);
        assert_eq!(backend.frame_at(50).unwrap().rgba(0, 0), Some([255, 0, 0, 255]));
        assert_eq!(backend.frame_at(100).unwrap().rgba(0, 0), Some([0, 255, 0, 255]));
    }

    #[test]
    fn errors_for_missing_invalid_and_empty_sources() {
        let mut backend = AnimatedImageBackend::new();
        assert_eq!(backend.load_bytes("", &[]), Err(MediaError::Backend("empty source".into())));
        assert!(matches!(
            backend.load_bytes("mem://junk", b"not an image"),
            Err(MediaError::Unsupported(_))
        ));
        let truncated = solid_png(2, 2, [0, 0, 0, 255])[..10].to_vec();
        assert!(matches!(
            backend.load_bytes("mem://broken.png", &truncated),
            Err(MediaError::Backend(_))
        ));
        assert!(matches!(
            backend.load("/definitely/missing/kani-media.png"),
            Err(MediaError::Backend(_))
        ));
        // Failed loads leave the backend unloaded.
        assert_eq!(backend.snapshot().source, None);
        assert_eq!(backend.frame_at(0), Err(MediaError::NotLoaded));
    }

    #[test]
    fn load_from_file_accepts_file_uri() {
        let dir = std::env::temp_dir().join(format!(
            "kani-media-image-file-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pixel.png");
        std::fs::write(&path, solid_png(2, 2, [7, 8, 9, 255])).unwrap();
        let uri = format!("file://{}", path.display());
        let mut backend = AnimatedImageBackend::new();
        let info = backend.load(&uri).unwrap();
        assert_eq!(info.source, uri);
        assert_eq!(backend.frame_at(0).unwrap().rgba(0, 0), Some([7, 8, 9, 255]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
