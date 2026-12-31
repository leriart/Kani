// SPDX-License-Identifier: AGPL-3.0-only
//! Canvas 2D context state machine, display-list recorder and bridge API.

use std::sync::Arc;

use tiny_skia::Transform;

use crate::color::Color;
use crate::command::{
    CanvasCall, CanvasOutcome, DisplayCommand, FillSnapshot, StrokeSnapshot, TextSnapshot,
};
use crate::error::{CanvasDiagnostic, CanvasError, CanvasLimits, DiagnosticKind};
use crate::image::{CanvasImage, CanvasImageData};
use crate::stats::CanvasStats;
use crate::text::{metrics_from_layout, FontStore};
use crate::types::{
    CanvasFont, CanvasGradient, CanvasGradientStop, CanvasPattern, CanvasStyle,
    CanvasTextMetrics, CompositeOperation, FillRule, GradientId, GradientKind, LineCap, LineJoin,
    PaintSource, PatternId, Repetition, ShadowStyle, TextAlign, TextBaseline, TextDirection,
};

#[derive(Clone, Debug, PartialEq)]
enum StyleValue {
    Color(Color),
    Gradient(GradientId),
    Pattern(PatternId),
}

#[derive(Clone, Debug, PartialEq)]
struct CanvasState {
    transform: Transform,
    global_alpha: f32,
    composite: CompositeOperation,
    line_width: f32,
    line_cap: LineCap,
    line_join: LineJoin,
    miter_limit: f32,
    dash: Vec<f32>,
    dash_offset: f32,
    fill_style: StyleValue,
    stroke_style: StyleValue,
    shadow_blur: f32,
    shadow_color: Color,
    shadow_offset_x: f32,
    shadow_offset_y: f32,
    font: CanvasFont,
    text_align: TextAlign,
    text_baseline: TextBaseline,
    direction: TextDirection,
    image_smoothing: bool,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            transform: Transform::identity(),
            global_alpha: 1.0,
            composite: CompositeOperation::SourceOver,
            line_width: 1.0,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            miter_limit: 10.0,
            dash: Vec::new(),
            dash_offset: 0.0,
            fill_style: StyleValue::Color(Color::BLACK),
            stroke_style: StyleValue::Color(Color::BLACK),
            shadow_blur: 0.0,
            shadow_color: Color::TRANSPARENT,
            shadow_offset_x: 0.0,
            shadow_offset_y: 0.0,
            font: CanvasFont::default(),
            text_align: TextAlign::Start,
            text_baseline: TextBaseline::Alphabetic,
            direction: TextDirection::Inherit,
            image_smoothing: true,
        }
    }
}

impl CanvasState {
    fn shadow(&self) -> ShadowStyle {
        ShadowStyle {
            blur: self.shadow_blur,
            color: self.shadow_color,
            offset_x: self.shadow_offset_x,
            offset_y: self.shadow_offset_y,
        }
    }
}

/// Canvas 2D recording context and cached raster surface.
///
/// The context records a display list of state/path/draw commands and
/// rasterizes them on demand into a tightly packed RGBA8 [`CanvasImage`].
/// Rasterization is cached until a mutating call dirties the frame.
pub struct Canvas {
    width: u32,
    height: u32,
    limits: CanvasLimits,
    state: CanvasState,
    state_stack: Vec<CanvasState>,
    display: Vec<DisplayCommand>,
    gradients: Vec<CanvasGradient>,
    patterns: Vec<CanvasPattern>,
    diagnostics: Vec<CanvasDiagnostic>,
    stats: CanvasStats,
    version: u64,
    cached: Option<CanvasImage>,
    fonts: FontStore,
}

/// Alias matching the command/context terminology used by Qt Canvas and HTML
/// Canvas 2D documentation.
pub type CanvasContext = Canvas;

impl Canvas {
    /// Creates a transparent canvas validated against the default limits.
    pub fn new(width: u32, height: u32) -> Result<Self, CanvasError> {
        Self::new_with_limits(width, height, CanvasLimits::default())
    }

    pub fn new_with_limits(
        width: u32,
        height: u32,
        limits: CanvasLimits,
    ) -> Result<Self, CanvasError> {
        Self::new_with_fonts(width, height, limits, FontStore::new())
    }

