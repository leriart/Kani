// SPDX-License-Identifier: AGPL-3.0-only
//! Simple headless calculators for `Flickable` viewport/clamping and
//! `ListView` virtualized layout.

use crate::geometry::{Point, Rect};

/// Scroll orientation shared by list/flickable calculators.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Orientation {
    #[default]
    Vertical,
    Horizontal,
}

/// Viewport/content state of a `Flickable` (without momentum physics).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FlickableState {
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub content_width: f32,
    pub content_height: f32,
    /// Origin of the visible content in content coordinates.
    pub content_x: f32,
    pub content_y: f32,
}

impl FlickableState {
    pub fn new(viewport_width: f32, viewport_height: f32) -> Self {
        Self {
            viewport_width: viewport_width.max(0.0),
            viewport_height: viewport_height.max(0.0),
            content_width: 0.0,
            content_height: 0.0,
            content_x: 0.0,
            content_y: 0.0,
        }
    }

    pub fn set_viewport(&mut self, width: f32, height: f32) {
        self.viewport_width = width.max(0.0);
        self.viewport_height = height.max(0.0);
        self.clamp();
    }

    pub fn set_content_size(&mut self, width: f32, height: f32) {
        self.content_width = width.max(0.0);
        self.content_height = height.max(0.0);
        self.clamp();
    }

    pub fn max_content_x(&self) -> f32 {
        (self.content_width - self.viewport_width).max(0.0)
    }

    pub fn max_content_y(&self) -> f32 {
        (self.content_height - self.viewport_height).max(0.0)
    }

    pub fn clamp(&mut self) {
        self.content_x = self.content_x.clamp(0.0, self.max_content_x());
        self.content_y = self.content_y.clamp(0.0, self.max_content_y());
    }

    pub fn set_content_position(&mut self, x: f32, y: f32) {
        self.content_x = x;
        self.content_y = y;
        self.clamp();
    }

    /// Flick by `(dx, dy)`: positive values move content toward the origin
    /// (dragging left/up reveals content to the right/bottom), matching the
    /// QML `contentX -= delta` convention.
    pub fn flick_by(&mut self, dx: f32, dy: f32) {
        self.content_x -= dx;
        self.content_y -= dy;
        self.clamp();
    }

    pub fn at_x_beginning(&self) -> bool {
        self.content_x <= 0.0
    }

    pub fn at_x_end(&self) -> bool {
        self.content_x >= self.max_content_x() - 1.0e-3
    }

    pub fn at_y_beginning(&self) -> bool {
        self.content_y <= 0.0
    }

    pub fn at_y_end(&self) -> bool {
        self.content_y >= self.max_content_y() - 1.0e-3
    }

    /// Visible rectangle in content coordinates.
    pub fn visible_content_rect(&self) -> Rect {
        Rect::new(
            self.content_x,
            self.content_y,
            self.viewport_width.min(self.content_width),
            self.viewport_height,
        )
    }

    /// Origin offset applied to the content item.
    pub fn content_item_origin(&self) -> Point {
        Point::new(-self.content_x, -self.content_y)
    }
}

/// Where to place an item when calling [`ListViewLayout::scroll_to_index`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollPosition {
    #[default]
    Start,
    Center,
    End,
    /// Only scroll if the item is not fully visible.
    Visible,
}

/// Virtualized linear list layout (`ListView` in vertical or horizontal mode).
#[derive(Clone, Debug, PartialEq)]
pub struct ListViewLayout {
    pub orientation: Orientation,
    pub count: usize,
    pub delegate_extent: f32,
    pub delegate_cross_extent: f32,
    pub viewport_extent: f32,
    pub viewport_cross_extent: f32,
    pub spacing: f32,
    pub content_offset: f32,
    /// Extra extent kept loaded before/after the viewport (cacheBuffer).
    pub cache_buffer: f32,
}

impl ListViewLayout {
    pub fn new(orientation: Orientation) -> Self {
        Self {
            orientation,
            count: 0,
            delegate_extent: 0.0,
            delegate_cross_extent: 0.0,
            viewport_extent: 0.0,
            viewport_cross_extent: 0.0,
            spacing: 0.0,
            content_offset: 0.0,
            cache_buffer: 0.0,
        }
    }

    pub fn vertical(count: usize, delegate_height: f32, viewport_height: f32, viewport_width: f32) -> Self {
        Self {
            orientation: Orientation::Vertical,
            count,
            delegate_extent: delegate_height.max(0.0),
            delegate_cross_extent: viewport_width.max(0.0),
            viewport_extent: viewport_height.max(0.0),
            viewport_cross_extent: viewport_width.max(0.0),
            spacing: 0.0,
            content_offset: 0.0,
            cache_buffer: 0.0,
        }
    }

