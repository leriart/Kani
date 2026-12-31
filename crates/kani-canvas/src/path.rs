// SPDX-License-Identifier: AGPL-3.0-only
//! Canvas path model and conversion to tiny-skia paths.
//!
//! Paths are stored as a compact command list in user coordinates. Arcs,
//! ellipses, `arcTo` and rounded rectangles are expanded into cubic Bézier
//! segments when the path command is issued, mirroring the Canvas 2D API.

use tiny_skia::{Path, PathBuilder};

/// One recorded path segment. Quadratic/cubic curves and closes mirror the
/// Canvas 2D path API; arcs are already expanded into cubics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCommand {
    MoveTo { x: f32, y: f32 },
    LineTo { x: f32, y: f32 },
    QuadTo { cx: f32, cy: f32, x: f32, y: f32 },
    CubicTo {
        c1x: f32,
        c1y: f32,
        c2x: f32,
        c2y: f32,
        x: f32,
        y: f32,
    },
    Close,
}

/// A mutable Canvas 2D path in user coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CanvasPath {
    commands: Vec<PathCommand>,
    current: Option<(f32, f32)>,
    subpath_start: Option<(f32, f32)>,
    /// True when the path has no geometry at all.
    empty: bool,
}

impl CanvasPath {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn commands(&self) -> &[PathCommand] {
        &self.commands
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    pub fn len(&self) -> usize {
        self.commands.len()
    }

    pub fn clear(&mut self) {
        self.commands.clear();
        self.current = None;
        self.subpath_start = None;
        self.empty = true;
    }

    pub fn current_point(&self) -> Option<(f32, f32)> {
        self.current
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        if !finite2(x, y) {
            return;
        }
        self.commands.push(PathCommand::MoveTo { x, y });
        self.current = Some((x, y));
        self.subpath_start = Some((x, y));
        self.empty = false;
    }

    fn ensure_subpath(&mut self, x: f32, y: f32) {
        if self.current.is_none() {
            self.move_to(x, y);
        } else if matches!(self.commands.last(), Some(PathCommand::Close)) {
            let (cx, cy) = self.current.unwrap_or((x, y));
            self.commands.push(PathCommand::MoveTo { x: cx, y: cy });
            self.subpath_start = Some((cx, cy));
        }
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        if !finite2(x, y) {
            return;
        }
        if self.current.is_none() {
            self.move_to(x, y);
            return;
        }
        self.ensure_subpath(x, y);
        self.commands.push(PathCommand::LineTo { x, y });
        self.current = Some((x, y));
        self.empty = false;
    }

    pub fn quadratic_curve_to(&mut self, cpx: f32, cpy: f32, x: f32, y: f32) {
        if !finite2(cpx, cpy) || !finite2(x, y) {
            return;
        }
        if self.current.is_none() {
            self.move_to(cpx, cpy);
        }
        self.ensure_subpath(cpx, cpy);
        self.commands.push(PathCommand::QuadTo {
            cx: cpx,
            cy: cpy,
            x,
            y,
        });
        self.current = Some((x, y));
        self.empty = false;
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
        if !finite2(cp1x, cp1y) || !finite2(cp2x, cp2y) || !finite2(x, y) {
            return;
        }
        if self.current.is_none() {
            self.move_to(cp1x, cp1y);
        }
        self.ensure_subpath(cp1x, cp1y);
        self.commands.push(PathCommand::CubicTo {
            c1x: cp1x,
            c1y: cp1y,
            c2x: cp2x,
            c2y: cp2y,
            x,
            y,
        });
        self.current = Some((x, y));
        self.empty = false;
    }

    pub fn close_path(&mut self) {
        if self.commands.is_empty() || matches!(self.commands.last(), Some(PathCommand::Close)) {
            return;
        }
        self.commands.push(PathCommand::Close);
        if let Some(start) = self.subpath_start {
            self.current = Some(start);
        }
    }

    /// Adds an axis-aligned rectangle as a closed subpath.
    pub fn rect(&mut self, x: f32, y: f32, width: f32, height: f32) {
        if !finite2(x, y) || !finite2(width, height) {
            return;
        }
        self.move_to(x, y);
        self.line_to(x + width, y);
        self.line_to(x + width, y + height);
        self.line_to(x, y + height);
        self.close_path();
    }

    /// Adds a circular arc in user coordinates. Negative radius is rejected.
    pub fn arc(
        &mut self,
        x: f32,
        y: f32,
        radius: f32,
        start_angle: f32,
        end_angle: f32,
        anticlockwise: bool,
    ) -> bool {
        if !finite2(x, y) || !radius.is_finite() || !start_angle.is_finite() || !end_angle.is_finite() {
            return false;
        }
        if radius < 0.0 {
            return false;
        }
        if radius == 0.0 {
            self.line_to(x, y);
            return true;
        }
        self.elliptical_arc(
            x,
            y,
            radius,
            radius,
            0.0,
            start_angle,
            end_angle,
            anticlockwise,
        )
    }

