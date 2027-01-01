//! Pure input-region / mask model.
//!
//! Wayland surfaces receive pointer input only inside their input region
//! (`wl_surface.set_input_region`).  Shell components use an empty region for
//! click-through backgrounds and rounded masks for panels/docks.  The model
//! here is independent from `wl_region` so it can be tested headlessly and
//! translated to protocol requests by the client.

use crate::spec::NamespaceClass;

/// Axis-aligned rectangle in surface-local logical coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    pub const fn contains(self, x: i32, y: i32) -> bool {
        !self.is_empty()
            && x >= self.x
            && y >= self.y
            && x < self.x + self.width
            && y < self.y + self.height
    }

    pub const fn area(self) -> i64 {
        if self.is_empty() {
            0
        } else {
            self.width as i64 * self.height as i64
        }
    }
}

/// Input region of a surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputRegion {
    /// Entire surface accepts input (setting a NULL input region).
    Full,
    /// No input at all (empty `wl_region`), i.e. click-through.
    Empty,
    /// Union of rectangles.
    Rects(Vec<Rect>),
}

impl InputRegion {
    /// Build a region from explicit rectangles, dropping empty ones.
    pub fn from_rects(rects: impl IntoIterator<Item = Rect>) -> Self {
        let rects: Vec<Rect> = rects.into_iter().filter(|r| !r.is_empty()).collect();
        if rects.is_empty() {
            InputRegion::Empty
        } else {
            InputRegion::Rects(rects)
        }
    }

    /// Default input region for a namespace class and logical surface size.
    pub fn for_namespace(class: NamespaceClass, width: u32, height: u32) -> Self {
        if class.click_through_by_default() || width == 0 || height == 0 {
            InputRegion::Empty
        } else {
            InputRegion::Full
        }
    }

    /// Mask with rounded corners, decomposed into horizontal rectangle strips.
    ///
    /// Pixels outside the rounded rectangle are excluded from input, which is
    /// how KWin-style panels avoid stealing clicks in their transparent
    /// corners.  A zero radius yields [`InputRegion::Full`].
    pub fn rounded_rect(width: u32, height: u32, radius: u32) -> Self {
        if width == 0 || height == 0 {
            return InputRegion::Empty;
        }
        let max_radius = width.min(height) / 2;
        let radius = radius.min(max_radius);
        if radius == 0 {
            return InputRegion::Full;
        }

        // For each row compute the horizontal inset required by the circular
        // corner mask using pixel centres on a doubled integer grid.
        let w = width as i64;
        let h = height as i64;
        let r = radius as i64;
        let r2 = 4 * r * r;
        let mut rows: Vec<i64> = Vec::with_capacity(height as usize);
        for y in 0..h {
            let dy = if y < r {
                (2 * y + 1) - 2 * r
            } else if y >= h - r {
                (2 * (h - 1 - y) + 1) - 2 * r
            } else {
                0
            };
            let mut inset = 0i64;
            if dy != 0 || (y < r || y >= h - r) {
                // Find the smallest x in the corner whose pixel centre lies
                // inside the circle.
                let mut found = r;
                for x in 0..r {
                    let dx = (2 * x + 1) - 2 * r;
                    if dx * dx + dy * dy <= r2 {
                        found = x;
                        break;
                    }
                }
                inset = found;
            }
            rows.push(inset);
        }

        let mut rects = Vec::new();
        let mut y = 0usize;
        while y < rows.len() {
            let inset = rows[y];
            let mut end = y + 1;
            while end < rows.len() && rows[end] == inset {
                end += 1;
            }
            let row_width = w - 2 * inset;
            if row_width > 0 {
                rects.push(Rect::new(
                    inset as i32,
                    y as i32,
                    row_width as i32,
                    (end - y) as i32,
                ));
            }
            y = end;
        }
        if rects.len() == 1
            && rects[0] == Rect::new(0, 0, width as i32, height as i32)
        {
            InputRegion::Full
        } else {
            InputRegion::from_rects(rects)
        }
    }

    /// Whether a point is inside the region.
    pub fn contains(&self, x: i32, y: i32) -> bool {
        match self {
            InputRegion::Full => true,
            InputRegion::Empty => false,
            InputRegion::Rects(rects) => rects.iter().any(|r| r.contains(x, y)),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            InputRegion::Empty => true,
            InputRegion::Rects(rects) => rects.is_empty(),
            InputRegion::Full => false,
        }
    }

    /// Rects making up the region; `Full` and `Empty` expose no explicit rects.
    pub fn rects(&self) -> &[Rect] {
        match self {
            InputRegion::Rects(rects) => rects,
            _ => &[],
        }
    }

    /// True when the region covers the whole `width` x `height` surface.
    pub fn is_full(&self, width: u32, height: u32) -> bool {
        match self {
            InputRegion::Full => true,
            InputRegion::Empty => width == 0 || height == 0,
            InputRegion::Rects(rects) => {
                rects.len() == 1
                    && rects[0]
                        == Rect::new(0, 0, width as i32, height as i32)
            }
        }
    }

    /// Union with another region (within `bounds` when provided).
    pub fn union(&self, other: &InputRegion) -> InputRegion {
        match (self, other) {
            (InputRegion::Full, _) | (_, InputRegion::Full) => InputRegion::Full,
            (InputRegion::Empty, r) | (r, InputRegion::Empty) => r.clone(),
            (InputRegion::Rects(a), InputRegion::Rects(b)) => {
                let mut rects = a.clone();
                rects.extend(b.iter().copied());
                InputRegion::from_rects(rects)
            }
        }
    }