    pub fn horizontal(count: usize, delegate_width: f32, viewport_width: f32, viewport_height: f32) -> Self {
        Self {
            orientation: Orientation::Horizontal,
            count,
            delegate_extent: delegate_width.max(0.0),
            delegate_cross_extent: viewport_height.max(0.0),
            viewport_extent: viewport_width.max(0.0),
            viewport_cross_extent: viewport_height.max(0.0),
            spacing: 0.0,
            content_offset: 0.0,
            cache_buffer: 0.0,
        }
    }

    pub fn stride(&self) -> f32 {
        self.delegate_extent + self.spacing
    }

    /// Total content extent along the main axis.
    pub fn content_extent(&self) -> f32 {
        if self.count == 0 {
            0.0
        } else {
            self.count as f32 * self.delegate_extent + (self.count - 1) as f32 * self.spacing
        }
    }

    pub fn max_content_offset(&self) -> f32 {
        (self.content_extent() - self.viewport_extent).max(0.0)
    }

    pub fn set_content_offset(&mut self, offset: f32) {
        self.content_offset = offset.clamp(0.0, self.max_content_offset());
    }

    pub fn flick_by(&mut self, delta: f32) {
        self.set_content_offset(self.content_offset - delta);
    }

    /// Start of item `index` in content coordinates.
    pub fn item_start(&self, index: usize) -> f32 {
        index as f32 * self.stride()
    }

    /// Item rectangle in viewport coordinates (item-space, scrolled).
    pub fn item_rect(&self, index: usize) -> Rect {
        let start = self.item_start(index) - self.content_offset;
        match self.orientation {
            Orientation::Vertical => Rect::new(
                0.0,
                start,
                self.viewport_cross_extent,
                self.delegate_extent,
            ),
            Orientation::Horizontal => Rect::new(
                start,
                0.0,
                self.delegate_extent,
                self.viewport_cross_extent,
            ),
        }
    }

    /// Rect item in content coordinates (unscrolled).
    pub fn item_content_rect(&self, index: usize) -> Rect {
        let start = self.item_start(index);
        match self.orientation {
            Orientation::Vertical => Rect::new(
                0.0,
                start,
                self.viewport_cross_extent,
                self.delegate_extent,
            ),
            Orientation::Horizontal => Rect::new(
                start,
                0.0,
                self.delegate_extent,
                self.viewport_cross_extent,
            ),
        }
    }