    /// Adds an elliptical arc in user coordinates (rotation in radians).
    #[allow(clippy::too_many_arguments)]
    pub fn elliptical_arc(
        &mut self,
        x: f32,
        y: f32,
        radius_x: f32,
        radius_y: f32,
        rotation: f32,
        start_angle: f32,
        end_angle: f32,
        anticlockwise: bool,
    ) -> bool {
        if !finite2(x, y)
            || !finite2(radius_x, radius_y)
            || !rotation.is_finite()
            || !start_angle.is_finite()
            || !end_angle.is_finite()
        {
            return false;
        }
        if radius_x < 0.0 || radius_y < 0.0 {
            return false;
        }
        if radius_x == 0.0 || radius_y == 0.0 {
            self.line_to(x, y);
            return true;
        }
        let raw_delta = end_angle - start_angle;
        let full = if anticlockwise {
            start_angle - end_angle >= std::f32::consts::TAU
        } else {
            raw_delta >= std::f32::consts::TAU
        };
        let signed_sweep = if full {
            if anticlockwise {
                -std::f32::consts::TAU
            } else {
                std::f32::consts::TAU
            }
        } else if anticlockwise {
            -((start_angle - end_angle).rem_euclid(std::f32::consts::TAU))
        } else {
            raw_delta.rem_euclid(std::f32::consts::TAU)
        };
        let (sin_rot, cos_rot) = rotation.sin_cos();
        let point_at = |angle: f32| -> (f32, f32) {
            let (s, c) = angle.sin_cos();
            let lx = radius_x * c;
            let ly = radius_y * s;
            (x + lx * cos_rot - ly * sin_rot, y + lx * sin_rot + ly * cos_rot)
        };
        let derivative_at = |angle: f32| -> (f32, f32) {
            let (s, c) = angle.sin_cos();
            let lx = -radius_x * s;
            let ly = radius_y * c;
            (lx * cos_rot - ly * sin_rot, lx * sin_rot + ly * cos_rot)
        };
        let (sx, sy) = point_at(start_angle);
        if self.current.is_none() {
            self.move_to(sx, sy);
        } else {
            let (cx, cy) = self.current.unwrap();
            if (cx - sx).abs() > 1e-6 || (cy - sy).abs() > 1e-6 {
                self.line_to(sx, sy);
            }
        }
        let segments = ((signed_sweep.abs() / (std::f32::consts::FRAC_PI_2)).ceil() as usize).max(1);
        let segment_sweep = signed_sweep / segments as f32;
        let k = (4.0 / 3.0) * (segment_sweep / 4.0).tan();
        let mut angle = start_angle;
        for _ in 0..segments {
            let next = angle + segment_sweep;
            let (p0x, p0y) = point_at(angle);
            let (p3x, p3y) = point_at(next);
            let (d0x, d0y) = derivative_at(angle);
            let (d3x, d3y) = derivative_at(next);
            let c1x = p0x + k * d0x;
            let c1y = p0y + k * d0y;
            let c2x = p3x - k * d3x;
            let c2y = p3y - k * d3y;
            self.commands.push(PathCommand::CubicTo {
                c1x,
                c1y,
                c2x,
                c2y,
                x: p3x,
                y: p3y,
            });
            self.current = Some((p3x, p3y));
            self.empty = false;
            angle = next;
        }
        true
    }

    /// Adds a tangent arc from the current point to the line towards
    /// `(x2, y2)` with the given corner radius.
    #[allow(clippy::too_many_arguments)]
    pub fn arc_to(
        &mut self,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        radius: f32,
    ) -> bool {
        if !finite2(x1, y1) || !finite2(x2, y2) || !radius.is_finite() || radius < 0.0 {
            return false;
        }
        let Some((x0, y0)) = self.current else {
            self.move_to(x1, y1);
            return true;
        };
        if radius == 0.0 {
            self.line_to(x1, y1);
            return true;
        }
        let ux = x0 - x1;
        let uy = y0 - y1;
        let vx = x2 - x1;
        let vy = y2 - y1;
        let ulen = (ux * ux + uy * uy).sqrt();
        let vlen = (vx * vx + vy * vy).sqrt();
        if ulen < 1e-6 || vlen < 1e-6 {
            self.line_to(x1, y1);
            return true;
        }
        let ux = ux / ulen;
        let uy = uy / ulen;
        let vx = vx / vlen;
        let vy = vy / vlen;
        let cross = ux * vy - uy * vx;
        let dot = (ux * vx + uy * vy).clamp(-1.0, 1.0);
        if cross.abs() < 1e-6 {
            // Collinear: straight line to the corner point.
            self.line_to(x1, y1);
            return true;
        }
        let half_angle = (dot.acos() / 2.0).max(1e-4);
        let dist = radius / half_angle.tan();
        let t1x = x1 + ux * dist;
        let t1y = y1 + uy * dist;
        let t2x = x1 + vx * dist;
        let t2y = y1 + vy * dist;
        // Center lies on the angle bisector.
        let bx = ux + vx;
        let by = uy + vy;
        let blen = (bx * bx + by * by).sqrt();
        if blen < 1e-6 {
            self.line_to(x1, y1);
            return true;
        }
        let center_dist = radius / half_angle.sin();
        let cx = x1 + bx / blen * center_dist;
        let cy = y1 + by / blen * center_dist;
        self.line_to(t1x, t1y);
        let a1 = (t1y - cy).atan2(t1x - cx);
        let a2 = (t2y - cy).atan2(t2x - cx);
        // Pick the short arc between the radius vectors. Positive cross product
        // means increasing angle (clockwise in the y-down canvas convention).
        let r1x = t1x - cx;
        let r1y = t1y - cy;
        let r2x = t2x - cx;
        let r2y = t2y - cy;
        let cross_r = r1x * r2y - r1y * r2x;
        let (start, end, anticlockwise) = if cross_r >= 0.0 {
            let delta = (a2 - a1).rem_euclid(std::f32::consts::TAU);
            (a1, a1 + delta, false)
        } else {
            let delta = (a1 - a2).rem_euclid(std::f32::consts::TAU);
            (a1, a1 - delta, true)
        };
        self.elliptical_arc(cx, cy, radius, radius, 0.0, start, end, anticlockwise)
    }

