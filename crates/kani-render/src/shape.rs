// SPDX-License-Identifier: AGPL-3.0-only
//! Vector paths for `QtQuick.Shapes`-style nodes.
//!
//! A [`ShapePath`] is a sequence of path commands in local pixel coordinates
//! with optional fill paint (solid color or gradient) and stroke. The renderer
//! flattens arcs/cubics into polylines, triangulates fills with ear clipping
//! and tessellates strokes into quads/fans on the CPU; the resulting
//! per-vertex colored triangles are uploaded once per frame and drawn by the
//! WGSL shape pipeline.
//!
//! Limits: fills assume simple polygons (holes/self-intersections are not
//! resolved); arcs are axis-aligned (no SVG x-axis rotation) and stroke joins
//! are approximated by segment quads plus round fans for `Round`.

use crate::color::{Color, Gradient};

/// A paint command inside a [`ShapePath`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCommand {
    /// Starts a new subpath at the given point.
    MoveTo([f32; 2]),
    /// Straight segment to the target point.
    LineTo([f32; 2]),
    /// Elliptical arc to the target point using SVG endpoint semantics.
    Arc {
        to: [f32; 2],
        rx: f32,
        ry: f32,
        large_arc: bool,
        sweep: bool,
    },
    /// Cubic Bezier to `to` with two control points.
    CubicTo([f32; 2], [f32; 2], [f32; 2]),
    /// Arc defined by center, radii and angles in degrees (`0` along +X,
    /// positive angles clockwise in screen coordinates).
    AngleArc {
        center: [f32; 2],
        rx: f32,
        ry: f32,
        start_deg: f32,
        sweep_deg: f32,
    },
    /// Closes the current subpath.
    Close,
}

/// Stroke cap style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineCap {
    Flat,
    Square,
    Round,
}

/// Stroke join style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineJoin {
    Miter,
    Bevel,
    Round,
}

/// Fill rule for shape paths (mirrors Canvas/SVG `nonzero`/`evenodd`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

/// Stroke paint of a [`ShapePath`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub color: Color,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f32,
    /// Inline dash pattern storage; `dash[..dash_len]` holds the active even
    /// length pattern. Fixed capacity keeps [`Stroke`] `Copy`.
    pub dash: [f32; 32],
    pub dash_len: usize,
    pub dash_offset: f32,
}

impl Stroke {
    pub fn new(width: f32, color: Color) -> Self {
        Self {
            width: width.max(0.0),
            color,
            cap: LineCap::Flat,
            join: LineJoin::Miter,
            miter_limit: 4.0,
            dash: [0.0; 32],
            dash_len: 0,
            dash_offset: 0.0,
        }
    }

    pub fn cap(mut self, cap: LineCap) -> Self {
        self.cap = cap;
        self
    }

    pub fn join(mut self, join: LineJoin) -> Self {
        self.join = join;
        self
    }

    pub fn miter_limit(mut self, limit: f32) -> Self {
        self.miter_limit = if limit.is_finite() { limit.max(1.0) } else { 4.0 };
        self
    }

    /// Sets a dash pattern in local pixels (identical Canvas 2D semantics:
    /// odd-length patterns repeat; an empty pattern disables dashing).
    pub fn dash(mut self, pattern: &[f32], offset: f32) -> Self {
        let valid = pattern.iter().all(|v| v.is_finite() && *v >= 0.0)
            && pattern.iter().sum::<f32>() > 0.0;
        if valid {
            let mut active: Vec<f32> = pattern.to_vec();
            if active.len() % 2 == 1 {
                let copy = active.clone();
                active.extend_from_slice(&copy);
            }
            let len = active.len().min(32);
            let len = len - (len % 2);
            self.dash = [0.0; 32];
            self.dash[..len].copy_from_slice(&active[..len]);
            self.dash_len = len;
            self.dash_offset = if offset.is_finite() { offset } else { 0.0 };
        }
        self
    }
}

/// One `ShapePath`: a start point, path elements, and fill/stroke paints.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapePath {
    pub start: [f32; 2],
    pub commands: Vec<PathCommand>,
    pub fill: Option<Color>,
    pub fill_gradient: Option<Gradient>,
    pub stroke: Option<Stroke>,
    pub fill_rule: FillRule,
}

impl Default for ShapePath {
    fn default() -> Self {
        Self {
            start: [0.0, 0.0],
            commands: Vec::new(),
            fill: None,
            fill_gradient: None,
            stroke: None,
            fill_rule: FillRule::NonZero,
        }
    }
}

impl ShapePath {
    pub fn new(start: [f32; 2]) -> Self {
        Self {
            start,
            ..Self::default()
        }
    }

    pub fn fill(mut self, color: Color) -> Self {
        self.fill = Some(color);
        self
    }

    pub fn fill_gradient(mut self, gradient: Gradient) -> Self {
        self.fill_gradient = Some(gradient);
        self
    }

    pub fn stroke(mut self, stroke: Stroke) -> Self {
        self.stroke = Some(stroke);
        self
    }

    pub fn fill_rule(mut self, rule: FillRule) -> Self {
        self.fill_rule = rule;
        self
    }

    pub fn line_to(mut self, point: [f32; 2]) -> Self {
        self.commands.push(PathCommand::LineTo(point));
        self
    }

    pub fn move_to(mut self, point: [f32; 2]) -> Self {
        self.commands.push(PathCommand::MoveTo(point));
        self
    }

    pub fn close(mut self) -> Self {
        self.commands.push(PathCommand::Close);
        self
    }
}

/// Flattened subpath: polyline points plus whether the subpath is closed.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatContour {
    pub points: Vec<[f32; 2]>,
    pub closed: bool,
}

/// A tessellated triangle vertex in local shape coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TriVertex {
    pub position: [f32; 2],
    pub color: [f32; 4],
}