    /// Inclusive range of indices intersecting the viewport expanded by
    /// `cache_buffer`.
    pub fn visible_range(&self) -> Option<(usize, usize)> {
        if self.count == 0 {
            return None;
        }
        let start = (self.content_offset - self.cache_buffer).max(0.0);
        let end = self.content_offset + self.viewport_extent + self.cache_buffer;
        // First index whose item end is > start.
        let mut lo = 0usize;
        let mut hi = self.count;
        while lo < hi {
            let mid = (lo + hi) / 2;
            let item_end = self.item_start(mid) + self.delegate_extent;
            if item_end <= start + 1.0e-3 {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo >= self.count {
            return None;
        }
        // Last index whose start is < end.
        let mut a = lo;
        let mut b = self.count;
        while a < b {
            let mid = (a + b) / 2;
            if self.item_start(mid) < end - 1.0e-3 {
                a = mid + 1;
            } else {
                b = mid;
            }
        }
        let last = a.saturating_sub(1);
        if last < lo || self.item_start(lo) >= end - 1.0e-3 {
            None
        } else {
            Some((lo, last))
        }
    }

    /// Index of the item containing a viewport-space main-axis coordinate.
    pub fn index_at(&self, viewport_pos: f32) -> Option<usize> {
        if self.count == 0 || self.delegate_extent <= 0.0 {
            return None;
        }
        if viewport_pos < 0.0 || viewport_pos >= self.viewport_extent {
            return None;
        }
        let content_pos = viewport_pos + self.content_offset;
        let stride = self.stride();
        let index = (content_pos / stride).floor() as usize;
        if index >= self.count {
            return None;
        }
        let within = content_pos - self.item_start(index);
        if within <= self.delegate_extent + 1.0e-3 {
            Some(index)
        } else {
            None
        }
    }

    /// Scroll so that `index` is positioned according to `position`; returns
    /// the resulting content offset.
    pub fn scroll_to_index(&mut self, index: usize, position: ScrollPosition) -> f32 {
        if self.count == 0 {
            self.content_offset = 0.0;
            return 0.0;
        }
        let index = index.min(self.count - 1);
        let start = self.item_start(index);
        let end = start + self.delegate_extent;
        let target = match position {
            ScrollPosition::Start => start,
            ScrollPosition::Center => start + self.delegate_extent * 0.5 - self.viewport_extent * 0.5,
            ScrollPosition::End => end - self.viewport_extent,
            ScrollPosition::Visible => {
                if start < self.content_offset {
                    start
                } else if end > self.content_offset + self.viewport_extent {
                    end - self.viewport_extent
                } else {
                    self.content_offset
                }
            }
        };
        self.set_content_offset(target);
        self.content_offset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flickable_clamps_and_reports_visibility() {
        let mut f = FlickableState::new(200.0, 150.0);
        f.set_content_size(600.0, 450.0);
        assert_eq!(f.max_content_x(), 400.0);
        assert_eq!(f.max_content_y(), 300.0);
        assert!(f.at_x_beginning() && f.at_y_beginning());
        f.flick_by(-50.0, -20.0);
        assert_eq!(f.content_x, 50.0);
        assert_eq!(f.content_y, 20.0);
        f.set_content_position(1000.0, 1000.0);
        assert_eq!(f.content_x, 400.0);
        assert_eq!(f.content_y, 300.0);
        assert!(f.at_x_end() && f.at_y_end());
        assert_eq!(f.content_item_origin(), Point::new(-400.0, -300.0));
        let visible = f.visible_content_rect();
        assert_eq!(visible.x, 400.0);
        assert_eq!(visible.width, 200.0);
        // Shrinking content clamps the offset.
        f.set_content_size(100.0, 100.0);
        assert_eq!(f.content_x, 0.0);
        assert_eq!(f.content_y, 0.0);
        f.set_viewport(250.0, 100.0);
        assert_eq!(f.content_x, 0.0);
    }

    #[test]
    fn list_view_vertical_layout_rects_and_visible_range() {
        let mut list = ListViewLayout::vertical(10, 50.0, 200.0, 300.0);
        list.spacing = 10.0;
        assert_eq!(list.stride(), 60.0);
        assert_eq!(list.content_extent(), 10.0 * 50.0 + 9.0 * 10.0);
        assert_eq!(list.item_rect(0), Rect::new(0.0, 0.0, 300.0, 50.0));
        assert_eq!(list.item_rect(2), Rect::new(0.0, 120.0, 300.0, 50.0));
        list.set_content_offset(100.0);
        assert_eq!(list.item_rect(0), Rect::new(0.0, -100.0, 300.0, 50.0));
        assert_eq!(list.item_rect(2), Rect::new(0.0, 20.0, 300.0, 50.0));
        assert_eq!(list.visible_range(), Some((1, 4)));
        assert_eq!(list.index_at(25.0), Some(2)); // content pos 125 in item 2 (120..170)
        // Content position 295 falls in the spacing after item 4 (240..290).
        assert_eq!(list.index_at(195.0), None);
    }

    #[test]
    fn list_view_scroll_modes_and_horizontal() {
        let mut list = ListViewLayout::vertical(20, 40.0, 200.0, 100.0);
        list.spacing = 5.0;
        assert_eq!(list.scroll_to_index(5, ScrollPosition::Start), 225.0);
        assert_eq!(list.content_offset, 225.0);
        list.scroll_to_index(5, ScrollPosition::Center);
        assert_eq!(list.content_offset, 225.0 + 20.0 - 100.0);
        list.scroll_to_index(19, ScrollPosition::End);
        assert_eq!(list.content_offset, list.max_content_offset());
        // Empty list is safe.
        let empty = ListViewLayout::vertical(0, 40.0, 100.0, 100.0);
        assert_eq!(empty.content_extent(), 0.0);
        assert_eq!(empty.visible_range(), None);
        assert_eq!(empty.index_at(10.0), None);

        let mut horiz = ListViewLayout::horizontal(5, 80.0, 200.0, 60.0);
        horiz.spacing = 20.0;
        assert_eq!(horiz.content_extent(), 5.0 * 80.0 + 4.0 * 20.0);
        assert_eq!(horiz.item_rect(1), Rect::new(100.0, 0.0, 80.0, 60.0));
        assert_eq!(horiz.visible_range(), Some((0, 1)));
        assert_eq!(horiz.index_at(150.0), Some(1));
    }
}