    /// Translate every rectangle by `(dx, dy)`.
    pub fn translated(&self, dx: i32, dy: i32) -> InputRegion {
        match self {
            InputRegion::Full => InputRegion::Full,
            InputRegion::Empty => InputRegion::Empty,
            InputRegion::Rects(rects) => InputRegion::from_rects(rects.iter().map(|r| {
                Rect::new(r.x.saturating_add(dx), r.y.saturating_add(dy), r.width, r.height)
            })),
        }
    }

    /// Scale rectangle coordinates/sizes by a logical-to-logical factor.
    pub fn scaled(&self, factor: f64) -> InputRegion {
        if !factor.is_finite() || factor <= 0.0 {
            return InputRegion::Empty;
        }
        match self {
            InputRegion::Full => InputRegion::Full,
            InputRegion::Empty => InputRegion::Empty,
            InputRegion::Rects(rects) => InputRegion::from_rects(rects.iter().map(|r| {
                let x = (r.x as f64 * factor).round() as i32;
                let y = (r.y as f64 * factor).round() as i32;
                let w = (r.width as f64 * factor).round().max(1.0) as i32;
                let h = (r.height as f64 * factor).round().max(1.0) as i32;
                Rect::new(x, y, w, h)
            })),
        }
    }

    /// Clip to the surface bounds `width` x `height`.
    pub fn clipped(&self, width: u32, height: u32) -> InputRegion {
        if width == 0 || height == 0 {
            return InputRegion::Empty;
        }
        match self {
            InputRegion::Full => InputRegion::Full,
            InputRegion::Empty => InputRegion::Empty,
            InputRegion::Rects(rects) => {
                let mut clipped = Vec::new();
                for r in rects {
                    let x0 = r.x.max(0);
                    let y0 = r.y.max(0);
                    let x1 = (r.x.saturating_add(r.width)).min(width as i32);
                    let y1 = (r.y.saturating_add(r.height)).min(height as i32);
                    if x1 > x0 && y1 > y0 {
                        clipped.push(Rect::new(x0, y0, x1 - x0, y1 - y0));
                    }
                }
                InputRegion::from_rects(clipped)
            }
        }
    }

    /// Bounding box `(x, y, width, height)` of explicit rects.
    pub fn bounds(&self) -> Option<Rect> {
        let rects = self.rects();
        let first = rects.first()?;
        let mut min_x = first.x;
        let mut min_y = first.y;
        let mut max_x = first.x + first.width;
        let mut max_y = first.y + first.height;
        for r in rects.iter().skip(1) {
            min_x = min_x.min(r.x);
            min_y = min_y.min(r.y);
            max_x = max_x.max(r.x + r.width);
            max_y = max_y.max(r.y + r.height);
        }
        Some(Rect::new(min_x, min_y, max_x - min_x, max_y - min_y))
    }

    /// Point hit test with an offset parent origin.
    pub fn contains_rect(&self, rect: Rect) -> bool {
        match self {
            InputRegion::Full => true,
            InputRegion::Empty => false,
            InputRegion::Rects(_) => {
                // A rectangle is contained when its centre is inside for
                // axis-aligned masks; empty rectangles are never contained.
                !rect.is_empty() && self.contains(rect.x + rect.width / 2, rect.y + rect.height / 2)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namespace_defaults_for_click_through() {
        assert_eq!(
            InputRegion::for_namespace(NamespaceClass::Wallpaper, 1920, 1080),
            InputRegion::Empty
        );
        assert_eq!(
            InputRegion::for_namespace(NamespaceClass::Panel, 1920, 32),
            InputRegion::Full
        );
        assert_eq!(
            InputRegion::for_namespace(NamespaceClass::Dock, 1920, 48),
            InputRegion::Full
        );
        assert_eq!(
            InputRegion::for_namespace(NamespaceClass::Panel, 0, 32),
            InputRegion::Empty
        );
    }

    #[test]
    fn rounded_mask_excludes_only_transparent_corners() {
        let region = InputRegion::rounded_rect(100, 100, 12);
        assert!(matches!(region, InputRegion::Rects(_)));
        // Center and edge midpoints are inside.
        assert!(region.contains(50, 50));
        assert!(region.contains(50, 0));
        assert!(region.contains(0, 50));
        // Extreme corners are outside.
        assert!(!region.contains(0, 0));
        assert!(!region.contains(99, 0));
        assert!(!region.contains(0, 99));
        assert!(!region.contains(99, 99));
        // Rows merge into strips rather than one rect per row.
        assert!(region.rects().len() < 100);
        // Every rect stays inside the surface bounds.
        for r in region.rects() {
            assert!(r.x >= 0 && r.y >= 0 && r.x + r.width <= 100 && r.y + r.height <= 100);
        }
    }

    #[test]
    fn zero_and_tiny_radii() {
        assert_eq!(InputRegion::rounded_rect(100, 40, 0), InputRegion::Full);
        // Radius is clamped to half the smallest dimension and still leaves
        // the centre clickable.
        let region = InputRegion::rounded_rect(4, 4, 100);
        assert!(region.contains(2, 2));
        assert_eq!(InputRegion::rounded_rect(0, 10, 4), InputRegion::Empty);
    }

    #[test]
    fn rect_region_queries() {
        let region = InputRegion::from_rects([Rect::new(0, 0, 10, 10), Rect::new(20, 0, 5, 5)]);
        assert!(region.contains(5, 5));
        assert!(region.contains(22, 2));
        assert!(!region.contains(15, 5));
        assert!(!region.is_empty());
        assert_eq!(region.rects().len(), 2);
        assert!(InputRegion::from_rects([]).is_empty());
    }
}
