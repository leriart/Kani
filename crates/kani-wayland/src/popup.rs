//! Pure xdg-positioner model and constraint solver.
//!
//! `xdg_positioner` lets clients describe the preferred anchor rect, anchor
//! point, gravity, offset and constraint adjustment bits.  The compositor
//! solves the final popup geometry against the available output/placement
//! bounds.  This module implements the same deterministic solution headlessly
//! so tests and session planning can verify popup placement without a
//! compositor.

/// Anchor point on the anchor rectangle (`xdg_positioner.set_anchor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u32)]
pub enum Anchor {
    #[default]
    None = 0,
    Top = 1,
    Bottom = 2,
    Left = 3,
    Right = 4,
    TopLeft = 5,
    BottomLeft = 6,
    TopRight = 7,
    BottomRight = 8,
}

impl Anchor {
    pub const ALL: [Anchor; 9] = [
        Anchor::None,
        Anchor::Top,
        Anchor::Bottom,
        Anchor::Left,
        Anchor::Right,
        Anchor::TopLeft,
        Anchor::BottomLeft,
        Anchor::TopRight,
        Anchor::BottomRight,
    ];

    pub const fn as_u32(self) -> u32 {
        self as u32
    }

    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Anchor::None),
            1 => Some(Anchor::Top),
            2 => Some(Anchor::Bottom),
            3 => Some(Anchor::Left),
            4 => Some(Anchor::Right),
            5 => Some(Anchor::TopLeft),
            6 => Some(Anchor::BottomLeft),
            7 => Some(Anchor::TopRight),
            8 => Some(Anchor::BottomRight),
            _ => None,
        }
    }

    pub const fn has_left(self) -> bool {
        matches!(
            self,
            Anchor::Left | Anchor::TopLeft | Anchor::BottomLeft
        )
    }

    pub const fn has_right(self) -> bool {
        matches!(
            self,
            Anchor::Right | Anchor::TopRight | Anchor::BottomRight
        )
    }

    pub const fn has_top(self) -> bool {
        matches!(
            self,
            Anchor::Top | Anchor::TopLeft | Anchor::TopRight
        )
    }

    pub const fn has_bottom(self) -> bool {
        matches!(
            self,
            Anchor::Bottom | Anchor::BottomLeft | Anchor::BottomRight
        )
    }
}

/// Popup gravity (`xdg_positioner.set_gravity`): the direction in which the
/// popup grows from the anchor point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u32)]
pub enum Gravity {
    #[default]
    None = 0,
    Top = 1,
    Bottom = 2,
    Left = 3,
    Right = 4,
    TopLeft = 5,
    BottomLeft = 6,
    TopRight = 7,
    BottomRight = 8,
}

impl Gravity {
    pub const ALL: [Gravity; 9] = [
        Gravity::None,
        Gravity::Top,
        Gravity::Bottom,
        Gravity::Left,
        Gravity::Right,
        Gravity::TopLeft,
        Gravity::BottomLeft,
        Gravity::TopRight,
        Gravity::BottomRight,
    ];

    pub const fn as_u32(self) -> u32 {
        self as u32
    }

    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Gravity::None),
            1 => Some(Gravity::Top),
            2 => Some(Gravity::Bottom),
            3 => Some(Gravity::Left),
            4 => Some(Gravity::Right),
            5 => Some(Gravity::TopLeft),
            6 => Some(Gravity::BottomLeft),
            7 => Some(Gravity::TopRight),
            8 => Some(Gravity::BottomRight),
            _ => None,
        }
    }

    /// True when the popup grows to the left of the anchor point.
    pub const fn grows_left(self) -> bool {
        matches!(self, Gravity::Left | Gravity::TopLeft | Gravity::BottomLeft)
    }

    /// True when the popup grows to the right of the anchor point.
    pub const fn grows_right(self) -> bool {
        matches!(self, Gravity::Right | Gravity::TopRight | Gravity::BottomRight)
    }

    /// True when the popup grows upwards from the anchor point.
    pub const fn grows_up(self) -> bool {
        matches!(self, Gravity::Top | Gravity::TopLeft | Gravity::TopRight)
    }

    /// True when the popup grows downwards from the anchor point.
    pub const fn grows_down(self) -> bool {
        matches!(self, Gravity::Bottom | Gravity::BottomLeft | Gravity::BottomRight)
    }

    /// Mirror the horizontal component (used by `FLIP_X`).
    pub const fn flip_x(self) -> Self {
        match self {
            Gravity::Left => Gravity::Right,
            Gravity::Right => Gravity::Left,
            Gravity::TopLeft => Gravity::TopRight,
            Gravity::TopRight => Gravity::TopLeft,
            Gravity::BottomLeft => Gravity::BottomRight,
            Gravity::BottomRight => Gravity::BottomLeft,
            other => other,
        }
    }

    /// Mirror the vertical component (used by `FLIP_Y`).
    pub const fn flip_y(self) -> Self {
        match self {
            Gravity::Top => Gravity::Bottom,
            Gravity::Bottom => Gravity::Top,
            Gravity::TopLeft => Gravity::BottomLeft,
            Gravity::BottomLeft => Gravity::TopLeft,
            Gravity::TopRight => Gravity::BottomRight,
            Gravity::BottomRight => Gravity::TopRight,
            other => other,
        }
    }
}

