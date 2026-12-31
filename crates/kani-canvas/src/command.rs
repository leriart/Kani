// SPDX-License-Identifier: AGPL-3.0-only
//! Display-list commands, embedder call contract and outcome values.
//!
//! [`CanvasCall`] is the JSON/RPC-like bridge contract: the QML runtime (or a
//! test harness) translates Canvas 2D calls into these variants and feeds them
//! to [`crate::CanvasRecorder::apply`]. [`DisplayCommand`] is the resolved
//! display list replayed by the rasterizer.

use std::sync::Arc;

use crate::image::{CanvasImage, CanvasImageData};
use crate::types::{
    CanvasFont, CanvasStyle, CanvasTextMetrics, CompositeOperation, FillRule, GradientId, LineCap,
    LineJoin, PatternId, Repetition, ShadowStyle, TextAlign, TextBaseline, TextDirection,
};

/// Style snapshot attached to a fill or image/text draw.
#[derive(Clone, Debug, PartialEq)]
pub struct FillSnapshot {
    pub paint: crate::types::PaintSource,
    pub global_alpha: f32,
    pub composite: CompositeOperation,
    pub shadow: ShadowStyle,
}

/// Style snapshot attached to a stroke draw.
#[derive(Clone, Debug, PartialEq)]
pub struct StrokeSnapshot {
    pub paint: crate::types::PaintSource,
    pub global_alpha: f32,
    pub composite: CompositeOperation,
    pub shadow: ShadowStyle,
    pub line_width: f32,
    pub line_cap: LineCap,
    pub line_join: LineJoin,
    pub miter_limit: f32,
    pub dash: Vec<f32>,
    pub dash_offset: f32,
}

/// Snapshot of text style for a text draw call.
#[derive(Clone, Debug, PartialEq)]
pub struct TextSnapshot {
    pub font: CanvasFont,
    pub align: TextAlign,
    pub baseline: TextBaseline,
    pub direction: TextDirection,
}

/// A resolved drawing/state command replayed by the rasterizer.
///
/// Geometry state (transform stack, current path, clip stack) is replayed in
/// order. Draw commands carry fully resolved paints, alpha, composite mode and
/// shadows captured at record time, so later resource mutations (such as
/// `addColorStop`) cannot alter earlier draws.
#[derive(Clone, Debug, PartialEq)]
pub enum DisplayCommand {
    Save,
    Restore,
    Scale {
        x: f32,
        y: f32,
    },
    Rotate {
        angle: f32,
    },
    Translate {
        x: f32,
        y: f32,
    },
    Transform {
        a: f32,
        b: f32,
        c: f32,
        d: f32,
        e: f32,
        f: f32,
    },
    SetTransform {
        a: f32,
        b: f32,
        c: f32,
        d: f32,
        e: f32,
        f: f32,
    },
    ResetTransform,
    Clip {
        rule: FillRule,
    },
    BeginPath,
    ClosePath,
    MoveTo {
        x: f32,
        y: f32,
    },
    LineTo {
        x: f32,
        y: f32,
    },
    QuadraticCurveTo {
        cpx: f32,
        cpy: f32,
        x: f32,
        y: f32,
    },
    BezierCurveTo {
        cp1x: f32,
        cp1y: f32,
        cp2x: f32,
        cp2y: f32,
        x: f32,
        y: f32,
    },
    Arc {
        x: f32,
        y: f32,
        radius: f32,
        start_angle: f32,
        end_angle: f32,
        anticlockwise: bool,
    },
    ArcTo {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        radius: f32,
    },
    Ellipse {
        x: f32,
        y: f32,
        radius_x: f32,
        radius_y: f32,
        rotation: f32,
        start_angle: f32,
        end_angle: f32,
        anticlockwise: bool,
    },
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    RoundRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radii: Vec<f32>,
    },
    Fill {
        rule: FillRule,
        snapshot: FillSnapshot,
    },
    Stroke {
        snapshot: StrokeSnapshot,
    },
    FillRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        snapshot: FillSnapshot,
    },
    StrokeRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        snapshot: StrokeSnapshot,
    },
    ClearRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    FillText {
        text: String,
        x: f32,
        y: f32,
        max_width: Option<f32>,
        snapshot: FillSnapshot,
        text_style: TextSnapshot,
    },
    StrokeText {
        text: String,
        x: f32,
        y: f32,
        max_width: Option<f32>,
        snapshot: StrokeSnapshot,
        text_style: TextSnapshot,
    },
    DrawImage {
        image: Arc<CanvasImage>,
        source: Option<[f32; 4]>,
        dest: [f32; 4],
        smoothing: bool,
        global_alpha: f32,
        composite: CompositeOperation,
    },
    PutImageData {
        image: CanvasImageData,
        dx: i32,
        dy: i32,
        dirty: Option<[i32; 4]>,
    },
}