/// Flattens a path into polylines, converting arcs/cubics to line segments.
pub fn flatten_path(path: &ShapePath) -> Vec<FlatContour> {
    let mut contours: Vec<FlatContour> = Vec::new();
    let mut current: Option<FlatContour> = None;
    let mut pending_start = path.start;

    let ensure_current = |current: &mut Option<FlatContour>, start: [f32; 2]| {
        current.get_or_insert_with(|| FlatContour {
            points: vec![start],
            closed: false,
        });
    };

    for cmd in &path.commands {
        match *cmd {
            PathCommand::MoveTo(p) => {
                if let Some(c) = current.take() {
                    if c.points.len() > 1 {
                        contours.push(c);
                    }
                }
                pending_start = p;
            }
            PathCommand::LineTo(p) => {
                ensure_current(&mut current, pending_start);
                if let Some(c) = current.as_mut() {
                    push_distinct(&mut c.points, p);
                }
            }
            PathCommand::Arc {
                to,
                rx,
                ry,
                large_arc,
                sweep,
            } => {
                ensure_current(&mut current, pending_start);
                if let Some(c) = current.as_mut() {
                    let from = *c.points.last().unwrap_or(&pending_start);
                    flatten_endpoint_arc(from, to, rx, ry, large_arc, sweep, &mut c.points);
                }
            }
            PathCommand::CubicTo(c1, c2, to) => {
                ensure_current(&mut current, pending_start);
                if let Some(c) = current.as_mut() {
                    let from = *c.points.last().unwrap_or(&pending_start);
                    flatten_cubic(from, c1, c2, to, &mut c.points);
                }
            }
            PathCommand::AngleArc {
                center,
                rx,
                ry,
                start_deg,
                sweep_deg,
            } => {
                let start_pt = angle_arc_point(center, rx, ry, start_deg.to_radians());
                if current.is_none() {
                    current = Some(FlatContour {
                        points: Vec::new(),
                        closed: false,
                    });
                }
                let c = current.as_mut().unwrap();
                if c.points.len() > 1 {
                    push_distinct(&mut c.points, start_pt);
                } else {
                    c.points.push(start_pt);
                }
                flatten_angle_arc(
                    center,
                    rx,
                    ry,
                    start_deg,
                    sweep_deg,
                    &mut c.points,
                );
            }
            PathCommand::Close => {
                ensure_current(&mut current, pending_start);
                if let Some(mut c) = current.take() {
                    if c.points.len() > 1 {
                        let first = c.points[0];
                        let last = *c.points.last().unwrap();
                        if (first[0] - last[0]).abs() > 1e-5 || (first[1] - last[1]).abs() > 1e-5 {
                            c.points.push(first);
                        }
                        c.closed = true;
                        contours.push(c);
                    }
                }
                pending_start = path.start;
            }
        }
    }
    if let Some(c) = current {
        if c.points.len() > 1 {
            contours.push(c);
        }
    }
    contours
}

fn push_distinct(points: &mut Vec<[f32; 2]>, p: [f32; 2]) {
    if let Some(last) = points.last() {
        if (last[0] - p[0]).abs() <= 1e-6 && (last[1] - p[1]).abs() <= 1e-6 {
            return;
        }
    }
    points.push(p);
}

fn angle_arc_point(center: [f32; 2], rx: f32, ry: f32, angle: f32) -> [f32; 2] {
    [
        center[0] + rx * angle.cos(),
        center[1] + ry * angle.sin(),
    ]
}

fn flatten_angle_arc(
    center: [f32; 2],
    rx: f32,
    ry: f32,
    start_deg: f32,
    sweep_deg: f32,
    out: &mut Vec<[f32; 2]>,
) {
    if rx.abs() <= 1e-6 || ry.abs() <= 1e-6 || sweep_deg.abs() <= 1e-6 {
        return;
    }
    let start = start_deg.to_radians();
    let sweep = sweep_deg.to_radians();
    let radius = rx.abs().max(ry.abs());
    let steps = ((sweep.abs() * radius / 2.0).ceil() as usize).clamp(6, 128);
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let a = start + sweep * t;
        push_distinct(out, angle_arc_point(center, rx, ry, a));
    }
}

fn flatten_cubic(
    p0: [f32; 2],
    c1: [f32; 2],
    c2: [f32; 2],
    p1: [f32; 2],
    out: &mut Vec<[f32; 2]>,
) {
    let approx_len = dist(p0, c1) + dist(c1, c2) + dist(c2, p1);
    let steps = ((approx_len / 3.0).ceil() as usize).clamp(4, 96);
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let mt = 1.0 - t;
        let x = mt * mt * mt * p0[0]
            + 3.0 * mt * mt * t * c1[0]
            + 3.0 * mt * t * t * c2[0]
            + t * t * t * p1[0];
        let y = mt * mt * mt * p0[1]
            + 3.0 * mt * mt * t * c1[1]
            + 3.0 * mt * t * t * c2[1]
            + t * t * t * p1[1];
        push_distinct(out, [x, y]);
    }
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// SVG endpoint-to-center arc conversion (x-axis rotation is not supported).
fn flatten_endpoint_arc(
    p0: [f32; 2],
    p1: [f32; 2],
    rx: f32,
    ry: f32,
    large_arc: bool,
    sweep: bool,
    out: &mut Vec<[f32; 2]>,
) {
    let mut rx = rx.abs();
    let mut ry = ry.abs();
    if rx <= 1e-6 || ry <= 1e-6 || (dist(p0, p1) <= 1e-6) {
        push_distinct(out, p1);
        return;
    }
    let dx2 = (p0[0] - p1[0]) * 0.5;
    let dy2 = (p0[1] - p1[1]) * 0.5;
    let lambda = (dx2 * dx2) / (rx * rx) + (dy2 * dy2) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let num = (rx2 * ry2 - rx2 * dy2 * dy2 - ry2 * dx2 * dx2).max(0.0);
    let den = rx2 * dy2 * dy2 + ry2 * dx2 * dx2;
    let coef = if den <= 1e-12 {
        0.0
    } else {
        let sign = if large_arc == sweep { -1.0 } else { 1.0 };
        sign * (num / den).sqrt()
    };
    let cx1 = coef * (rx * dy2 / ry);
    let cy1 = -coef * (ry * dx2 / rx);
    let cx = cx1 + (p0[0] + p1[0]) * 0.5;
    let cy = cy1 + (p0[1] + p1[1]) * 0.5;
    let ux = (dx2 - cx1) / rx;
    let uy = (dy2 - cy1) / ry;
    let vx = (-dx2 - cx1) / rx;
    let vy = (-dy2 - cy1) / ry;
    let theta1 = uy.atan2(ux);
    let mut delta = (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    if !sweep && delta > 0.0 {
        delta -= std::f32::consts::TAU;
    } else if sweep && delta < 0.0 {
        delta += std::f32::consts::TAU;
    }
    let radius = rx.max(ry);
    let steps = ((delta.abs() * radius / 2.0).ceil() as usize).clamp(4, 128);
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let a = theta1 + delta * t;
        let x = cx + rx * a.cos();
        let y = cy + ry * a.sin();
        push_distinct(out, [x, y]);
    }
    if let Some(last) = out.last_mut() {
        *last = p1;
    }
}

