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

/// Stroke paint of a [`ShapePath`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub color: Color,
    pub cap: LineCap,
    pub join: LineJoin,
}

impl Stroke {
    pub fn new(width: f32, color: Color) -> Self {
        Self {
            width: width.max(0.0),
            color,
            cap: LineCap::Flat,
            join: LineJoin::Miter,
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
}

/// One `ShapePath`: a start point, path elements, and fill/stroke paints.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapePath {
    pub start: [f32; 2],
    pub commands: Vec<PathCommand>,
    pub fill: Option<Color>,
    pub fill_gradient: Option<Gradient>,
    pub stroke: Option<Stroke>,
}

impl Default for ShapePath {
    fn default() -> Self {
        Self {
            start: [0.0, 0.0],
            commands: Vec::new(),
            fill: None,
            fill_gradient: None,
            stroke: None,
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
}

impl<'a> SvgParser<'a> {
    fn new(data: &'a str) -> Self {
        Self {
            src: data.as_bytes(),
            pos: 0,
            out: Vec::new(),
            current: [0.0, 0.0],
            subpath_start: [0.0, 0.0],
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
                    true
                }
                _ => {
                    break;
                }
            };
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
        for contour in &contours {
            if contour.points.len() < 3 {
                continue;
            }
            let tris = ear_clip(&contour.points);
            for tri in tris {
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
    }
    if let Some(stroke) = &path.stroke {
        if stroke.width > 0.0 && stroke.color.a > 0.0 {
            let color = stroke.color.with_alpha(opacity);
            for contour in &contours {
                tessellate_stroke(contour, stroke, color, &mut out);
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
            let t = dist(p, *center) / r;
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

fn push_tri(out: &mut Vec<TriVertex>, a: [f32; 2], b: [f32; 2], c: [f32; 2], color: Color) {
    let rgba = color.to_array();
    for p in [a, b, c] {
        out.push(TriVertex {
            position: p,
            color: rgba,
        });
    }
}

fn tessellate_stroke(
    contour: &FlatContour,
    stroke: &Stroke,
    color: Color,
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
    let closed = contour.closed
        && dist(pts[0], *pts.last().unwrap()) <= 1e-4
        || contour.closed;
    let half = stroke.width.max(0.0) * 0.5;
    let segment_count = if contour.closed { pts.len() } else { pts.len() - 1 };
    for i in 0..segment_count {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = (dx * dx + dy * dy).sqrt();
        if len <= 1e-6 {
            continue;
        }
        let dir = [dx / len, dy / len];
        let normal = [-dir[1] * half, dir[0] * half];
        let extend_start = stroke.cap == LineCap::Square && !contour.closed && i == 0;
        let extend_end =
            stroke.cap == LineCap::Square && !contour.closed && i + 1 == segment_count;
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
        push_tri(out, p0, p1, p2, color);
        push_tri(out, p1, p3, p2, color);
    }
    // Round joins/caps via triangle fans.
    if stroke.join == LineJoin::Round {
        let start = if contour.closed { 0 } else { 1 };
        let end = if contour.closed {
            pts.len()
        } else {
            pts.len().saturating_sub(1)
        };
        for &p in &pts[start..end] {
            push_disc(out, p, half, color);
        }
    }
    if stroke.cap == LineCap::Round && !contour.closed {
        push_disc(out, pts[0], half, color);
        push_disc(out, *pts.last().unwrap(), half, color);
    }
    let _ = closed;
}

fn push_disc(out: &mut Vec<TriVertex>, center: [f32; 2], radius: f32, color: Color) {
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
        push_tri(out, center, p0, p1, color);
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
        };
        let verts = tessellate(&path, 1.0);
        assert!(verts.len() > 12);
        assert!(verts.iter().any(|v| v.color[0] > 0.9));
        assert!(verts.iter().any(|v| v.color[2] > 0.9));
    }
}