    /// Adds a rounded rectangle. `radii` follows the CSS/Canvas 1..=4 value
    /// shorthand; invalid lengths or negative radii are rejected.
    pub fn round_rect(
        &mut self,
        mut x: f32,
        mut y: f32,
        mut width: f32,
        mut height: f32,
        radii: &[f32],
    ) -> bool {
        if !finite2(x, y) || !finite2(width, height) {
            return false;
        }
        if radii.is_empty() || radii.len() > 4 || radii.iter().any(|r| !r.is_finite() || *r < 0.0) {
            return false;
        }
        if width < 0.0 {
            x += width;
            width = -width;
        }
        if height < 0.0 {
            y += height;
            height = -height;
        }
        let (tl, tr, br, bl) = match radii.len() {
            1 => (radii[0], radii[0], radii[0], radii[0]),
            2 => (radii[0], radii[1], radii[0], radii[1]),
            3 => (radii[0], radii[1], radii[2], radii[1]),
            _ => (radii[0], radii[1], radii[2], radii[3]),
        };
        let max_r = (width / 2.0).min(height / 2.0);
        let tl = tl.min(max_r);
        let tr = tr.min(max_r);
        let br = br.min(max_r);
        let bl = bl.min(max_r);
        self.move_to(x + tl, y);
        self.line_to(x + width - tr, y);
        if tr > 0.0 {
            self.corner_arc(x + width - tr, y + tr, tr, -std::f32::consts::FRAC_PI_2, 0.0);
        }
        self.line_to(x + width, y + height - br);
        if br > 0.0 {
            self.corner_arc(x + width - br, y + height - br, br, 0.0, std::f32::consts::FRAC_PI_2);
        }
        self.line_to(x + bl, y + height);
        if bl > 0.0 {
            self.corner_arc(x + bl, y + height - bl, bl, std::f32::consts::FRAC_PI_2, std::f32::consts::PI);
        }
        self.line_to(x, y + tl);
        if tl > 0.0 {
            self.corner_arc(x + tl, y + tl, tl, std::f32::consts::PI, std::f32::consts::PI * 1.5);
        }
        self.close_path();
        true
    }

    /// Appends cubic segments for a quarter circle without introducing a
    /// connecting straight line (the caller positions the current point).
    fn corner_arc(&mut self, cx: f32, cy: f32, r: f32, start: f32, end: f32) {
        let k = 4.0 / 3.0 * ((end - start) / 4.0).tan();
        let (s_sin, s_cos) = start.sin_cos();
        let (e_sin, e_cos) = end.sin_cos();
        let p0x = cx + r * s_cos;
        let p0y = cy + r * s_sin;
        let p3x = cx + r * e_cos;
        let p3y = cy + r * e_sin;
        let c1x = p0x - k * r * s_sin;
        let c1y = p0y + k * r * s_cos;
        let c2x = p3x + k * r * e_sin;
        let c2y = p3y - k * r * e_cos;
        self.commands.push(PathCommand::CubicTo {
            c1x,
            c1y,
            c2x,
            c2y,
            x: p3x,
            y: p3y,
        });
        self.current = Some((p3x, p3y));
        self.empty = false;
    }

    /// Converts the recorded path into a tiny-skia path.
    pub fn to_tiny_skia(&self) -> Option<Path> {
        if self.commands.is_empty() {
            return None;
        }
        let mut builder = PathBuilder::new();
        for cmd in &self.commands {
            match *cmd {
                PathCommand::MoveTo { x, y } => builder.move_to(x, y),
                PathCommand::LineTo { x, y } => builder.line_to(x, y),
                PathCommand::QuadTo { cx, cy, x, y } => builder.quad_to(cx, cy, x, y),
                PathCommand::CubicTo {
                    c1x,
                    c1y,
                    c2x,
                    c2y,
                    x,
                    y,
                } => builder.cubic_to(c1x, c1y, c2x, c2y, x, y),
                PathCommand::Close => builder.close(),
            }
        }
        builder.finish()
    }
}

fn finite2(a: f32, b: f32) -> bool {
    a.is_finite() && b.is_finite()
}
