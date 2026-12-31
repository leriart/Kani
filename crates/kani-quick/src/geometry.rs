// SPDX-License-Identifier: AGPL-3.0-only
//! Basic 2D geometry and affine transforms used by the Quick core.
//!
//! The conventions match QtQuick: the Y axis points down, positive rotation
//! angles turn clockwise on screen, and a local point is mapped to its parent
//! with `(m11 * x + m21 * y + dx, m12 * x + m22 * y + dy)`.

/// A point in window or item-local coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const ZERO: Point = Point { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn distance(self, other: Point) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    pub fn add(self, other: Point) -> Point {
        Point::new(self.x + other.x, self.y + other.y)
    }

    pub fn sub(self, other: Point) -> Point {
        Point::new(self.x - other.x, self.y - other.y)
    }
}

/// A width/height pair.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const ZERO: Size = Size {
        width: 0.0,
        height: 0.0,
    };

    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// An axis-aligned rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const ZERO: Rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    };

    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn from_point_size(origin: Point, size: Size) -> Self {
        Self::new(origin.x, origin.y, size.width, size.height)
    }

    pub fn right(self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    pub fn center(self) -> Point {
        Point::new(self.x + self.width * 0.5, self.y + self.height * 0.5)
    }

    pub fn contains(self, point: Point) -> bool {
        point.x >= self.x
            && point.y >= self.y
            && point.x < self.x + self.width
            && point.y < self.y + self.height
    }

    pub fn contains_inclusive(self, point: Point) -> bool {
        point.x >= self.x
            && point.y >= self.y
            && point.x <= self.x + self.width
            && point.y <= self.y + self.height
    }

    pub fn intersects(self, other: Rect) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    pub fn intersect(self, other: Rect) -> Rect {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        Rect::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0))
    }

    pub fn translated(self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.width, self.height)
    }
}

/// A 2D affine matrix.
///
/// ```text
/// [ m11 m21 dx ]   [ x ]   [ m11*x + m21*y + dx ]
/// [ m12 m22 dy ] * [ y ] = [ m12*x + m22*y + dy ]
/// [  0   0   1 ]   [ 1 ]   [          1         ]
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine2D {
    pub m11: f32,
    pub m12: f32,
    pub m21: f32,
    pub m22: f32,
    pub dx: f32,
    pub dy: f32,
}

impl Default for Affine2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Affine2D {
    pub const IDENTITY: Affine2D = Affine2D {
        m11: 1.0,
        m12: 0.0,
        m21: 0.0,
        m22: 1.0,
        dx: 0.0,
        dy: 0.0,
    };

    pub const fn identity() -> Self {
        Self::IDENTITY
    }

    pub const fn translate(x: f32, y: f32) -> Self {
        Self {
            m11: 1.0,
            m12: 0.0,
            m21: 0.0,
            m22: 1.0,
            dx: x,
            dy: y,
        }
    }

    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self {
            m11: sx,
            m12: 0.0,
            m21: 0.0,
            m22: sy,
            dx: 0.0,
            dy: 0.0,
        }
    }

    pub fn rotate_deg(degrees: f32) -> Self {
        let (sin, cos) = degrees.to_radians().sin_cos();
        Self {
            m11: cos,
            m12: sin,
            m21: -sin,
            m22: cos,
            dx: 0.0,
            dy: 0.0,
        }
    }

    /// Scale around a local origin point.
    pub fn scale_about(sx: f32, sy: f32, origin_x: f32, origin_y: f32) -> Self {
        Self::translate(origin_x, origin_y)
            .mul(Self::scale(sx, sy))
            .mul(Self::translate(-origin_x, -origin_y))
    }

    /// Rotate clockwise (screen coordinates) around a local origin point.
    pub fn rotate_about(degrees: f32, origin_x: f32, origin_y: f32) -> Self {
        Self::translate(origin_x, origin_y)
            .mul(Self::rotate_deg(degrees))
            .mul(Self::translate(-origin_x, -origin_y))
    }

    /// Matrix product `self * rhs`: `rhs` is applied first, then `self`.
    pub fn mul(self, rhs: Affine2D) -> Affine2D {
        Affine2D {
            m11: self.m11 * rhs.m11 + self.m21 * rhs.m12,
            m12: self.m12 * rhs.m11 + self.m22 * rhs.m12,
            m21: self.m11 * rhs.m21 + self.m21 * rhs.m22,
            m22: self.m12 * rhs.m21 + self.m22 * rhs.m22,
            dx: self.m11 * rhs.dx + self.m21 * rhs.dy + self.dx,
            dy: self.m12 * rhs.dx + self.m22 * rhs.dy + self.dy,
        }
    }

    pub fn map_point(self, point: Point) -> Point {
        Point::new(
            self.m11 * point.x + self.m21 * point.y + self.dx,
            self.m12 * point.x + self.m22 * point.y + self.dy,
        )
    }

    /// Map a vector (ignoring translation), useful for deltas.
    pub fn map_vector(self, vector: Point) -> Point {
        Point::new(
            self.m11 * vector.x + self.m21 * vector.y,
            self.m12 * vector.x + self.m22 * vector.y,
        )
    }

    pub fn determinant(self) -> f32 {
        self.m11 * self.m22 - self.m12 * self.m21
    }

    pub fn inverse(self) -> Option<Affine2D> {
        let det = self.determinant();
        if !det.is_finite() || det.abs() < 1.0e-12 {
            return None;
        }
        let inv = 1.0 / det;
        Some(Affine2D {
            m11: self.m22 * inv,
            m12: -self.m12 * inv,
            m21: -self.m21 * inv,
            m22: self.m11 * inv,
            dx: (self.m21 * self.dy - self.m22 * self.dx) * inv,
            dy: (self.m12 * self.dx - self.m11 * self.dy) * inv,
        })
    }

    /// Map a point from the target coordinate space back into this matrix's
    /// source space, or `None` when the transform is degenerate.
    pub fn map_point_inverse(self, point: Point) -> Option<Point> {
        Some(self.inverse()?.map_point(point))
    }

    /// Axis-aligned bounding box of a mapped rectangle.
    pub fn map_rect_bounds(self, rect: Rect) -> Rect {
        let p = [
            self.map_point(Point::new(rect.x, rect.y)),
            self.map_point(Point::new(rect.right(), rect.y)),
            self.map_point(Point::new(rect.x, rect.bottom())),
            self.map_point(Point::new(rect.right(), rect.bottom())),
        ];
        let mut min_x = p[0].x;
        let mut max_x = p[0].x;
        let mut min_y = p[0].y;
        let mut max_y = p[0].y;
        for point in p.iter().skip(1) {
            min_x = min_x.min(point.x);
            max_x = max_x.max(point.x);
            min_y = min_y.min(point.y);
            max_y = max_y.max(point.y);
        }
        Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
    }

    pub fn is_identity(self) -> bool {
        self.is_identity_eps(1.0e-6)
    }

    pub fn is_identity_eps(self, eps: f32) -> bool {
        (self.m11 - 1.0).abs() <= eps
            && self.m12.abs() <= eps
            && self.m21.abs() <= eps
            && (self.m22 - 1.0).abs() <= eps
            && self.dx.abs() <= eps
            && self.dy.abs() <= eps
    }

    pub fn is_finite(self) -> bool {
        self.m11.is_finite()
            && self.m12.is_finite()
            && self.m21.is_finite()
            && self.m22.is_finite()
            && self.dx.is_finite()
            && self.dy.is_finite()
    }
}

/// Compare two floats with a small absolute epsilon, used across the crate for
/// geometry convergence checks.
pub(crate) fn approx_eq(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.0e-3
}