/// Embedder-facing command call accepted by
/// [`crate::CanvasRecorder::apply`].
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasCall {
    Save,
    Restore,
    Scale {
        x: f32,
        y: f32,
    },
    Rotate {
        angle: f32,
    },
    Translate {
        x: f32,
        y: f32,
    },
    Transform {
        a: f32,
        b: f32,
        c: f32,
        d: f32,
        e: f32,
        f: f32,
    },
    SetTransform {
        a: f32,
        b: f32,
        c: f32,
        d: f32,
        e: f32,
        f: f32,
    },
    ResetTransform,
    SetGlobalAlpha {
        alpha: f32,
    },
    SetGlobalCompositeOperation {
        operation: String,
    },
    SetLineWidth {
        width: f32,
    },
    SetLineCap {
        cap: LineCap,
    },
    SetLineJoin {
        join: LineJoin,
    },
    SetMiterLimit {
        limit: f32,
    },
    SetLineDash {
        segments: Vec<f32>,
        offset: f32,
    },
    SetFillStyle {
        style: CanvasStyle,
    },
    SetStrokeStyle {
        style: CanvasStyle,
    },
    SetShadowBlur {
        blur: f32,
    },
    SetShadowColor {
        color: String,
    },
    SetShadowOffsetX {
        offset: f32,
    },
    SetShadowOffsetY {
        offset: f32,
    },
    SetFont {
        font: String,
    },
    SetTextAlign {
        align: TextAlign,
    },
    SetTextBaseline {
        baseline: TextBaseline,
    },
    SetDirection {
        direction: TextDirection,
    },
    SetImageSmoothingEnabled {
        enabled: bool,
    },
    BeginPath,
    ClosePath,
    MoveTo {
        x: f32,
        y: f32,
    },
    LineTo {
        x: f32,
        y: f32,
    },
    QuadraticCurveTo {
        cpx: f32,
        cpy: f32,
        x: f32,
        y: f32,
    },
    BezierCurveTo {
        cp1x: f32,
        cp1y: f32,
        cp2x: f32,
        cp2y: f32,
        x: f32,
        y: f32,
    },
    Arc {
        x: f32,
        y: f32,
        radius: f32,
        start_angle: f32,
        end_angle: f32,
        anticlockwise: bool,
    },
    ArcTo {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        radius: f32,
    },
    Ellipse {
        x: f32,
        y: f32,
        radius_x: f32,
        radius_y: f32,
        rotation: f32,
        start_angle: f32,
        end_angle: f32,
        anticlockwise: bool,
    },
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    RoundRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radii: Vec<f32>,
    },
    Fill {
        rule: FillRule,
    },
    Stroke,
    Clip {
        rule: FillRule,
    },
    FillRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    StrokeRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    ClearRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    FillText {
        text: String,
        x: f32,
        y: f32,
        max_width: Option<f32>,
    },
    StrokeText {
        text: String,
        x: f32,
        y: f32,
        max_width: Option<f32>,
    },
    MeasureText {
        text: String,
    },
    DrawImage {
        image: Arc<CanvasImage>,
        source: Option<[f32; 4]>,
        dest: [f32; 4],
    },
    DrawImageBytes {
        bytes: Vec<u8>,
        source: Option<[f32; 4]>,
        dest: [f32; 4],
    },
    GetImageData {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    PutImageData {
        image: CanvasImageData,
        dx: i32,
        dy: i32,
        dirty: Option<[i32; 4]>,
    },
    CreateImageData {
        width: u32,
        height: u32,
    },
    CreateLinearGradient {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
    },
    CreateRadialGradient {
        x0: f32,
        y0: f32,
        r0: f32,
        x1: f32,
        y1: f32,
        r1: f32,
    },
    AddColorStop {
        gradient: GradientId,
        offset: f32,
        color: String,
    },
    CreatePattern {
        image: Arc<CanvasImage>,
        repetition: Repetition,
    },
    Reset,
}

/// Result value returned by [`crate::CanvasRecorder::apply`].
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasOutcome {
    None,
    TextMetrics(CanvasTextMetrics),
    ImageData(CanvasImageData),
    Gradient(GradientId),
    Pattern(PatternId),
}