    /// Creates a canvas with a caller-supplied font store (for example
    /// [`FontStore::empty`] for deterministic fallback text).
    pub fn new_with_fonts(
        width: u32,
        height: u32,
        limits: CanvasLimits,
        fonts: FontStore,
    ) -> Result<Self, CanvasError> {
        limits.check(width, height)?;
        Ok(Self {
            width,
            height,
            limits,
            state: CanvasState::default(),
            state_stack: Vec::new(),
            display: Vec::new(),
            gradients: Vec::new(),
            patterns: Vec::new(),
            diagnostics: Vec::new(),
            stats: CanvasStats::default(),
            version: 0,
            cached: None,
            fonts,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn limits(&self) -> CanvasLimits {
        self.limits
    }

    pub fn stats(&self) -> &CanvasStats {
        &self.stats
    }

    pub fn diagnostics(&self) -> &[CanvasDiagnostic] {
        &self.diagnostics
    }

    pub fn clear_diagnostics(&mut self) {
        self.diagnostics.clear();
    }

    pub fn display_list(&self) -> &[DisplayCommand] {
        &self.display
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn is_dirty(&self) -> bool {
        self.cached.is_none()
    }

    pub fn font_store(&self) -> &FontStore {
        &self.fonts
    }

    pub fn register_font_data(&mut self, data: Vec<u8>) -> Option<fontdb::ID> {
        self.fonts.register_font_data(data)
    }

    fn diag(&mut self, kind: DiagnosticKind, message: impl Into<String>) {
        self.diagnostics.push(CanvasDiagnostic::new(kind, message));
    }

    fn push_command(&mut self, command: DisplayCommand) {
        self.display.push(command);
        self.stats.commands_recorded += 1;
        self.version = self.version.wrapping_add(1);
        self.cached = None;
    }

    /// Resizes the canvas, clearing state, display list and cached frame.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), CanvasError> {
        self.limits.check(width, height)?;
        self.width = width;
        self.height = height;
        self.state = CanvasState::default();
        self.state_stack.clear();
        self.display.clear();
        self.version = self.version.wrapping_add(1);
        self.cached = None;
        Ok(())
    }

    fn resolve_style(&mut self, style: &StyleValue) -> PaintSource {
        match style {
            StyleValue::Color(c) => PaintSource::Solid(*c),
            StyleValue::Gradient(id) => match self.gradients.get(id.0 as usize) {
                Some(g) => match g.kind {
                    GradientKind::Linear { .. } => PaintSource::LinearGradient(g.clone()),
                    GradientKind::Radial { .. } => PaintSource::RadialGradient(g.clone()),
                },
                None => {
                    self.diag(
                        DiagnosticKind::Resource,
                        format!("unknown gradient id {}", id.0),
                    );
                    PaintSource::Solid(Color::TRANSPARENT)
                }
            },
            StyleValue::Pattern(id) => match self.patterns.get(id.0 as usize) {
                Some(p) => PaintSource::Pattern(p.clone()),
                None => {
                    self.diag(
                        DiagnosticKind::Resource,
                        format!("unknown pattern id {}", id.0),
                    );
                    PaintSource::Solid(Color::TRANSPARENT)
                }
            },
        }
    }

    fn fill_snapshot(&mut self) -> FillSnapshot {
        let style = self.state.fill_style.clone();
        let paint = self.resolve_style(&style);
        FillSnapshot {
            paint,
            global_alpha: self.state.global_alpha,
            composite: self.state.composite,
            shadow: self.state.shadow(),
        }
    }

    fn stroke_snapshot(&mut self) -> StrokeSnapshot {
        let style = self.state.stroke_style.clone();
        let paint = self.resolve_style(&style);
        StrokeSnapshot {
            paint,
            global_alpha: self.state.global_alpha,
            composite: self.state.composite,
            shadow: self.state.shadow(),
            line_width: self.state.line_width,
            line_cap: self.state.line_cap,
            line_join: self.state.line_join,
            miter_limit: self.state.miter_limit,
            dash: self.state.dash.clone(),
            dash_offset: self.state.dash_offset,
        }
    }

    fn text_snapshot(&self) -> TextSnapshot {
        TextSnapshot {
            font: self.state.font.clone(),
            align: self.state.text_align,
            baseline: self.state.text_baseline,
            direction: self.state.direction,
        }
    }

    fn set_style(&mut self, to_stroke: bool, style: CanvasStyle) {
        let resolved = match style {
            CanvasStyle::Color(c) => Some(StyleValue::Color(c)),
            CanvasStyle::Css(css) => match Color::parse(&css) {
                Ok(c) => Some(StyleValue::Color(c)),
                Err(_) => {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        format!("invalid CSS color {css:?}; style unchanged"),
                    );
                    None
                }
            },
            CanvasStyle::Gradient(id) => {
                if (id.0 as usize) < self.gradients.len() {
                    Some(StyleValue::Gradient(id))
                } else {
                    self.diag(
                        DiagnosticKind::Resource,
                        format!("unknown gradient id {}; style unchanged", id.0),
                    );
                    None
                }
            }
            CanvasStyle::Pattern(id) => {
                if (id.0 as usize) < self.patterns.len() {
                    Some(StyleValue::Pattern(id))
                } else {
                    self.diag(
                        DiagnosticKind::Resource,
                        format!("unknown pattern id {}; style unchanged", id.0),
                    );
                    None
                }
            }
        };
        if let Some(resolved) = resolved {
            if to_stroke {
                self.state.stroke_style = resolved;
            } else {
                self.state.fill_style = resolved;
            }
        }
    }

    /// Applies one bridge call. Malformed non-fatal values are ignored with a
    /// diagnostic; only invalid resource sizes/arguments return `Err`.
    pub fn apply(&mut self, call: CanvasCall) -> Result<CanvasOutcome, CanvasError> {
        match call {
            CanvasCall::Save => {
                self.state_stack.push(self.state.clone());
                self.push_command(DisplayCommand::Save);
            }
            CanvasCall::Restore => {
                if let Some(prev) = self.state_stack.pop() {
                    self.state = prev;
                    self.push_command(DisplayCommand::Restore);
                } else {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "restore() with empty state stack ignored",
                    );
                }
            }
            CanvasCall::Scale { x, y } => {
                if x.is_finite() && y.is_finite() {
                    let m = Transform::from_row(x, 0.0, 0.0, y, 0.0, 0.0);
                    self.state.transform = self.state.transform.pre_concat(m);
                    self.push_command(DisplayCommand::Scale { x, y });
                } else {
                    self.diag(DiagnosticKind::InvalidArgument, "scale() with non-finite value");
                }
            }
            CanvasCall::Rotate { angle } => {
                if angle.is_finite() {
                    let (sin, cos) = angle.sin_cos();
                    let m = Transform::from_row(cos, sin, -sin, cos, 0.0, 0.0);
                    self.state.transform = self.state.transform.pre_concat(m);
                    self.push_command(DisplayCommand::Rotate { angle });
                } else {
                    self.diag(DiagnosticKind::InvalidArgument, "rotate() with non-finite angle");
                }
            }
            CanvasCall::Translate { x, y } => {
                if x.is_finite() && y.is_finite() {
                    let m = Transform::from_translate(x, y);
                    self.state.transform = self.state.transform.pre_concat(m);
                    self.push_command(DisplayCommand::Translate { x, y });
                } else {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "translate() with non-finite value",
                    );
                }
            }
            CanvasCall::Transform { a, b, c, d, e, f } => {
                if all_finite(&[a, b, c, d, e, f]) {
                    let m = Transform::from_row(a, b, c, d, e, f);
                    self.state.transform = self.state.transform.pre_concat(m);
                    self.push_command(DisplayCommand::Transform { a, b, c, d, e, f });
                } else {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "transform() with non-finite value",
                    );
                }
            }
            CanvasCall::SetTransform { a, b, c, d, e, f } => {
                if all_finite(&[a, b, c, d, e, f]) {
                    self.state.transform = Transform::from_row(a, b, c, d, e, f);
                    self.push_command(DisplayCommand::SetTransform { a, b, c, d, e, f });
                } else {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "setTransform() with non-finite value",
                    );
                }
            }
            CanvasCall::ResetTransform => {
                self.state.transform = Transform::identity();
                self.push_command(DisplayCommand::ResetTransform);
            }
            CanvasCall::SetGlobalAlpha { alpha } => {
                if alpha.is_finite() && (0.0..=1.0).contains(&alpha) {
                    self.state.global_alpha = alpha;
                } else {
                    self.diag(
                        DiagnosticKind::Clamped,
                        format!("globalAlpha {alpha:?} outside 0..=1 or non-finite; ignored"),
                    );
                }
            }
            CanvasCall::SetGlobalCompositeOperation { operation } => {
                match operation.parse::<CompositeOperation>() {
                    Ok(op) => self.state.composite = op,
                    Err(msg) => {
                        self.diag(
                            DiagnosticKind::Unsupported,
                            format!("{msg}; clamped to source-over"),
                        );
                        self.state.composite = CompositeOperation::SourceOver;
                    }
                }
            }
            CanvasCall::SetLineWidth { width } => {
                if width.is_finite() && width > 0.0 {
                    self.state.line_width = width;
                } else {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        format!("lineWidth {width:?} must be > 0 and finite; ignored"),
                    );
                }
            }
            CanvasCall::SetLineCap { cap } => self.state.line_cap = cap,
            CanvasCall::SetLineJoin { join } => self.state.line_join = join,
            CanvasCall::SetMiterLimit { limit } => {
                if limit.is_finite() && limit > 0.0 {
                    self.state.miter_limit = limit;
                } else {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        format!("miterLimit {limit:?} must be > 0 and finite; ignored"),
                    );
                }
            }
            CanvasCall::SetLineDash { segments, offset } => {
                if !segments.iter().all(|s| s.is_finite() && *s >= 0.0) || !offset.is_finite() {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "setLineDash() with negative/non-finite value; ignored",
                    );
                } else if segments.is_empty() {
                    self.state.dash.clear();
                    self.state.dash_offset = 0.0;
                } else {
                    let mut dash = segments;
                    if dash.len() % 2 == 1 {
                        let copy = dash.clone();
                        dash.extend_from_slice(&copy);
                    }
                    if dash.iter().sum::<f32>() <= 0.0 {
                        self.diag(
                            DiagnosticKind::Clamped,
                            "setLineDash() with zero total length; cleared dash",
                        );
                        self.state.dash.clear();
                        self.state.dash_offset = 0.0;
                    } else {
                        self.state.dash = dash;
                        self.state.dash_offset = offset;
                    }
                }
            }
            CanvasCall::SetFillStyle { style } => self.set_style(false, style),
            CanvasCall::SetStrokeStyle { style } => self.set_style(true, style),
            CanvasCall::SetShadowBlur { blur } => {
                if blur.is_finite() && blur >= 0.0 {
                    self.state.shadow_blur = blur;
                } else {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        format!("shadowBlur {blur:?} must be >= 0 and finite; ignored"),
                    );
                }
            }
            CanvasCall::SetShadowColor { color } => match Color::parse(&color) {
                Ok(c) => self.state.shadow_color = c,
                Err(_) => self.diag(
                    DiagnosticKind::InvalidArgument,
                    format!("invalid shadowColor {color:?}; ignored"),
                ),
            },
            CanvasCall::SetShadowOffsetX { offset } => {
                if offset.is_finite() {
                    self.state.shadow_offset_x = offset;
                } else {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "shadowOffsetX non-finite; ignored",
                    );
                }
            }
            CanvasCall::SetShadowOffsetY { offset } => {
                if offset.is_finite() {
                    self.state.shadow_offset_y = offset;
                } else {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "shadowOffsetY non-finite; ignored",
                    );
                }
            }
            CanvasCall::SetFont { font } => match CanvasFont::parse(&font) {
                Ok(parsed) => self.state.font = parsed,
                Err(msg) => self.diag(
                    DiagnosticKind::InvalidArgument,
                    format!("invalid font {font:?}: {msg}; ignored"),
                ),
            },
            CanvasCall::SetTextAlign { align } => self.state.text_align = align,
            CanvasCall::SetTextBaseline { baseline } => self.state.text_baseline = baseline,
            CanvasCall::SetDirection { direction } => self.state.direction = direction,
            CanvasCall::SetImageSmoothingEnabled { enabled } => {
                self.state.image_smoothing = enabled
            }
            CanvasCall::BeginPath => self.push_command(DisplayCommand::BeginPath),
            CanvasCall::ClosePath => self.push_command(DisplayCommand::ClosePath),
            CanvasCall::MoveTo { x, y } => {
                if x.is_finite() && y.is_finite() {
                    self.push_command(DisplayCommand::MoveTo { x, y });
                } else {
                    self.diag(DiagnosticKind::InvalidArgument, "moveTo() non-finite; ignored");
                }
            }
            CanvasCall::LineTo { x, y } => {
                if x.is_finite() && y.is_finite() {
                    self.push_command(DisplayCommand::LineTo { x, y });
                } else {
                    self.diag(DiagnosticKind::InvalidArgument, "lineTo() non-finite; ignored");
                }
            }
            CanvasCall::QuadraticCurveTo { cpx, cpy, x, y } => {
                if all_finite(&[cpx, cpy, x, y]) {
                    self.push_command(DisplayCommand::QuadraticCurveTo { cpx, cpy, x, y });
                } else {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "quadraticCurveTo() non-finite; ignored",
                    );
                }
            }
            CanvasCall::BezierCurveTo {
                cp1x,
                cp1y,
                cp2x,
                cp2y,
                x,
                y,
            } => {
                if all_finite(&[cp1x, cp1y, cp2x, cp2y, x, y]) {
                    self.push_command(DisplayCommand::BezierCurveTo {
                        cp1x,
                        cp1y,
                        cp2x,
                        cp2y,
                        x,
                        y,
                    });
                } else {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "bezierCurveTo() non-finite; ignored",
                    );
                }
            }
            CanvasCall::Arc {
                x,
                y,
                radius,
                start_angle,
                end_angle,
                anticlockwise,
            } => {
                if all_finite(&[x, y, radius, start_angle, end_angle]) && radius >= 0.0 {
                    self.push_command(DisplayCommand::Arc {
                        x,
                        y,
                        radius,
                        start_angle,
                        end_angle,
                        anticlockwise,
                    });
                } else {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "arc() invalid radius or non-finite argument; ignored",
                    );
                }
            }
            CanvasCall::ArcTo {
                x1,
                y1,
                x2,
                y2,
                radius,
            } => {
                if all_finite(&[x1, y1, x2, y2, radius]) && radius >= 0.0 {
                    self.push_command(DisplayCommand::ArcTo {
                        x1,
                        y1,
                        x2,
                        y2,
                        radius,
                    });
                } else {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "arcTo() invalid radius or non-finite argument; ignored",
                    );
                }
            }
            CanvasCall::Ellipse {
                x,
                y,
                radius_x,
                radius_y,
                rotation,
                start_angle,
                end_angle,
                anticlockwise,
            } => {
                if all_finite(&[
                    x,
                    y,
                    radius_x,
                    radius_y,
                    rotation,
                    start_angle,
                    end_angle,
                ]) && radius_x >= 0.0
                    && radius_y >= 0.0
                {
                    self.push_command(DisplayCommand::Ellipse {
                        x,
                        y,
                        radius_x,
                        radius_y,
                        rotation,
                        start_angle,
                        end_angle,
                        anticlockwise,
                    });
                } else {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "ellipse() invalid radii or non-finite argument; ignored",
                    );
                }
            }
            CanvasCall::Rect { x, y, width, height } => {
                if all_finite(&[x, y, width, height]) {
                    self.push_command(DisplayCommand::Rect { x, y, width, height });
                } else {
                    self.diag(DiagnosticKind::InvalidArgument, "rect() non-finite; ignored");
                }
            }
            CanvasCall::RoundRect {
                x,
                y,
                width,
                height,
                radii,
            } => {
                if all_finite(&[x, y, width, height])
                    && !radii.is_empty()
                    && radii.len() <= 4
                    && radii.iter().all(|r| r.is_finite() && *r >= 0.0)
                {
                    self.push_command(DisplayCommand::RoundRect {
                        x,
                        y,
                        width,
                        height,
                        radii,
                    });
                } else {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "roundRect() invalid radii or non-finite argument; ignored",
                    );
                }
            }
            CanvasCall::Fill { rule } => {
                let snapshot = self.fill_snapshot();
                self.push_command(DisplayCommand::Fill { rule, snapshot });
            }
            CanvasCall::Stroke => {
                let snapshot = self.stroke_snapshot();
                self.push_command(DisplayCommand::Stroke { snapshot });
            }
            CanvasCall::Clip { rule } => {
                self.push_command(DisplayCommand::Clip { rule });
            }
            CanvasCall::FillRect { x, y, width, height } => {
                if !all_finite(&[x, y, width, height]) {
                    self.diag(DiagnosticKind::InvalidArgument, "fillRect() non-finite; ignored");
                } else if width != 0.0 && height != 0.0 {
                    let snapshot = self.fill_snapshot();
                    self.push_command(DisplayCommand::FillRect {
                        x,
                        y,
                        width,
                        height,
                        snapshot,
                    });
                }
            }
            CanvasCall::StrokeRect { x, y, width, height } => {
                if !all_finite(&[x, y, width, height]) {
                    self.diag(DiagnosticKind::InvalidArgument, "strokeRect() non-finite; ignored");
                } else if width != 0.0 && height != 0.0 {
                    let snapshot = self.stroke_snapshot();
                    self.push_command(DisplayCommand::StrokeRect {
                        x,
                        y,
                        width,
                        height,
                        snapshot,
                    });
                }
            }
            CanvasCall::ClearRect { x, y, width, height } => {
                if !all_finite(&[x, y, width, height]) {
                    self.diag(DiagnosticKind::InvalidArgument, "clearRect() non-finite; ignored");
                } else if width != 0.0 && height != 0.0 {
                    self.push_command(DisplayCommand::ClearRect {
                        x,
                        y,
                        width,
                        height,
                    });
                }
            }
            CanvasCall::FillText {
                text,
                x,
                y,
                max_width,
            } => {
                if !x.is_finite() || !y.is_finite() {
                    self.diag(DiagnosticKind::InvalidArgument, "fillText() non-finite; ignored");
                } else if !text.is_empty() {
                    let max_width = self.validate_max_width(max_width);
                    let snapshot = self.fill_snapshot();
                    let text_style = self.text_snapshot();
                    self.push_command(DisplayCommand::FillText {
                        text,
                        x,
                        y,
                        max_width,
                        snapshot,
                        text_style,
                    });
                }
            }
            CanvasCall::StrokeText {
                text,
                x,
                y,
                max_width,
            } => {
                if !x.is_finite() || !y.is_finite() {
                    self.diag(DiagnosticKind::InvalidArgument, "strokeText() non-finite; ignored");
                } else if !text.is_empty() {
                    let max_width = self.validate_max_width(max_width);
                    let snapshot = self.stroke_snapshot();
                    let text_style = self.text_snapshot();
                    self.push_command(DisplayCommand::StrokeText {
                        text,
                        x,
                        y,
                        max_width,
                        snapshot,
                        text_style,
                    });
                }
            }
            CanvasCall::MeasureText { text } => {
                let font = self.state.font.clone();
                let layout = self.fonts.layout(&font, &text);
                return Ok(CanvasOutcome::TextMetrics(metrics_from_layout(
                    &layout, font.size,
                )));
            }
            CanvasCall::DrawImage {
                image,
                source,
                dest,
            } => {
                if self.validate_image_args(&source, &dest) {
                    self.push_command(DisplayCommand::DrawImage {
                        image,
                        source,
                        dest,
                        smoothing: self.state.image_smoothing,
                        global_alpha: self.state.global_alpha,
                        composite: self.state.composite,
                    });
                }
            }
            CanvasCall::DrawImageBytes {
                bytes,
                source,
                dest,
            } => {
                if !self.validate_image_args(&source, &dest) {
                    return Ok(CanvasOutcome::None);
                }
                match CanvasImage::from_bytes(&bytes) {
                    Ok(image) => {
                        let image = Arc::new(image);
                        self.push_command(DisplayCommand::DrawImage {
                            image,
                            source,
                            dest,
                            smoothing: self.state.image_smoothing,
                            global_alpha: self.state.global_alpha,
                            composite: self.state.composite,
                        });
                    }
                    Err(err) => {
                        self.diag(
                            DiagnosticKind::InvalidArgument,
                            format!("drawImage() decode failed: {err}"),
                        );
                        return Err(err);
                    }
                }
            }
            CanvasCall::GetImageData {
                x,
                y,
                width,
                height,
            } => {
                return self.get_image_data_outcome(x, y, width, height);
            }
            CanvasCall::PutImageData {
                image,
                dx,
                dy,
                dirty,
            } => {
                let expected = (image.width as usize)
                    .checked_mul(image.height as usize)
                    .and_then(|v| v.checked_mul(4));
                if expected != Some(image.data.len()) {
                    let msg = "putImageData image data length mismatch".to_string();
                    self.diag(DiagnosticKind::InvalidArgument, msg.clone());
                    return Err(CanvasError::InvalidImageData(msg));
                }
                self.push_command(DisplayCommand::PutImageData { image, dx, dy, dirty });
            }
            CanvasCall::CreateImageData { width, height } => {
                let data = CanvasImageData::new_with_limits(width, height, self.limits)?;
                return Ok(CanvasOutcome::ImageData(data));
            }
            CanvasCall::CreateLinearGradient { x0, y0, x1, y1 } => {
                if !all_finite(&[x0, y0, x1, y1]) {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "createLinearGradient() non-finite; ignored",
                    );
                    return Err(CanvasError::InvalidArgument(
                        "createLinearGradient requires finite coordinates".into(),
                    ));
                }
                let id = GradientId(self.gradients.len() as u32);
                self.gradients.push(CanvasGradient {
                    kind: GradientKind::Linear { x0, y0, x1, y1 },
                    stops: Vec::new(),
                });
                self.stats.commands_recorded += 1;
                return Ok(CanvasOutcome::Gradient(id));
            }
            CanvasCall::CreateRadialGradient {
                x0,
                y0,
                r0,
                x1,
                y1,
                r1,
            } => {
                if !all_finite(&[x0, y0, r0, x1, y1, r1]) || r0 < 0.0 || r1 < 0.0 {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "createRadialGradient() invalid radii or non-finite; ignored",
                    );
                    return Err(CanvasError::InvalidArgument(
                        "createRadialGradient requires finite coordinates and non-negative radii"
                            .into(),
                    ));
                }
                let id = GradientId(self.gradients.len() as u32);
                self.gradients.push(CanvasGradient {
                    kind: GradientKind::Radial {
                        x0,
                        y0,
                        r0,
                        x1,
                        y1,
                        r1,
                    },
                    stops: Vec::new(),
                });
                self.stats.commands_recorded += 1;
                return Ok(CanvasOutcome::Gradient(id));
            }
            CanvasCall::AddColorStop {
                gradient,
                offset,
                color,
            } => {
                if !offset.is_finite() {
                    self.diag(
                        DiagnosticKind::InvalidArgument,
                        "addColorStop() non-finite offset; ignored",
                    );
                    return Ok(CanvasOutcome::None);
                }
                let parsed = match Color::parse(&color) {
                    Ok(c) => c,
                    Err(_) => {
                        self.diag(
                            DiagnosticKind::InvalidArgument,
                            format!("addColorStop() invalid color {color:?}; ignored"),
                        );
                        return Ok(CanvasOutcome::None);
                    }
                };
                let offset = if (0.0..=1.0).contains(&offset) {
                    offset
                } else {
                    self.diag(
                        DiagnosticKind::Clamped,
                        format!("addColorStop() offset {offset} clamped to 0..=1"),
                    );
                    offset.clamp(0.0, 1.0)
                };
                match self.gradients.get_mut(gradient.0 as usize) {
                    Some(g) => {
                        g.stops.push(CanvasGradientStop {
                            offset,
                            color: parsed,
                        });
                        self.stats.commands_recorded += 1;
                    }
                    None => self.diag(
                        DiagnosticKind::Resource,
                        format!("addColorStop() unknown gradient id {}", gradient.0),
                    ),
                }
            }
            CanvasCall::CreatePattern { image, repetition } => {
                let id = PatternId(self.patterns.len() as u32);
                self.patterns.push(CanvasPattern { image, repetition });
                self.stats.commands_recorded += 1;
                return Ok(CanvasOutcome::Pattern(id));
            }
            CanvasCall::Reset => {
                self.state = CanvasState::default();
                self.state_stack.clear();
                self.display.clear();
                self.version = self.version.wrapping_add(1);
                self.cached = None;
            }
        }
        Ok(CanvasOutcome::None)
    }

    fn validate_max_width(&mut self, max_width: Option<f32>) -> Option<f32> {
        match max_width {
            None => None,
            Some(m) if m.is_finite() && m > 0.0 => Some(m),
            Some(m) => {
                self.diag(
                    DiagnosticKind::InvalidArgument,
                    format!("fillText() invalid maxWidth {m:?}; ignored"),
                );
                None
            }
        }
    }

    fn validate_image_args(&mut self, source: &Option<[f32; 4]>, dest: &[f32; 4]) -> bool {
        if !all_finite(dest) {
            self.diag(DiagnosticKind::InvalidArgument, "drawImage() non-finite dest; ignored");
            return false;
        }
        if let Some(src) = source {
            if !all_finite(src) {
                self.diag(
                    DiagnosticKind::InvalidArgument,
                    "drawImage() non-finite source rect; ignored",
                );
                return false;
            }
            if src[2] <= 0.0 || src[3] <= 0.0 {
                return false;
            }
        }
        if dest[2] == 0.0 || dest[3] == 0.0 {
            return false;
        }
        true
    }

    fn get_image_data_outcome(
        &mut self,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    ) -> Result<CanvasOutcome, CanvasError> {
        if width == 0 || height == 0 {
            return Err(CanvasError::InvalidArgument(
                "getImageData width/height must be non-zero".into(),
            ));
        }
        let mut out = CanvasImageData::new_with_limits(width, height, self.limits)?;
        let image = self.rasterize()?;
        for row in 0..height as i64 {
            let sy = y as i64 + row;
            if sy < 0 || sy >= image.height as i64 {
                continue;
            }
            for col in 0..width as i64 {
                let sx = x as i64 + col;
                if sx < 0 || sx >= image.width as i64 {
                    continue;
                }
                let src_idx = ((sy * image.width as i64 + sx) * 4) as usize;
                let dst_idx = ((row * width as i64 + col) * 4) as usize;
                out.data[dst_idx..dst_idx + 4]
                    .copy_from_slice(&image.pixels[src_idx..src_idx + 4]);
            }
        }
        Ok(CanvasOutcome::ImageData(out))
    }

    /// Rasterizes the display list if dirty and returns the canonical image.
    pub fn rasterize(&mut self) -> Result<&CanvasImage, CanvasError> {
        if self.cached.is_none() {
            self.stats.cache_misses += 1;
            let image = crate::raster::rasterize(
                &self.display,
                self.width,
                self.height,
                &mut self.fonts,
                &mut self.stats,
                &mut self.diagnostics,
            )?;
            self.stats.frames_rasterized += 1;
            self.stats.bytes_rasterized += image.pixels.len() as u64;
            self.cached = Some(image);
        } else {
            self.stats.cache_hits += 1;
        }
        Ok(self.cached.as_ref().expect("cached image set above"))
    }

    /// Returns the rasterized RGBA8 image, reusing the cached frame when clean.
    pub fn to_scene_image(&mut self) -> Result<CanvasImage, CanvasError> {
        Ok(self.rasterize()?.clone())
    }

    // -- Convenience context methods mirroring the Canvas 2D API -------------

    pub fn save(&mut self) {
        let _ = self.apply(CanvasCall::Save);
    }
    pub fn restore(&mut self) {
        let _ = self.apply(CanvasCall::Restore);
    }
    pub fn scale(&mut self, x: f32, y: f32) {
        let _ = self.apply(CanvasCall::Scale { x, y });
    }
    pub fn rotate(&mut self, angle: f32) {
        let _ = self.apply(CanvasCall::Rotate { angle });
    }
    pub fn translate(&mut self, x: f32, y: f32) {
        let _ = self.apply(CanvasCall::Translate { x, y });
    }
    pub fn transform(&mut self, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) {
        let _ = self.apply(CanvasCall::Transform { a, b, c, d, e, f });
    }
    pub fn set_transform(&mut self, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) {
        let _ = self.apply(CanvasCall::SetTransform { a, b, c, d, e, f });
    }
    pub fn reset_transform(&mut self) {
        let _ = self.apply(CanvasCall::ResetTransform);
    }
    pub fn set_global_alpha(&mut self, alpha: f32) {
        let _ = self.apply(CanvasCall::SetGlobalAlpha { alpha });
    }
    pub fn set_global_composite_operation(&mut self, operation: &str) {
        let _ = self.apply(CanvasCall::SetGlobalCompositeOperation {
            operation: operation.to_string(),
        });
    }
    pub fn set_line_width(&mut self, width: f32) {
        let _ = self.apply(CanvasCall::SetLineWidth { width });
    }
    pub fn set_line_cap(&mut self, cap: LineCap) {
        let _ = self.apply(CanvasCall::SetLineCap { cap });
    }
    pub fn set_line_join(&mut self, join: LineJoin) {
        let _ = self.apply(CanvasCall::SetLineJoin { join });
    }
    pub fn set_miter_limit(&mut self, limit: f32) {
        let _ = self.apply(CanvasCall::SetMiterLimit { limit });
    }
    pub fn set_line_dash(&mut self, segments: &[f32], offset: f32) {
        let _ = self.apply(CanvasCall::SetLineDash {
            segments: segments.to_vec(),
            offset,
        });
    }
    pub fn set_fill_style(&mut self, style: CanvasStyle) {
        let _ = self.apply(CanvasCall::SetFillStyle { style });
    }
    pub fn set_fill_color(&mut self, color: Color) {
        self.set_fill_style(CanvasStyle::Color(color));
    }
    pub fn set_fill_css(&mut self, css: &str) {
        self.set_fill_style(CanvasStyle::Css(css.to_string()));
    }
    pub fn set_stroke_style(&mut self, style: CanvasStyle) {
        let _ = self.apply(CanvasCall::SetStrokeStyle { style });
    }
    pub fn set_stroke_color(&mut self, color: Color) {
        self.set_stroke_style(CanvasStyle::Color(color));
    }
    pub fn set_stroke_css(&mut self, css: &str) {
        self.set_stroke_style(CanvasStyle::Css(css.to_string()));
    }
    pub fn set_shadow_blur(&mut self, blur: f32) {
        let _ = self.apply(CanvasCall::SetShadowBlur { blur });
    }
    pub fn set_shadow_color(&mut self, color: Color) {
        self.set_shadow_css(&color.to_string());
    }
    pub fn set_shadow_css(&mut self, css: &str) {
        let _ = self.apply(CanvasCall::SetShadowColor {
            color: css.to_string(),
        });
    }
    pub fn set_shadow_offset_x(&mut self, offset: f32) {
        let _ = self.apply(CanvasCall::SetShadowOffsetX { offset });
    }
    pub fn set_shadow_offset_y(&mut self, offset: f32) {
        let _ = self.apply(CanvasCall::SetShadowOffsetY { offset });
    }
    pub fn set_font(&mut self, font: &str) {
        let _ = self.apply(CanvasCall::SetFont {
            font: font.to_string(),
        });
    }
    pub fn set_text_align(&mut self, align: TextAlign) {
        let _ = self.apply(CanvasCall::SetTextAlign { align });
    }
    pub fn set_text_baseline(&mut self, baseline: TextBaseline) {
        let _ = self.apply(CanvasCall::SetTextBaseline { baseline });
    }
    pub fn set_direction(&mut self, direction: TextDirection) {
        let _ = self.apply(CanvasCall::SetDirection { direction });
    }
    pub fn set_image_smoothing_enabled(&mut self, enabled: bool) {
        let _ = self.apply(CanvasCall::SetImageSmoothingEnabled { enabled });
    }
    pub fn begin_path(&mut self) {
        let _ = self.apply(CanvasCall::BeginPath);
    }
    pub fn close_path(&mut self) {
        let _ = self.apply(CanvasCall::ClosePath);
    }
    pub fn move_to(&mut self, x: f32, y: f32) {
        let _ = self.apply(CanvasCall::MoveTo { x, y });
    }
    pub fn line_to(&mut self, x: f32, y: f32) {
        let _ = self.apply(CanvasCall::LineTo { x, y });
    }
    pub fn quadratic_curve_to(&mut self, cpx: f32, cpy: f32, x: f32, y: f32) {
        let _ = self.apply(CanvasCall::QuadraticCurveTo { cpx, cpy, x, y });
    }
    pub fn bezier_curve_to(
        &mut self,
        cp1x: f32,
        cp1y: f32,
        cp2x: f32,
        cp2y: f32,
        x: f32,
        y: f32,
    ) {
        let _ = self.apply(CanvasCall::BezierCurveTo {
            cp1x,
            cp1y,
            cp2x,
            cp2y,
            x,
            y,
        });
    }
    pub fn arc(
        &mut self,
        x: f32,
        y: f32,
        radius: f32,
        start_angle: f32,
        end_angle: f32,
        anticlockwise: bool,
    ) {
        let _ = self.apply(CanvasCall::Arc {
            x,
            y,
            radius,
            start_angle,
            end_angle,
            anticlockwise,
        });
    }
    pub fn arc_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, radius: f32) {
        let _ = self.apply(CanvasCall::ArcTo {
            x1,
            y1,
            x2,
            y2,
            radius,
        });
    }
    #[allow(clippy::too_many_arguments)]
    pub fn ellipse(
        &mut self,
        x: f32,
        y: f32,
        radius_x: f32,
        radius_y: f32,
        rotation: f32,
        start_angle: f32,
        end_angle: f32,
        anticlockwise: bool,
    ) {
        let _ = self.apply(CanvasCall::Ellipse {
            x,
            y,
            radius_x,
            radius_y,
            rotation,
            start_angle,
            end_angle,
            anticlockwise,
        });
    }
    pub fn rect(&mut self, x: f32, y: f32, width: f32, height: f32) {
        let _ = self.apply(CanvasCall::Rect {
            x,
            y,
            width,
            height,
        });
    }
    pub fn round_rect(&mut self, x: f32, y: f32, width: f32, height: f32, radii: &[f32]) {
        let _ = self.apply(CanvasCall::RoundRect {
            x,
            y,
            width,
            height,
            radii: radii.to_vec(),
        });
    }
    pub fn fill(&mut self) {
        let _ = self.apply(CanvasCall::Fill {
            rule: FillRule::NonZero,
        });
    }
    pub fn fill_even_odd(&mut self) {
        let _ = self.apply(CanvasCall::Fill {
            rule: FillRule::EvenOdd,
        });
    }
    pub fn stroke(&mut self) {
        let _ = self.apply(CanvasCall::Stroke);
    }
    pub fn clip(&mut self) {
        let _ = self.apply(CanvasCall::Clip {
            rule: FillRule::NonZero,
        });
    }
    pub fn clip_even_odd(&mut self) {
        let _ = self.apply(CanvasCall::Clip {
            rule: FillRule::EvenOdd,
        });
    }
    pub fn fill_rect(&mut self, x: f32, y: f32, width: f32, height: f32) {
        let _ = self.apply(CanvasCall::FillRect {
            x,
            y,
            width,
            height,
        });
    }
    pub fn stroke_rect(&mut self, x: f32, y: f32, width: f32, height: f32) {
        let _ = self.apply(CanvasCall::StrokeRect {
            x,
            y,
            width,
            height,
        });
    }
    pub fn clear_rect(&mut self, x: f32, y: f32, width: f32, height: f32) {
        let _ = self.apply(CanvasCall::ClearRect {
            x,
            y,
            width,
            height,
        });
    }
    pub fn fill_text(&mut self, text: &str, x: f32, y: f32) {
        let _ = self.apply(CanvasCall::FillText {
            text: text.to_string(),
            x,
            y,
            max_width: None,
        });
    }
    pub fn fill_text_max(&mut self, text: &str, x: f32, y: f32, max_width: f32) {
        let _ = self.apply(CanvasCall::FillText {
            text: text.to_string(),
            x,
            y,
            max_width: Some(max_width),
        });
    }
    pub fn stroke_text(&mut self, text: &str, x: f32, y: f32) {
        let _ = self.apply(CanvasCall::StrokeText {
            text: text.to_string(),
            x,
            y,
            max_width: None,
        });
    }
    pub fn stroke_text_max(&mut self, text: &str, x: f32, y: f32, max_width: f32) {
        let _ = self.apply(CanvasCall::StrokeText {
            text: text.to_string(),
            x,
            y,
            max_width: Some(max_width),
        });
    }
    pub fn measure_text(&mut self, text: &str) -> CanvasTextMetrics {
        match self.apply(CanvasCall::MeasureText {
            text: text.to_string(),
        }) {
            Ok(CanvasOutcome::TextMetrics(m)) => m,
            _ => CanvasTextMetrics::zero(),
        }
    }
    pub fn draw_image(&mut self, image: &CanvasImage, dx: f32, dy: f32) {
        let image = Arc::new(image.clone());
        let dest = [dx, dy, image.width as f32, image.height as f32];
        let _ = self.apply(CanvasCall::DrawImage {
            image,
            source: None,
            dest,
        });
    }
    pub fn draw_image_scaled(
        &mut self,
        image: &CanvasImage,
        dx: f32,
        dy: f32,
        dw: f32,
        dh: f32,
    ) {
        let image = Arc::new(image.clone());
        let _ = self.apply(CanvasCall::DrawImage {
            image,
            source: None,
            dest: [dx, dy, dw, dh],
        });
    }
    #[allow(clippy::too_many_arguments)]
    pub fn draw_image_rect(
        &mut self,
        image: &CanvasImage,
        sx: f32,
        sy: f32,
        sw: f32,
        sh: f32,
        dx: f32,
        dy: f32,
        dw: f32,
        dh: f32,
    ) {
        let image = Arc::new(image.clone());
        let _ = self.apply(CanvasCall::DrawImage {
            image,
            source: Some([sx, sy, sw, sh]),
            dest: [dx, dy, dw, dh],
        });
    }
    pub fn draw_image_bytes(
        &mut self,
        bytes: &[u8],
        dx: f32,
        dy: f32,
    ) -> Result<(), CanvasError> {
        let image = Arc::new(CanvasImage::from_bytes(bytes)?);
        let dest = [dx, dy, image.width as f32, image.height as f32];
        if self.validate_image_args(&None, &dest) {
            self.push_command(DisplayCommand::DrawImage {
                image,
                source: None,
                dest,
                smoothing: self.state.image_smoothing,
                global_alpha: self.state.global_alpha,
                composite: self.state.composite,
            });
        }
        Ok(())
    }
    pub fn get_image_data(
        &mut self,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    ) -> Result<CanvasImageData, CanvasError> {
        match self.apply(CanvasCall::GetImageData {
            x,
            y,
            width,
            height,
        })? {
            CanvasOutcome::ImageData(data) => Ok(data),
            _ => unreachable!(),
        }
    }
    pub fn put_image_data(
        &mut self,
        image: &CanvasImageData,
        dx: i32,
        dy: i32,
        dirty: Option<[i32; 4]>,
    ) -> Result<(), CanvasError> {
        self.apply(CanvasCall::PutImageData {
            image: image.clone(),
            dx,
            dy,
            dirty,
        })?;
        Ok(())
    }
    pub fn create_image_data(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<CanvasImageData, CanvasError> {
        match self.apply(CanvasCall::CreateImageData { width, height })? {
            CanvasOutcome::ImageData(data) => Ok(data),
            _ => unreachable!(),
        }
    }
    pub fn create_linear_gradient(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
    ) -> Result<GradientId, CanvasError> {
        match self.apply(CanvasCall::CreateLinearGradient { x0, y0, x1, y1 })? {
            CanvasOutcome::Gradient(id) => Ok(id),
            _ => unreachable!(),
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn create_radial_gradient(
        &mut self,
        x0: f32,
        y0: f32,
        r0: f32,
        x1: f32,
        y1: f32,
        r1: f32,
    ) -> Result<GradientId, CanvasError> {
        match self.apply(CanvasCall::CreateRadialGradient {
            x0,
            y0,
            r0,
            x1,
            y1,
            r1,
        })? {
            CanvasOutcome::Gradient(id) => Ok(id),
            _ => unreachable!(),
        }
    }
    pub fn add_color_stop(
        &mut self,
        gradient: GradientId,
        offset: f32,
        color: &str,
    ) {
        let _ = self.apply(CanvasCall::AddColorStop {
            gradient,
            offset,
            color: color.to_string(),
        });
    }
    pub fn create_pattern(
        &mut self,
        image: &CanvasImage,
        repetition: Repetition,
    ) -> Result<PatternId, CanvasError> {
        match self.apply(CanvasCall::CreatePattern {
            image: Arc::new(image.clone()),
            repetition,
        })? {
            CanvasOutcome::Pattern(id) => Ok(id),
            _ => unreachable!(),
        }
    }
    pub fn reset(&mut self) {
        let _ = self.apply(CanvasCall::Reset);
    }
}

fn all_finite(values: &[f32]) -> bool {
    values.iter().all(|v| v.is_finite())
}

/// Thin wrapper presenting the bridge-style [`CanvasRecorder::apply`] API.
pub struct CanvasRecorder {
    canvas: Canvas,
}

impl CanvasRecorder {
    pub fn new(width: u32, height: u32) -> Result<Self, CanvasError> {
        Ok(Self {
            canvas: Canvas::new(width, height)?,
        })
    }

    pub fn with_limits(
        width: u32,
        height: u32,
        limits: CanvasLimits,
    ) -> Result<Self, CanvasError> {
        Ok(Self {
            canvas: Canvas::new_with_limits(width, height, limits)?,
        })
    }

    pub fn with_fonts(
        width: u32,
        height: u32,
        limits: CanvasLimits,
        fonts: FontStore,
    ) -> Result<Self, CanvasError> {
        Ok(Self {
            canvas: Canvas::new_with_fonts(width, height, limits, fonts)?,
        })
    }

    pub fn from_canvas(canvas: Canvas) -> Self {
        Self { canvas }
    }

    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    pub fn canvas_mut(&mut self) -> &mut Canvas {
        &mut self.canvas
    }

    /// Applies one embedder/runtime call to the recorded context.
    pub fn apply(&mut self, call: CanvasCall) -> Result<CanvasOutcome, CanvasError> {
        self.canvas.apply(call)
    }

    pub fn rasterize(&mut self) -> Result<&CanvasImage, CanvasError> {
        self.canvas.rasterize()
    }

    pub fn to_scene_image(&mut self) -> Result<CanvasImage, CanvasError> {
        self.canvas.to_scene_image()
    }

    pub fn stats(&self) -> &CanvasStats {
        self.canvas.stats()
    }

    pub fn diagnostics(&self) -> &[CanvasDiagnostic] {
        self.canvas.diagnostics()
    }

    pub fn display_list(&self) -> &[DisplayCommand] {
        self.canvas.display_list()
    }
}