/// Parses a subset of SVG path data (`M/m/L/l/H/h/V/v/A/a/C/c/Q/q/Z/z`).
pub fn parse_svg_path(data: &str) -> Vec<PathCommand> {
    let parser = SvgParser::new(data);
    parser.parse()
}

struct SvgParser<'a> {
    src: &'a [u8],
    pos: usize,
    out: Vec<PathCommand>,
    current: [f32; 2],
    subpath_start: [f32; 2],
    last_op: u8,
    last_cubic_ctrl: [f32; 2],
    last_quad_ctrl: [f32; 2],
}

impl<'a> SvgParser<'a> {
    fn new(data: &'a str) -> Self {
        Self {
            src: data.as_bytes(),
            pos: 0,
            out: Vec::new(),
            current: [0.0, 0.0],
            subpath_start: [0.0, 0.0],
            last_op: 0,
            last_cubic_ctrl: [0.0, 0.0],
            last_quad_ctrl: [0.0, 0.0],
        }
    }

    fn skip_sep(&mut self) {
        while self.pos < self.src.len() {
            let c = self.src[self.pos];
            if c.is_ascii_whitespace() || c == b',' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn next_number(&mut self) -> Option<f32> {
        self.skip_sep();
        let start = self.pos;
        let len = self.src.len();
        let mut i = self.pos;
        if i < len && (self.src[i] == b'+' || self.src[i] == b'-') {
            i += 1;
        }
        let mut digits = false;
        while i < len && self.src[i].is_ascii_digit() {
            i += 1;
            digits = true;
        }
        if i < len && self.src[i] == b'.' {
            i += 1;
            while i < len && self.src[i].is_ascii_digit() {
                i += 1;
                digits = true;
            }
        }
        if !digits {
            self.pos = start;
            return None;
        }
        if i < len && (self.src[i] == b'e' || self.src[i] == b'E') {
            let mut j = i + 1;
            if j < len && (self.src[j] == b'+' || self.src[j] == b'-') {
                j += 1;
            }
            let mut exp_digits = false;
            while j < len && self.src[j].is_ascii_digit() {
                j += 1;
                exp_digits = true;
            }
            if exp_digits {
                i = j;
            }
        }
        let text = std::str::from_utf8(&self.src[start..i]).ok()?;
        let value: f32 = text.parse().ok()?;
        self.pos = i;
        Some(value)
    }

    fn next_flag(&mut self) -> Option<bool> {
        self.skip_sep();
        let c = *self.src.get(self.pos)?;
        if c == b'0' || c == b'1' {
            self.pos += 1;
            Some(c == b'1')
        } else {
            None
        }
    }

    fn parse(mut self) -> Vec<PathCommand> {
        let mut cmd: Option<u8> = None;
        loop {
            self.skip_sep();
            if self.pos >= self.src.len() {
                break;
            }
            let c = self.src[self.pos];
            if c.is_ascii_alphabetic() {
                cmd = Some(c);
                self.pos += 1;
            }
            let Some(cmd_byte) = cmd else { break };
            let rel = cmd_byte.is_ascii_lowercase();
            let upper = cmd_byte.to_ascii_uppercase();
            let offset = if rel { self.current } else { [0.0, 0.0] };
            let started_here = match upper {
                b'Z' => {
                    self.out.push(PathCommand::Close);
                    self.current = self.subpath_start;
                    cmd = None;
                    true
                }
                b'M' => {
                    let Some(x) = self.next_number() else { break };
                    let Some(y) = self.next_number() else { break };
                    let p = [x + offset[0], y + offset[1]];
                    self.out.push(PathCommand::MoveTo(p));
                    self.current = p;
                    self.subpath_start = p;
                    // Subsequent pairs are implicit LineTo.
                    cmd = Some(if rel { b'l' } else { b'L' });
                    true
                }
                b'L' => {
                    let Some(x) = self.next_number() else { break };
                    let Some(y) = self.next_number() else { break };
                    let p = [x + offset[0], y + offset[1]];
                    self.out.push(PathCommand::LineTo(p));
                    self.current = p;
                    true
                }
                b'H' => {
                    let Some(x) = self.next_number() else { break };
                    let nx = if rel { self.current[0] + x } else { x };
                    let p = [nx, self.current[1]];
                    self.out.push(PathCommand::LineTo(p));
                    self.current = p;
                    true
                }
                b'V' => {
                    let Some(y) = self.next_number() else { break };
                    let ny = if rel { self.current[1] + y } else { y };
                    let p = [self.current[0], ny];
                    self.out.push(PathCommand::LineTo(p));
                    self.current = p;
                    true
                }
                b'A' => {
                    let Some(rx) = self.next_number() else { break };
                    let Some(ry) = self.next_number() else { break };
                    let Some(_rot) = self.next_number() else { break };
                    let Some(large_arc) = self.next_flag() else { break };
                    let Some(sweep) = self.next_flag() else { break };
                    let Some(x) = self.next_number() else { break };
                    let Some(y) = self.next_number() else { break };
                    let to = [x + offset[0], y + offset[1]];
                    self.out.push(PathCommand::Arc {
                        to,
                        rx,
                        ry,
                        large_arc,
                        sweep,
                    });
                    self.current = to;
                    true
                }
                b'C' => {
                    let Some(x1) = self.next_number() else { break };
                    let Some(y1) = self.next_number() else { break };
                    let Some(x2) = self.next_number() else { break };
                    let Some(y2) = self.next_number() else { break };
                    let Some(x) = self.next_number() else { break };
                    let Some(y) = self.next_number() else { break };
                    let c1 = [x1 + offset[0], y1 + offset[1]];
                    let c2 = [x2 + offset[0], y2 + offset[1]];
                    let to = [x + offset[0], y + offset[1]];
                    self.out.push(PathCommand::CubicTo(c1, c2, to));
                    self.current = to;
                    self.last_cubic_ctrl = c2;
                    true
                }
                b'S' => {
                    let Some(x2) = self.next_number() else { break };
                    let Some(y2) = self.next_number() else { break };
                    let Some(x) = self.next_number() else { break };
                    let Some(y) = self.next_number() else { break };
                    let c1 = if matches!(self.last_op, b'C' | b'S') {
                        [
                            2.0 * self.current[0] - self.last_cubic_ctrl[0],
                            2.0 * self.current[1] - self.last_cubic_ctrl[1],
                        ]
                    } else {
                        self.current
                    };
                    let c2 = [x2 + offset[0], y2 + offset[1]];
                    let to = [x + offset[0], y + offset[1]];
                    self.out.push(PathCommand::CubicTo(c1, c2, to));
                    self.current = to;
                    self.last_cubic_ctrl = c2;
                    true
                }
                b'Q' => {
                    let Some(cx) = self.next_number() else { break };
                    let Some(cy) = self.next_number() else { break };
                    let Some(x) = self.next_number() else { break };
                    let Some(y) = self.next_number() else { break };
                    let q = [cx + offset[0], cy + offset[1]];
                    let to = [x + offset[0], y + offset[1]];
                    let p0 = self.current;
                    let c1 = [
                        p0[0] + 2.0 / 3.0 * (q[0] - p0[0]),
                        p0[1] + 2.0 / 3.0 * (q[1] - p0[1]),
                    ];
                    let c2 = [
                        to[0] + 2.0 / 3.0 * (q[0] - to[0]),
                        to[1] + 2.0 / 3.0 * (q[1] - to[1]),
                    ];
                    self.out.push(PathCommand::CubicTo(c1, c2, to));
                    self.current = to;
                    self.last_quad_ctrl = q;
                    true
                }
                b'T' => {
                    let Some(x) = self.next_number() else { break };
                    let Some(y) = self.next_number() else { break };
                    let q = if matches!(self.last_op, b'Q' | b'T') {
                        [
                            2.0 * self.current[0] - self.last_quad_ctrl[0],
                            2.0 * self.current[1] - self.last_quad_ctrl[1],
                        ]
                    } else {
                        self.current
                    };
                    let to = [x + offset[0], y + offset[1]];
                    let p0 = self.current;
                    let c1 = [
                        p0[0] + 2.0 / 3.0 * (q[0] - p0[0]),
                        p0[1] + 2.0 / 3.0 * (q[1] - p0[1]),
                    ];
                    let c2 = [
                        to[0] + 2.0 / 3.0 * (q[0] - to[0]),
                        to[1] + 2.0 / 3.0 * (q[1] - to[1]),
                    ];
                    self.out.push(PathCommand::CubicTo(c1, c2, to));
                    self.current = to;
                    self.last_quad_ctrl = q;
                    true
                }
                _ => {
                    break;
                }
            };
            if started_here {
                self.last_op = upper;
            }
            // For commands that accept repeated argument tuples, loop again
            // without consuming a new command letter when numbers follow.
            if !started_here {
                break;
            }
            self.skip_sep();
            if let Some(next) = self.src.get(self.pos).copied() {
                if next.is_ascii_alphabetic() {
                    continue;
                }
                if !(next.is_ascii_digit() || next == b'-' || next == b'+' || next == b'.') {
                    continue;
                }
            } else {
                break;
            }
        }
        self.out
    }
}

/// Tessellates fill and stroke of a shape path into colored local triangles.
pub fn tessellate(path: &ShapePath, opacity: f32) -> Vec<TriVertex> {
    tessellate_internal(path, opacity, None)
}

/// Tessellates a path using an optional gradient for the stroke paint (SVG
/// `stroke="url(#...)"`). Fill uses the path's own solid/gradient paint.
pub fn tessellate_with_stroke_gradient(
    path: &ShapePath,
    opacity: f32,
    stroke_gradient: &Gradient,
) -> Vec<TriVertex> {
    tessellate_internal(path, opacity, Some(stroke_gradient))
}

fn tessellate_internal(
    path: &ShapePath,
    opacity: f32,
    stroke_gradient: Option<&Gradient>,
) -> Vec<TriVertex> {
    let contours = flatten_path(path);
    let mut out = Vec::new();
    let fill_paint = |p: [f32; 2]| -> Option<Color> {
        if let Some(g) = &path.fill_gradient {
            Some(sample_gradient(g, p).with_alpha(opacity))
        } else {
            path.fill.map(|c| c.with_alpha(opacity))
        }
    };
    if fill_paint([0.0, 0.0]).is_some() {
        let closed_contours: Vec<Vec<[f32; 2]>> = contours
            .iter()
            .filter(|c| c.points.len() >= 3)
            .map(|c| c.points.clone())
            .collect();
        for tri in scanline_fill(&closed_contours, path.fill_rule) {
            for p in tri {
                if let Some(color) = fill_paint(p) {
                    out.push(TriVertex {
                        position: p,
                        color: color.to_array(),
                    });
                }
            }
        }
    }
    if let Some(stroke) = &path.stroke {
        if stroke.width > 0.0 && (stroke.color.a > 0.0 || stroke_gradient.is_some()) {
            match stroke_gradient {
                Some(gradient) => {
                    let paint = |p: [f32; 2]| sample_gradient(gradient, p).with_alpha(opacity);
                    for contour in &contours {
                        tessellate_stroke(contour, stroke, &paint, &mut out);
                    }
                }
                None => {
                    let color = stroke.color.with_alpha(opacity);
                    let paint = |_p: [f32; 2]| color;
                    for contour in &contours {
                        tessellate_stroke(contour, stroke, &paint, &mut out);
                    }
                }
            }
        }
    }
    out
}

fn sample_gradient(g: &Gradient, p: [f32; 2]) -> Color {
    match g {
        Gradient::Linear { start, end, .. } => {
            let dx = end[0] - start[0];
            let dy = end[1] - start[1];
            let denom = dx * dx + dy * dy;
            let t = if denom <= 1e-8 {
                0.0
            } else {
                ((p[0] - start[0]) * dx + (p[1] - start[1]) * dy) / denom
            };
            g.sample(t)
        }
        Gradient::Radial {
            center,
            radius,
            ..
        } => {
            let r = radius.abs().max(1e-5);
            // Visual falloff only: hardware rsqrt with Newton refine
            // (documented ε≲1e-5 rel; stops clamp t to [0,1] anyway).
            // Geometry `dist()` elsewhere stays exact sqrt.
            let dx = p[0] - center[0];
            let dy = p[1] - center[1];
            let d2 = dx.mul_add(dx, dy * dy);
            let t = if d2 > 0.0 {
                crate::color::rsqrt_approx_visual(d2) * d2 / r
            } else {
                0.0
            };
            g.sample(t)
        }
    }
}

/// Ear-clipping triangulation of a simple polygon; returns triangles of points.
pub fn ear_clip(points: &[[f32; 2]]) -> Vec<[[f32; 2]; 3]> {
    let mut pts: Vec<[f32; 2]> = Vec::with_capacity(points.len());
    for p in points {
        if let Some(last) = pts.last() {
            if (last[0] - p[0]).abs() <= 1e-6 && (last[1] - p[1]).abs() <= 1e-6 {
                continue;
            }
        }
        pts.push(*p);
    }
    if pts.len() > 1 {
        let first = pts[0];
        let last = *pts.last().unwrap();
        if (first[0] - last[0]).abs() <= 1e-6 && (first[1] - last[1]).abs() <= 1e-6 {
            pts.pop();
        }
    }
    if pts.len() < 3 {
        return Vec::new();
    }
    let area = signed_area(&pts);
    if area < 0.0 {
        pts.reverse();
    }
    let mut indices: Vec<usize> = (0..pts.len()).collect();
    let mut out = Vec::new();
    let mut guard = 0usize;
    while indices.len() > 3 && guard < points.len() * points.len() + 32 {
        guard += 1;
        let n = indices.len();
        let mut clipped = false;
        for i in 0..n {
            let ia = indices[(i + n - 1) % n];
            let ib = indices[i];
            let ic = indices[(i + 1) % n];
            let a = pts[ia];
            let b = pts[ib];
            let c = pts[ic];
            if cross(b, c, a) <= 1e-7 {
                continue;
            }
            let mut contains = false;
            for &idx in &indices {
                if idx == ia || idx == ib || idx == ic {
                    continue;
                }
                if point_in_triangle(pts[idx], a, b, c) {
                    contains = true;
                    break;
                }
            }
            if contains {
                continue;
            }
            out.push([a, b, c]);
            indices.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            // Degenerate or self-intersecting polygon: fall back to a fan.
            break;
        }
    }
    if indices.len() == 3 {
        out.push([
            pts[indices[0]],
            pts[indices[1]],
            pts[indices[2]],
        ]);
    } else if indices.len() > 3 {
        let root = indices[0];
        for pair in indices[1..].windows(2) {
            out.push([pts[root], pts[pair[0]], pts[pair[1]]]);
        }
    }
    out
}

fn signed_area(pts: &[[f32; 2]]) -> f32 {
    let mut sum = 0.0;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    sum * 0.5
}

fn cross(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn point_in_triangle(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> bool {
    let d1 = cross(a, b, p);
    let d2 = cross(b, c, p);
    let d3 = cross(c, a, p);
    let has_neg = d1 < -1e-6 || d2 < -1e-6 || d3 < -1e-6;
    let has_pos = d1 > 1e-6 || d2 > 1e-6 || d3 > 1e-6;
    !(has_neg && has_pos)
}

#[allow(dead_code)]
fn push_tri(out: &mut Vec<TriVertex>, a: [f32; 2], b: [f32; 2], c: [f32; 2], color: Color) {
    let rgba = color.to_array();
    for p in [a, b, c] {
        out.push(TriVertex {
            position: p,
            color: rgba,
        });
    }
}

fn push_tri_paint(
    out: &mut Vec<TriVertex>,
    a: [f32; 2],
    b: [f32; 2],
    c: [f32; 2],
    paint: &dyn Fn([f32; 2]) -> Color,
) {
    for p in [a, b, c] {
        out.push(TriVertex {
            position: p,
            color: paint(p).to_array(),
        });
    }
}

fn tessellate_stroke(
    contour: &FlatContour,
    stroke: &Stroke,
    paint: &dyn Fn([f32; 2]) -> Color,
    out: &mut Vec<TriVertex>,
) {
    let mut pts: Vec<[f32; 2]> = Vec::with_capacity(contour.points.len() + 1);
    for p in &contour.points {
        if let Some(last) = pts.last() {
            if dist(*last, *p) <= 1e-5 {
                continue;
            }
        }
        pts.push(*p);
    }
    if pts.len() < 2 {
        return;
    }
    if stroke.dash_len >= 2 {
        let segments = dash_polyline(
            &pts,
            contour.closed,
            &stroke.dash[..stroke.dash_len],
            stroke.dash_offset,
        );
        for (dash_pts, closed) in segments {
            if dash_pts.len() < 2 {
                continue;
            }
            let dash_contour = FlatContour { points: dash_pts, closed };
            let mut dash_stroke = *stroke;
            dash_stroke.dash = [0.0; 32];
            dash_stroke.dash_len = 0;
            if stroke.cap == LineCap::Flat {
                // Dashes stay flat-ended even when the base stroke is round.
            } else {
                dash_stroke.cap = stroke.cap;
            }
            tessellate_stroke(&dash_contour, &dash_stroke, paint, out);
        }
        return;
    }
    let half = stroke.width.max(0.0) * 0.5;
    if half <= 0.0 {
        return;
    }
    let seg_count = if contour.closed { pts.len() } else { pts.len() - 1 };
    let mut dirs: Vec<[f32; 2]> = Vec::with_capacity(seg_count);
    for i in 0..seg_count {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = (dx * dx + dy * dy).sqrt();
        if len <= 1e-6 {
            dirs.push([0.0, 0.0]);
            continue;
        }
        let dir = [dx / len, dy / len];
        dirs.push(dir);
        let normal = [-dir[1] * half, dir[0] * half];
        let extend_start = stroke.cap == LineCap::Square && !contour.closed && i == 0;
        let extend_end =
            stroke.cap == LineCap::Square && !contour.closed && i + 1 == seg_count;
        let a2 = if extend_start {
            [a[0] - dir[0] * half, a[1] - dir[1] * half]
        } else {
            a
        };
        let b2 = if extend_end {
            [b[0] + dir[0] * half, b[1] + dir[1] * half]
        } else {
            b
        };
        let p0 = [a2[0] + normal[0], a2[1] + normal[1]];
        let p1 = [a2[0] - normal[0], a2[1] - normal[1]];
        let p2 = [b2[0] + normal[0], b2[1] + normal[1]];
        let p3 = [b2[0] - normal[0], b2[1] - normal[1]];
        push_tri_paint(out, p0, p1, p2, paint);
        push_tri_paint(out, p1, p3, p2, paint);
    }
    // Joins at interior vertices (all vertices for closed paths).
    let join_range = if contour.closed {
        0..pts.len()
    } else {
        1..pts.len().saturating_sub(1)
    };
    for vertex in join_range {
        let prev_seg = if vertex == 0 { seg_count - 1 } else { vertex - 1 };
        let next_seg = if vertex >= seg_count { 0 } else { vertex };
        if prev_seg >= dirs.len() || next_seg >= dirs.len() {
            continue;
        }
        let d0 = dirs[prev_seg];
        let d1 = dirs[next_seg];
        if d0 == [0.0, 0.0] || d1 == [0.0, 0.0] {
            continue;
        }
        let p = pts[vertex];
        let n0 = [-d0[1] * half, d0[0] * half];
        let n1 = [-d1[1] * half, d1[0] * half];
        let cross = d0[0] * d1[1] - d0[1] * d1[0];
        if cross.abs() <= 1e-5 && d0[0] * d1[0] + d0[1] * d1[1] > 0.0 {
            // Collinear continuation: no join needed.
            continue;
        }
        // Outer side of the corner.
        let side = if cross > 0.0 { -1.0 } else { 1.0 };
        let p0 = [p[0] + n0[0] * side, p[1] + n0[1] * side];
        let p1 = [p[0] + n1[0] * side, p[1] + n1[1] * side];
        let apex = if cross > 0.0 { p } else { p };
        match stroke.join {
            LineJoin::Round => {
                push_disc_paint(out, p, half, paint);
            }
            LineJoin::Bevel => {
                push_tri_paint(out, apex, p0, p1, paint);
            }
            LineJoin::Miter => {
                // Intersect the offset edges to get the miter tip.
                let tip = line_intersection(
                    p0,
                    [p0[0] + d0[0], p0[1] + d0[1]],
                    p1,
                    [p1[0] + d1[0], p1[1] + d1[1]],
                );
                let miter_limit = stroke.miter_limit.max(1.0) * half;
                match tip {
                    Some(tip)
                        if dist(tip, p) <= miter_limit + 1e-3 =>
                    {
                        push_tri_paint(out, p, p0, tip, paint);
                        push_tri_paint(out, p, tip, p1, paint);
                    }
                    _ => {
                        push_tri_paint(out, p, p0, p1, paint);
                    }
                }
            }
        }
    }
    if stroke.cap == LineCap::Round && !contour.closed {
        push_disc_paint(out, pts[0], half, paint);
        push_disc_paint(out, *pts.last().unwrap(), half, paint);
    }
}

fn line_intersection(
    a: [f32; 2],
    b: [f32; 2],
    c: [f32; 2],
    d: [f32; 2],
) -> Option<[f32; 2]> {
    let r = [b[0] - a[0], b[1] - a[1]];
    let s = [d[0] - c[0], d[1] - c[1]];
    let denom = r[0] * s[1] - r[1] * s[0];
    if denom.abs() <= 1e-6 {
        return None;
    }
    let qp = [c[0] - a[0], c[1] - a[1]];
    let t = (qp[0] * s[1] - qp[1] * s[0]) / denom;
    Some([a[0] + r[0] * t, a[1] + r[1] * t])
}

fn dash_polyline(
    pts: &[[f32; 2]],
    closed: bool,
    pattern: &[f32],
    offset: f32,
) -> Vec<(Vec<[f32; 2]>, bool)> {
    let mut pattern = pattern.to_vec();
    if pattern.len() % 2 == 1 {
        let copy = pattern.clone();
        pattern.extend_from_slice(&copy);
    }
    let total: f32 = pattern.iter().sum();
    if total <= 1e-6 {
        return vec![(pts.to_vec(), closed)];
    }
    let mut path = pts.to_vec();
    if closed && dist(path[0], *path.last().unwrap()) > 1e-5 {
        path.push(path[0]);
    }
    // Normalize dash offset into [0, total).
    let mut remaining_offset = offset.rem_euclid(total);
    let mut idx = 0usize;
    let mut drawing = true;
    while remaining_offset > 0.0 {
        let seg = pattern[idx];
        if remaining_offset < seg - 1e-6 {
            break;
        }
        remaining_offset -= seg;
        idx = (idx + 1) % pattern.len();
        drawing = !drawing;
    }
    let mut pattern_remaining = pattern[idx] - remaining_offset;
    let mut segments: Vec<(Vec<[f32; 2]>, bool)> = Vec::new();
    let mut current: Option<Vec<[f32; 2]>> = if drawing {
        Some(vec![path[0]])
    } else {
        None
    };
    for pair in path.windows(2) {
        let mut a = pair[0];
        let b = pair[1];
        let mut seg_len = dist(a, b);
        if seg_len <= 1e-6 {
            continue;
        }
        let dir = [(b[0] - a[0]) / seg_len, (b[1] - a[1]) / seg_len];
        while seg_len > 1e-6 {
            if pattern_remaining <= 1e-6 {
                idx = (idx + 1) % pattern.len();
                drawing = !drawing;
                pattern_remaining = pattern[idx].max(1e-6);
                if drawing {
                    current = Some(vec![a]);
                } else if let Some(cur) = current.take() {
                    if cur.len() >= 2 {
                        segments.push((cur, false));
                    }
                }
            }
            let step = seg_len.min(pattern_remaining);
            let next = [a[0] + dir[0] * step, a[1] + dir[1] * step];
            if drawing {
                let cur = current.get_or_insert_with(|| vec![a]);
                push_distinct(cur, next);
            }
            a = next;
            seg_len -= step;
            pattern_remaining -= step;
            if pattern_remaining <= 1e-6 && drawing {
                // Finish this dash at the boundary.
                if let Some(cur) = current.take() {
                    if cur.len() >= 2 {
                        segments.push((cur, false));
                    }
                }
                idx = (idx + 1) % pattern.len();
                drawing = !drawing;
                pattern_remaining = pattern[idx].max(1e-6);
                if drawing {
                    current = Some(vec![a]);
                }
            }
        }
    }
    if let Some(cur) = current.take() {
        if cur.len() >= 2 {
            segments.push((cur, false));
        }
    }
    if segments.is_empty() {
        segments.push((pts.to_vec(), closed));
    }
    segments
}

/// Scanline fill of one or more contours with holes/self-intersections
/// resolved by the requested fill rule. Returns triangles covering the fill.
fn scanline_fill(contours: &[Vec<[f32; 2]>], rule: FillRule) -> Vec<[[f32; 2]; 3]> {
    let mut ys: Vec<f32> = Vec::new();
    for contour in contours {
        for p in contour {
            if p[1].is_finite() {
                ys.push(p[1]);
            }
        }
    }
    ys.sort_by(|a, b| a.total_cmp(b));
    ys.dedup_by(|a, b| (*a - *b).abs() <= 1e-5);
    let mut tris = Vec::new();
    for band in ys.windows(2) {
        let y0 = band[0];
        let y1 = band[1];
        if y1 - y0 <= 1e-5 {
            continue;
        }
        let ymid = (y0 + y1) * 0.5;
        // Active edges for this band: (x_mid, winding_dir, x_at_y0, x_at_y1).
        let mut active: Vec<(f32, i32, f32, f32)> = Vec::new();
        for contour in contours {
            let n = contour.len();
            if n < 2 {
                continue;
            }
            for i in 0..n {
                let a = contour[i];
                let b = contour[(i + 1) % n];
                let min_y = a[1].min(b[1]);
                let max_y = a[1].max(b[1]);
                if (a[1] - b[1]).abs() <= 1e-9 {
                    continue;
                }
                if min_y > y0 + 1e-5 || max_y < y1 - 1e-5 {
                    continue;
                }
                // Require the band to lie within the edge's open y-range at
                // the midpoint (half-open convention avoids double-counting
                // vertices shared by two edges).
                if ymid < min_y || ymid >= max_y {
                    continue;
                }
                let x_at = |y: f32| a[0] + (b[0] - a[0]) * ((y - a[1]) / (b[1] - a[1]));
                let x0 = x_at(y0);
                let x1 = x_at(y1);
                let xm = (x0 + x1) * 0.5;
                let dir = if b[1] > a[1] { 1 } else { -1 };
                active.push((xm, dir, x0, x1));
            }
        }
        if active.len() < 2 {
            continue;
        }
        active.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut winding = 0i32;
        let mut span_left: Option<(f32, f32)> = None;
        for (_, dir, x0, x1) in active {
            let inside_before = match rule {
                FillRule::EvenOdd => winding % 2 != 0,
                FillRule::NonZero => winding != 0,
            };
            winding += dir;
            let inside_after = match rule {
                FillRule::EvenOdd => winding % 2 != 0,
                FillRule::NonZero => winding != 0,
            };
            if !inside_before && inside_after {
                span_left = Some((x0, x1));
            } else if inside_before && !inside_after {
                if let Some((lx0, lx1)) = span_left.take() {
                    if (x0 - lx0).abs() <= 1e-5 && (x1 - lx1).abs() <= 1e-5 {
                        continue;
                    }
                    let p0 = [lx0, y0];
                    let p1 = [x0, y0];
                    let p2 = [x1, y1];
                    let p3 = [lx1, y1];
                    tris.push([p0, p1, p2]);
                    tris.push([p0, p2, p3]);
                }
            }
        }
    }
    tris
}

fn push_disc_paint(
    out: &mut Vec<TriVertex>,
    center: [f32; 2],
    radius: f32,
    paint: &dyn Fn([f32; 2]) -> Color,
) {
    if radius <= 0.0 {
        return;
    }
    let steps = 12usize;
    for i in 0..steps {
        let a0 = std::f32::consts::TAU * i as f32 / steps as f32;
        let a1 = std::f32::consts::TAU * (i + 1) as f32 / steps as f32;
        let p0 = [
            center[0] + radius * a0.cos(),
            center[1] + radius * a0.sin(),
        ];
        let p1 = [
            center[0] + radius * a1.cos(),
            center[1] + radius * a1.sin(),
        ];
        push_tri_paint(out, center, p0, p1, paint);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::GradientStop;

    #[test]
    fn flatten_lines_arcs_and_svg() {
        let path = ShapePath::new([0.0, 0.0])
            .line_to([10.0, 0.0])
            .line_to([10.0, 10.0])
            .close();
        let contours = flatten_path(&path);
        assert_eq!(contours.len(), 1);
        assert!(contours[0].closed);
        assert!(contours[0].points.len() >= 4);

        let arc_path = ShapePath::new([10.0, 0.0]).commands_pushed(PathCommand::AngleArc {
            center: [0.0, 0.0],
            rx: 10.0,
            ry: 10.0,
            start_deg: 0.0,
            sweep_deg: 90.0,
        });
        let contours = flatten_path(&arc_path);
        assert_eq!(contours.len(), 1);
        assert!(contours[0].points.len() > 4);
        let last = *contours[0].points.last().unwrap();
        assert!((last[0] - 0.0).abs() < 0.5 && (last[1] - 10.0).abs() < 0.5, "last={last:?}");

        let cmds = parse_svg_path("M 20 0 L 0 0 A 20 20 0 0 1 20 20 Z");
        assert!(cmds.len() >= 4, "{cmds:?}");
        let svg = ShapePath {
            start: [0.0, 0.0],
            commands: cmds,
            fill: Some(Color::WHITE),
            fill_gradient: None,
            stroke: None,
            fill_rule: FillRule::NonZero,
        };
        let contours = flatten_path(&svg);
        assert_eq!(contours.len(), 1);
        assert!(contours[0].closed);
    }

    trait ShapePathExt {
        fn commands_pushed(self, cmd: PathCommand) -> Self;
    }
    impl ShapePathExt for ShapePath {
        fn commands_pushed(mut self, cmd: PathCommand) -> Self {
            self.commands.push(cmd);
            self
        }
    }

    #[test]
    fn svg_smooth_curves_and_dash_join_caps() {
        let cmds = parse_svg_path("M 0 0 C 0 10 10 10 10 0 S 20 -10 20 0 Q 25 10 30 0 T 40 0 Z");
        assert!(cmds.iter().filter(|c| matches!(c, PathCommand::CubicTo(..))).count() >= 4);
        let dashed = ShapePath::new([0.0, 0.0])
            .line_to([40.0, 0.0])
            .stroke(
                Stroke::new(4.0, Color::WHITE)
                    .cap(LineCap::Round)
                    .join(LineJoin::Round)
                    .dash(&[8.0, 4.0], 0.0),
            );
        let verts = tessellate(&dashed, 1.0);
        assert!(!verts.is_empty());
        // Dashes should leave gaps: count distinct x ranges.
        let max_x = verts.iter().map(|v| v.position[0]).fold(0.0f32, f32::max);
        let min_x = verts.iter().map(|v| v.position[0]).fold(f32::INFINITY, f32::min);
        assert!(max_x - min_x > 20.0);
    }

    #[test]
    fn even_odd_fill_creates_hole() {
        let outer = vec![
            [0.0, 0.0],
            [20.0, 0.0],
            [20.0, 20.0],
            [0.0, 20.0],
        ];
        let inner = vec![
            [5.0, 5.0],
            [15.0, 5.0],
            [15.0, 15.0],
            [5.0, 15.0],
        ];
        let evenodd = scanline_fill(&[outer.clone(), inner.clone()], FillRule::EvenOdd);
        let covers = |tris: &Vec<[[f32; 2]; 3]>, pt: [f32; 2]| {
            tris.iter().any(|t| point_in_triangle(pt, t[0], t[1], t[2]))
        };
        assert!(covers(&evenodd, [2.0, 2.0]));
        assert!(!covers(&evenodd, [10.0, 10.0]), "hole must stay empty");
        let nonzero = scanline_fill(&[outer, inner], FillRule::NonZero);
        assert!(covers(&nonzero, [10.0, 10.0]));
    }

    #[test]
    fn ear_clip_concave_polygon_and_tessellate_fill_stroke() {
        // L-shaped concave polygon (6 vertices).
        let poly = [
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, 10.0],
            [10.0, 10.0],
            [10.0, 40.0],
            [0.0, 40.0],
        ];
        let tris = ear_clip(&poly);
        assert_eq!(tris.len(), 4);
        let area: f32 = tris
            .iter()
            .map(|t| cross(t[0], t[1], t[2]).abs() * 0.5)
            .sum();
        assert!((area - 700.0).abs() < 1e-3, "area={area}");

        let path = ShapePath {
            start: [0.0, 0.0],
            commands: vec![
                PathCommand::LineTo([40.0, 0.0]),
                PathCommand::LineTo([40.0, 10.0]),
                PathCommand::LineTo([10.0, 10.0]),
                PathCommand::LineTo([10.0, 40.0]),
                PathCommand::LineTo([0.0, 40.0]),
                PathCommand::Close,
            ],
            fill: None,
            fill_gradient: Some(Gradient::Linear {
                start: [0.0, 0.0],
                end: [40.0, 0.0],
                stops: vec![
                    GradientStop::new(0.0, Color::rgb(255, 0, 0)),
                    GradientStop::new(1.0, Color::rgb(0, 0, 255)),
                ],
            }),
            stroke: Some(Stroke::new(2.0, Color::WHITE)),
            fill_rule: FillRule::NonZero,
        };
        let verts = tessellate(&path, 1.0);
        assert!(verts.len() > 12);
        assert!(verts.iter().any(|v| v.color[0] > 0.9));
        assert!(verts.iter().any(|v| v.color[2] > 0.9));
    }
}
