// SPDX-License-Identifier: AGPL-3.0-only
//! Tightly packed RGBA8 image types used by the canvas API.

use crate::error::{CanvasError, CanvasLimits};

/// A tightly packed, non-premultiplied sRGB RGBA8 image.
///
/// `pixels.len() == width * height * 4`, row-major, alpha last. This is the
/// same byte layout used by `getImageData().data` and by the scene bridge
/// (`Canvas::to_scene_image()`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanvasImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl CanvasImage {
    /// Creates a transparent black image validated against the default limits.
    pub fn new(width: u32, height: u32) -> Result<Self, CanvasError> {
        Self::new_with_limits(width, height, CanvasLimits::default())
    }

    pub fn new_with_limits(
        width: u32,
        height: u32,
        limits: CanvasLimits,
    ) -> Result<Self, CanvasError> {
        limits.check(width, height)?;
        let len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|p| p.checked_mul(4))
            .ok_or_else(|| CanvasError::InvalidImageData("pixel size overflow".into()))?;
        Ok(Self {
            width,
            height,
            pixels: vec![0; len],
        })
    }

    /// Wraps raw straight RGBA8 pixels after checking dimensions and length.
    pub fn from_rgba8(
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    ) -> Result<Self, CanvasError> {
        Self::from_rgba8_with_limits(width, height, pixels, CanvasLimits::default())
    }

    pub fn from_rgba8_with_limits(
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        limits: CanvasLimits,
    ) -> Result<Self, CanvasError> {
        limits.check(width, height)?;
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|p| p.checked_mul(4))
            .ok_or_else(|| CanvasError::InvalidImageData("pixel size overflow".into()))?;
        if pixels.len() != expected {
            return Err(CanvasError::InvalidImageData(format!(
                "expected {expected} bytes for {width}x{height}, got {}",
                pixels.len()
            )));
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// Decodes PNG/JPEG/WebP/BMP/GIF bytes into straight RGBA8.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CanvasError> {
        let decoded = image::load_from_memory(bytes)
            .map_err(|e| CanvasError::ImageDecode(e.to_string()))?
            .to_rgba8();
        let (width, height) = decoded.dimensions();
        Self::from_rgba8(width, height, decoded.into_raw())
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let idx = ((y * self.width + x) * 4) as usize;
        let p = &self.pixels[idx..idx + 4];
        Some([p[0], p[1], p[2], p[3]])
    }

    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        if x >= self.width || y >= self.height {
            return;
        }
        let idx = ((y * self.width + x) * 4) as usize;
        self.pixels[idx..idx + 4].copy_from_slice(&rgba);
    }

    pub fn as_rgba8(&self) -> &[u8] {
        &self.pixels
    }
}

/// A mutable `ImageData` object as exposed by `createImageData`/`getImageData`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanvasImageData {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl CanvasImageData {
    pub fn new(width: u32, height: u32) -> Result<Self, CanvasError> {
        Self::new_with_limits(width, height, CanvasLimits::default())
    }

    pub fn new_with_limits(
        width: u32,
        height: u32,
        limits: CanvasLimits,
    ) -> Result<Self, CanvasError> {
        limits.check(width, height)?;
        let len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|p| p.checked_mul(4))
            .ok_or_else(|| CanvasError::InvalidImageData("pixel size overflow".into()))?;
        Ok(Self {
            width,
            height,
            data: vec![0; len],
        })
    }

    pub fn from_image(image: &CanvasImage) -> Self {
        Self {
            width: image.width,
            height: image.height,
            data: image.pixels.clone(),
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let idx = ((y * self.width + x) * 4) as usize;
        let p = &self.data[idx..idx + 4];
        Some([p[0], p[1], p[2], p[3]])
    }

    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        if x >= self.width || y >= self.height {
            return;
        }
        let idx = ((y * self.width + x) * 4) as usize;
        self.data[idx..idx + 4].copy_from_slice(&rgba);
    }
}