/// `xdg_positioner.constraint_adjustment` bitfield.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ConstraintAdjustment(u32);

impl ConstraintAdjustment {
    pub const NONE: Self = Self(0);
    pub const SLIDE_X: Self = Self(1 << 0);
    pub const SLIDE_Y: Self = Self(1 << 1);
    pub const FLIP_X: Self = Self(1 << 2);
    pub const FLIP_Y: Self = Self(1 << 3);
    pub const RESIZE_X: Self = Self(1 << 4);
    pub const RESIZE_Y: Self = Self(1 << 5);
    /// Slide + flip, which is what most menu popups request.
    pub const DEFAULT: Self = Self(1 | 2 | 4 | 8);
    /// Every adjustment including resize.
    pub const ALL: Self = Self(1 | 2 | 4 | 8 | 16 | 32);

    pub const fn from_bits(bits: u32) -> Option<Self> {
        if bits & !Self::ALL.0 == 0 {
            Some(Self(bits))
        } else {
            None
        }
    }

    pub const fn from_bits_truncate(bits: u32) -> Self {
        Self(bits & Self::ALL.0)
    }

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

impl std::ops::BitOr for ConstraintAdjustment {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        self.union(rhs)
    }
}

impl std::ops::BitOrAssign for ConstraintAdjustment {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl std::ops::BitAnd for ConstraintAdjustment {
    type Output = Self;
    fn bitand(self, rhs: Self) -> Self {
        self.intersection(rhs)
    }
}

/// Signed rectangle in compositor logical coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct PopupRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl PopupRect {
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn from_origin(width: u32, height: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    pub fn right(&self) -> i64 {
        self.x as i64 + self.width as i64
    }

    pub fn bottom(&self) -> i64 {
        self.y as i64 + self.height as i64
    }
}

/// Full xdg-positioner request description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Positioner {
    /// Desired popup surface size.
    pub size: (u32, u32),
    /// Anchor rect relative to the parent surface: `(x, y, width, height)`.
    pub anchor_rect: (i32, i32, u32, u32),
    /// Point on the anchor rect the popup is anchored to.
    pub anchor: Anchor,
    /// Direction in which the popup grows from the anchor point.
    pub gravity: Gravity,
    /// Offset added to the resolved geometry before constraints.
    pub offset: (i32, i32),
    /// Constraint adjustment policy.
    pub constraint_adjustment: ConstraintAdjustment,
    /// True for popups that should be repositioned when the parent resizes.
    pub reactive: bool,
    /// Optional parent surface size, used by `xdg_positioner.set_parent_size`.
    pub parent_size: Option<(u32, u32)>,
    /// Optional parent configure serial, used by v3 positioners.
    pub parent_configure: Option<u32>,
}

impl Default for Positioner {
    fn default() -> Self {
        Self {
            size: (0, 0),
            anchor_rect: (0, 0, 0, 0),
            anchor: Anchor::None,
            gravity: Gravity::None,
            offset: (0, 0),
            constraint_adjustment: ConstraintAdjustment::DEFAULT,
            reactive: false,
            parent_size: None,
            parent_configure: None,
        }
    }
}

