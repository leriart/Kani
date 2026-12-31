// SPDX-License-Identifier: AGPL-3.0-only
//! Recorded Canvas 2D context and headless tiny-skia rasterizer for Kani.
//!
//! `kani-canvas` implements the Qt `Canvas`/HTML Canvas 2D command model as a
//! recording display list plus a deterministic software rasterizer. It has no
//! Qt, QML, Wayland, wgpu or display dependency, so tests and headless shells
//! can render, measure text and inspect pixels anywhere.

pub mod canvas;
pub mod color;
pub mod command;
pub mod error;
pub mod image;
pub mod path;
pub mod raster;
pub mod stats;
pub mod text;
pub mod types;

pub use canvas::{Canvas, CanvasContext, CanvasRecorder};
pub use color::{Color, ColorParseError};
pub use command::{
    CanvasCall, CanvasOutcome, DisplayCommand, FillSnapshot, StrokeSnapshot, TextSnapshot,
};
pub use error::{CanvasDiagnostic, CanvasError, CanvasLimits, DiagnosticKind};
pub use image::{CanvasImage, CanvasImageData};
pub use path::{CanvasPath, PathCommand};
pub use stats::CanvasStats;
pub use text::{FontMetrics, FontStore, ShapedGlyph, TextLayout};
pub use types::{
    CanvasFont, CanvasGradient, CanvasGradientStop, CanvasPattern, CanvasStyle, CanvasTextMetrics,
    CompositeOperation, FillRule, GradientId, GradientKind, LineCap, LineJoin, PaintSource,
    PatternId, Repetition, ShadowStyle, TextAlign, TextBaseline, TextDirection,
};
