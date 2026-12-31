// SPDX-License-Identifier: AGPL-3.0-only
//! Errors, limits and diagnostics for the canvas engine.

use std::fmt;

/// Hard upper bounds applied to backing stores and image data.
///
/// Defaults allow up to 8192 px per side and 16 777 216 pixels (64 MiB of
/// RGBA8). Callers can lower or raise them through [`CanvasLimits`], but the
/// engine always enforces finite, checked allocations before rasterizing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanvasLimits {
    pub max_dimension: u32,
    pub max_pixels: u64,
}

impl Default for CanvasLimits {
    fn default() -> Self {
        Self {
            max_dimension: 8192,
            max_pixels: 16 * 1024 * 1024,
        }
    }
}

impl CanvasLimits {
    /// Validates width/height against the configured limits.
    pub fn check(&self, width: u32, height: u32) -> Result<(), CanvasError> {
        let pixels = (width as u64).saturating_mul(height as u64);
        if width == 0
            || height == 0
            || width > self.max_dimension
            || height > self.max_dimension
            || pixels > self.max_pixels
        {
            return Err(CanvasError::TooLarge {
                width,
                height,
                max_dimension: self.max_dimension,
                max_pixels: self.max_pixels,
            });
        }
        Ok(())
    }
}

/// Errors returned by fallible canvas operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CanvasError {
    /// Width or height was zero, negative (when converted) or exceeded a limit.
    TooLarge {
        width: u32,
        height: u32,
        max_dimension: u32,
        max_pixels: u64,
    },
    /// Raw RGBA data did not match `width * height * 4` bytes.
    InvalidImageData(String),
    /// Encoded image bytes could not be decoded.
    ImageDecode(String),
    /// A value required by the API was invalid (for example NaN geometry).
    InvalidArgument(String),
    /// A resource or recursion limit was exceeded.
    ResourceLimit(String),
}

impl fmt::Display for CanvasError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CanvasError::TooLarge {
                width,
                height,
                max_dimension,
                max_pixels,
            } => write!(
                f,
                "canvas {width}x{height} exceeds limits (max_dimension={max_dimension}, max_pixels={max_pixels})"
            ),
            CanvasError::InvalidImageData(msg) => write!(f, "invalid image data: {msg}"),
            CanvasError::ImageDecode(msg) => write!(f, "image decode failed: {msg}"),
            CanvasError::InvalidArgument(msg) => write!(f, "invalid argument: {msg}"),
            CanvasError::ResourceLimit(msg) => write!(f, "resource limit: {msg}"),
        }
    }
}

impl std::error::Error for CanvasError {}

/// Kind of non-fatal diagnostic emitted while recording or rasterizing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticKind {
    /// A feature or composite operation is not supported and was clamped.
    Unsupported,
    /// An argument was malformed or non-finite and the call was ignored.
    InvalidArgument,
    /// A value was outside its valid range and was clamped.
    Clamped,
    /// A resource handle was unknown or exhausted.
    Resource,
}

/// A non-fatal diagnostic. Diagnostics never panic and are kept in recording
/// order on [`crate::Canvas::diagnostics`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanvasDiagnostic {
    pub kind: DiagnosticKind,
    pub message: String,
}

impl CanvasDiagnostic {
    pub fn new(kind: DiagnosticKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for CanvasDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.message)
    }
}