impl Positioner {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            size: (width, height),
            ..Self::default()
        }
    }

    pub fn with_size(mut self, width: u32, height: u32) -> Self {
        self.size = (width, height);
        self
    }

    pub fn with_anchor_rect(mut self, x: i32, y: i32, width: u32, height: u32) -> Self {
        self.anchor_rect = (x, y, width, height);
        self
    }

    pub fn with_anchor(mut self, anchor: Anchor) -> Self {
        self.anchor = anchor;
        self
    }

    pub fn with_gravity(mut self, gravity: Gravity) -> Self {
        self.gravity = gravity;
        self
    }

    pub fn with_offset(mut self, x: i32, y: i32) -> Self {
        self.offset = (x, y);
        self
    }

    pub fn with_constraint_adjustment(mut self, adjustment: ConstraintAdjustment) -> Self {
        self.constraint_adjustment = adjustment;
        self
    }

    pub fn with_reactive(mut self, reactive: bool) -> Self {
        self.reactive = reactive;
        self
    }

    pub fn with_parent_size(mut self, width: u32, height: u32) -> Self {
        self.parent_size = Some((width, height));
        self
    }

    pub fn with_parent_configure(mut self, serial: u32) -> Self {
        self.parent_configure = Some(serial);
        self
    }

    fn anchor_point(&self) -> (i64, i64) {
        let (ax, ay, aw, ah) = self.anchor_rect;
        let ax = ax as i64;
        let ay = ay as i64;
        let aw = aw as i64;
        let ah = ah as i64;
        let x = if self.anchor.has_left() {
            ax
        } else if self.anchor.has_right() {
            ax + aw
        } else {
            ax + aw / 2
        };
        let y = if self.anchor.has_top() {
            ay
        } else if self.anchor.has_bottom() {
            ay + ah
        } else {
            ay + ah / 2
        };
        (x, y)
    }

    fn place(
        &self,
        gravity: Gravity,
        width: u32,
        height: u32,
    ) -> (i64, i64) {
        let (anchor_x, anchor_y) = self.anchor_point();
        let w = width as i64;
        let h = height as i64;
        let x = if gravity.grows_left() {
            anchor_x - w
        } else if gravity.grows_right() {
            anchor_x
        } else {
            anchor_x - w / 2
        };
        let y = if gravity.grows_up() {
            anchor_y - h
        } else if gravity.grows_down() {
            anchor_y
        } else {
            anchor_y - h / 2
        };
        (
            x.saturating_add(self.offset.0 as i64),
            y.saturating_add(self.offset.1 as i64),
        )
    }

    /// Resolve the popup geometry against `bounds`.
    ///
    /// Adjustment order follows the protocol: flip is attempted first, then
    /// slide, then resize.  When the corresponding adjustment bit is not set
    /// the offending axis is left untouched, mirroring xdg-positioner
    /// semantics.
    pub fn resolve(&self, bounds: PopupRect) -> ConstraintSolution {
        let width = self.size.0;
        let height = self.size.1;
        let (mut x, mut y) = self.place(self.gravity, width, height);

        let min_x = bounds.x as i64;
        let max_x = bounds.right();
        let min_y = bounds.y as i64;
        let max_y = bounds.bottom();

        let fits_x = |x: i64, w: u32| x >= min_x && x + w as i64 <= max_x;
        let fits_y = |y: i64, h: u32| y >= min_y && y + h as i64 <= max_y;

        let mut flipped_x = false;
        let mut flipped_y = false;
        let mut slid_x = false;
        let mut slid_y = false;
        let mut resized_x = false;
        let mut resized_y = false;
        let mut out_width = width;
        let mut out_height = height;

        // Horizontal constraints.
        if !fits_x(x, out_width) {
            if self.constraint_adjustment.contains(ConstraintAdjustment::FLIP_X) {
                let flipped_gravity = self.gravity.flip_x();
                let (alt_x, _) = self.place(flipped_gravity, out_width, out_height);
                if flipped_gravity != self.gravity && fits_x(alt_x, out_width) {
                    x = alt_x;
                    flipped_x = true;
                }
            }
            if !fits_x(x, out_width) && self.constraint_adjustment.contains(ConstraintAdjustment::SLIDE_X) {
                let max_pos = (max_x - out_width as i64).max(min_x);
                let slid = x.clamp(min_x, max_pos);
                if slid != x {
                    x = slid;
                    slid_x = true;
                }
            }
            if !fits_x(x, out_width) && self.constraint_adjustment.contains(ConstraintAdjustment::RESIZE_X) {
                let start = x.max(min_x);
                let available = (max_x - start).max(0) as u32;
                let new_width = out_width.min(available);
                if new_width != out_width {
                    x = start;
                    out_width = new_width;
                    resized_x = true;
                }
            }
        }

        // Vertical constraints.
        if !fits_y(y, out_height) {
            if self.constraint_adjustment.contains(ConstraintAdjustment::FLIP_Y) {
                let flipped_gravity = self.gravity.flip_y();
                let (_, alt_y) = self.place(flipped_gravity, out_width, out_height);
                if flipped_gravity != self.gravity && fits_y(alt_y, out_height) {
                    y = alt_y;
                    flipped_y = true;
                }
            }
            if !fits_y(y, out_height) && self.constraint_adjustment.contains(ConstraintAdjustment::SLIDE_Y) {
                let max_pos = (max_y - out_height as i64).max(min_y);
                let slid = y.clamp(min_y, max_pos);
                if slid != y {
                    y = slid;
                    slid_y = true;
                }
            }
            if !fits_y(y, out_height) && self.constraint_adjustment.contains(ConstraintAdjustment::RESIZE_Y) {
                let start = y.max(min_y);
                let available = (max_y - start).max(0) as u32;
                let new_height = out_height.min(available);
                if new_height != out_height {
                    y = start;
                    out_height = new_height;
                    resized_y = true;
                }
            }
        }

        ConstraintSolution {
            geometry: PopupGeometry {
                x: clamp_i64_to_i32(x),
                y: clamp_i64_to_i32(y),
                width: out_width,
                height: out_height,
            },
            flipped_x,
            flipped_y,
            slid_x,
            slid_y,
            resized_x,
            resized_y,
        }
    }
}

fn clamp_i64_to_i32(value: i64) -> i32 {
    value.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// Final popup geometry in parent/surface-local coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PopupGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl PopupGeometry {
    pub const fn rect(&self) -> (i32, i32, u32, u32) {
        (self.x, self.y, self.width, self.height)
    }

    pub const fn right(&self) -> i64 {
        self.x as i64 + self.width as i64
    }

    pub const fn bottom(&self) -> i64 {
        self.y as i64 + self.height as i64
    }
}

/// Result of solving a [`Positioner`] against placement bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConstraintSolution {
    pub geometry: PopupGeometry,
    pub flipped_x: bool,
    pub flipped_y: bool,
    pub slid_x: bool,
    pub slid_y: bool,
    pub resized_x: bool,
    pub resized_y: bool,
}

impl ConstraintSolution {
    /// True when any flip/slide/resize adjustment was applied.
    pub const fn adjusted(&self) -> bool {
        self.flipped_x
            || self.flipped_y
            || self.slid_x
            || self.slid_y
            || self.resized_x
            || self.resized_y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchor_and_gravity_resolve_basic_offsets() {
        // Anchor bottom-left of a 100x40 parent, grow bottom-right with an
        // offset: popup starts at the anchor point plus offset.
        let pos = Positioner::new(200, 120)
            .with_anchor_rect(0, 0, 100, 40)
            .with_anchor(Anchor::BottomLeft)
            .with_gravity(Gravity::BottomRight)
            .with_offset(4, 2);
        let sol = pos.resolve(PopupRect::from_origin(1920, 1080));
        assert_eq!(
            sol.geometry,
            PopupGeometry {
                x: 4,
                y: 42,
                width: 200,
                height: 120
            }
        );
        assert!(!sol.adjusted());

        // Center anchor with no gravity centers the popup.
        let centered = Positioner::new(100, 80)
            .with_anchor_rect(10, 20, 40, 20)
            .with_anchor(Anchor::None)
            .with_gravity(Gravity::None)
            .with_constraint_adjustment(ConstraintAdjustment::NONE);
        let sol = centered.resolve(PopupRect::from_origin(800, 600));
        assert_eq!((sol.geometry.x, sol.geometry.y), (30 - 50, 30 - 40));

        // Growing left/up places the popup before the anchor point.
        let left_up = Positioner::new(100, 80)
            .with_anchor_rect(50, 60, 10, 10)
            .with_anchor(Anchor::TopLeft)
            .with_gravity(Gravity::TopLeft)
            .with_constraint_adjustment(ConstraintAdjustment::NONE);
        let sol = left_up.resolve(PopupRect::from_origin(800, 600));
        assert_eq!((sol.geometry.x, sol.geometry.y), (50 - 100, 60 - 80));
    }

    #[test]
    fn flip_prefers_opposite_side_when_overflowing() {
        // Anchor near right edge, growing right: flip to left.
        let pos = Positioner::new(200, 100)
            .with_anchor_rect(700, 100, 100, 30)
            .with_anchor(Anchor::BottomRight)
            .with_gravity(Gravity::BottomRight)
            .with_constraint_adjustment(ConstraintAdjustment::FLIP_X);
        let sol = pos.resolve(PopupRect::from_origin(800, 600));
        assert!(sol.flipped_x);
        assert!(!sol.slid_x);
        // Anchor point is the right edge of the rect (800); flipped popup
        // grows left from there.
        assert_eq!(sol.geometry.x, 800 - 200);
        assert_eq!(sol.geometry.y, 130);

        // Anchor near bottom edge, growing down: flip up.
        let bottom = Positioner::new(200, 100)
            .with_anchor_rect(100, 550, 50, 50)
            .with_anchor(Anchor::BottomLeft)
            .with_gravity(Gravity::BottomRight)
            .with_constraint_adjustment(ConstraintAdjustment::FLIP_Y);
        let sol = bottom.resolve(PopupRect::from_origin(800, 600));
        assert!(sol.flipped_y);
        assert_eq!(sol.geometry.y, 600 - 100);
    }

    #[test]
    fn slide_keeps_popup_inside_bounds() {
        let pos = Positioner::new(200, 100)
            .with_anchor_rect(650, 540, 100, 50)
            .with_anchor(Anchor::BottomRight)
            .with_gravity(Gravity::BottomRight)
            .with_constraint_adjustment(
                ConstraintAdjustment::SLIDE_X | ConstraintAdjustment::SLIDE_Y,
            );
        let sol = pos.resolve(PopupRect::from_origin(800, 600));
        assert!(sol.slid_x && sol.slid_y);
        assert!(!sol.flipped_x && !sol.flipped_y);
        assert_eq!(sol.geometry.x, 600);
        assert_eq!(sol.geometry.y, 500);
        assert!(sol.geometry.right() <= 800);
        assert!(sol.geometry.bottom() <= 600);

        // Sliding also respects non-zero bounds origins.
        let bounds = PopupRect::new(100, 50, 500, 400);
        let sol = pos.resolve(bounds);
        assert!(sol.geometry.x >= 100 && sol.geometry.right() <= 600);
        assert!(sol.geometry.y >= 50 && sol.geometry.bottom() <= 450);
    }

    #[test]
    fn resize_shrinks_popup_to_available_space() {
        let pos = Positioner::new(300, 300)
            .with_anchor_rect(700, 500, 20, 20)
            .with_anchor(Anchor::BottomRight)
            .with_gravity(Gravity::BottomRight)
            .with_constraint_adjustment(
                ConstraintAdjustment::RESIZE_X | ConstraintAdjustment::RESIZE_Y,
            );
        let sol = pos.resolve(PopupRect::from_origin(800, 600));
        assert!(sol.resized_x && sol.resized_y);
        assert_eq!(sol.geometry.x, 720);
        assert_eq!(sol.geometry.y, 520);
        assert_eq!((sol.geometry.width, sol.geometry.height), (80, 80));
        assert!(sol.geometry.right() <= 800);
        assert!(sol.geometry.bottom() <= 600);
    }

    #[test]
    fn combined_flip_slide_resize_and_no_adjustment() {
        // Too large for either side after flip, then slide/resize.
        let pos = Positioner::new(200, 100)
            .with_anchor_rect(750, 580, 50, 20)
            .with_anchor(Anchor::BottomRight)
            .with_gravity(Gravity::BottomRight)
            .with_constraint_adjustment(ConstraintAdjustment::ALL);
        let sol = pos.resolve(PopupRect::from_origin(800, 600));
        // Anchor point is the right/bottom corner (800, 600); flipping
        // grows left/up from there into bounds.
        assert!(sol.flipped_x);
        assert_eq!(sol.geometry.x, 600);
        assert!(sol.flipped_y);
        assert_eq!(sol.geometry.y, 500);

        // With no adjustment bits the preferred geometry is preserved.
        let raw = Positioner::new(200, 100)
            .with_anchor_rect(700, 550, 50, 50)
            .with_anchor(Anchor::BottomRight)
            .with_gravity(Gravity::BottomRight)
            .with_constraint_adjustment(ConstraintAdjustment::NONE);
        let sol = raw.resolve(PopupRect::from_origin(800, 600));
        assert_eq!(sol.geometry.x, 750);
        assert_eq!(sol.geometry.y, 600);
        assert!(!sol.adjusted());
    }

    #[test]
    fn anchor_gravity_wire_values_round_trip() {
        for anchor in Anchor::ALL {
            assert_eq!(Anchor::from_u32(anchor.as_u32()), Some(anchor));
        }
        for gravity in Gravity::ALL {
            assert_eq!(Gravity::from_u32(gravity.as_u32()), Some(gravity));
        }
        assert_eq!(Anchor::from_u32(9), None);
        assert_eq!(Gravity::from_u32(9), None);
        assert_eq!(ConstraintAdjustment::from_bits(0x3f), Some(ConstraintAdjustment::ALL));
        assert_eq!(ConstraintAdjustment::from_bits(0x40), None);
        assert!(ConstraintAdjustment::ALL.contains(ConstraintAdjustment::RESIZE_Y));
        assert_eq!(
            ConstraintAdjustment::SLIDE_X | ConstraintAdjustment::FLIP_Y,
            ConstraintAdjustment(0b1001)
        );
    }
}
