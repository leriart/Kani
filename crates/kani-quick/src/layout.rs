// SPDX-License-Identifier: AGPL-3.0-only
//! QtQuick positioners (`Row`, `Column`, `Grid`, `Flow`) and QtQuick.Layouts
//! (`RowLayout`, `ColumnLayout`, `GridLayout`) with `Layout.*` attached
//! properties.
//!
//! Positioners place children without resizing them. Layouts compute implicit
//! sizes from preferred/minimum/maximum hints and distribute extra or missing
//! space across children with `fillWidth`/`fillHeight`. Invisible children are
//! ignored by both, matching QtQuick.

use crate::item::{ItemArena, ItemId, Item};
use std::collections::BTreeSet;

/// Four-sided padding for a layout container.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Padding {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Padding {
    pub const ZERO: Padding = Padding {
        left: 0.0,
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
    };

    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn all(value: f32) -> Self {
        Self::new(value, value, value, value)
    }

    pub fn horizontal(self) -> f32 {
        self.left + self.right
    }

    pub fn vertical(self) -> f32 {
        self.top + self.bottom
    }
}

/// Fill order for `Flow`, `Grid` and `GridLayout`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlowDirection {
    #[default]
    LeftToRight,
    TopToBottom,
}

/// Horizontal component of [`Alignment`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HAlign {
    Left,
    #[default]
    Center,
    Right,
}

/// Vertical component of [`Alignment`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VAlign {
    Top,
    #[default]
    Center,
    Bottom,
}

/// Qt-style alignment flags (`Qt.AlignLeft`, `Qt.AlignHCenter`, ...).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Alignment(pub u16);

impl Alignment {
    pub const LEFT: Alignment = Alignment(0x0001);
    pub const RIGHT: Alignment = Alignment(0x0002);
    pub const HCENTER: Alignment = Alignment(0x0004);
    pub const TOP: Alignment = Alignment(0x0020);
    pub const BOTTOM: Alignment = Alignment(0x0040);
    pub const VCENTER: Alignment = Alignment(0x0080);
    pub const CENTER: Alignment = Alignment(Self::HCENTER.0 | Self::VCENTER.0);
    pub const CENTER_H: Alignment = Alignment(Self::HCENTER.0);
    pub const CENTER_V: Alignment = Alignment(Self::VCENTER.0);

    pub const fn from_bits(bits: u16) -> Self {
        Alignment(bits)
    }

    pub const fn bits(self) -> u16 {
        self.0
    }

    pub const fn contains(self, other: Alignment) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn union(self, other: Alignment) -> Alignment {
        Alignment(self.0 | other.0)
    }

    /// Horizontal alignment; unset defaults to center (QtQuick Layouts default).
    pub fn horizontal(self) -> HAlign {
        if self.contains(Alignment::LEFT) {
            HAlign::Left
        } else if self.contains(Alignment::RIGHT) {
            HAlign::Right
        } else {
            HAlign::Center
        }
    }

    /// Vertical alignment; unset defaults to center.
    pub fn vertical(self) -> VAlign {
        if self.contains(Alignment::TOP) {
            VAlign::Top
        } else if self.contains(Alignment::BOTTOM) {
            VAlign::Bottom
        } else {
            VAlign::Center
        }
    }
}

/// Container parameters for positioners and layouts (`spacing`, `padding`,
/// `columns`, `rows`, `flow`).
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutParams {
    pub spacing: f32,
    pub row_spacing: Option<f32>,
    pub column_spacing: Option<f32>,
    pub padding: Padding,
    /// Column count for `Grid`/`GridLayout`; `0` means unset/automatic.
    pub columns: u32,
    /// Row count for `Grid`/`GridLayout`; `0` means unset/automatic.
    pub rows: u32,
    pub flow: FlowDirection,
}

impl Default for LayoutParams {
    fn default() -> Self {
        Self {
            spacing: 0.0,
            row_spacing: None,
            column_spacing: None,
            padding: Padding::ZERO,
            columns: 0,
            rows: 0,
            flow: FlowDirection::LeftToRight,
        }
    }
}

impl LayoutParams {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn row_gap(&self) -> f32 {
        self.row_spacing.unwrap_or(self.spacing)
    }

    pub fn column_gap(&self) -> f32 {
        self.column_spacing.unwrap_or(self.spacing)
    }
}

/// `Layout.*` attached properties stored on a child item.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutAttached {
    pub fill_width: bool,
    pub fill_height: bool,
    pub preferred_width: Option<f32>,
    pub preferred_height: Option<f32>,
    pub minimum_width: Option<f32>,
    pub minimum_height: Option<f32>,
    pub maximum_width: Option<f32>,
    pub maximum_height: Option<f32>,
    pub alignment: Alignment,
    /// Margins around the item inside its layout cell.
    pub margins: Padding,
    /// Explicit grid cell row; `None` lets the layout auto-place.
    pub row: Option<u32>,
    /// Explicit grid cell column; `None` lets the layout auto-place.
    pub column: Option<u32>,
    pub row_span: u32,
    pub column_span: u32,
}

impl Default for LayoutAttached {
    fn default() -> Self {
        Self {
            fill_width: false,
            fill_height: false,
            preferred_width: None,
            preferred_height: None,
            minimum_width: None,
            minimum_height: None,
            maximum_width: None,
            maximum_height: None,
            alignment: Alignment::default(),
            margins: Padding::ZERO,
            row: None,
            column: None,
            row_span: 1,
            column_span: 1,
        }
    }
}

impl LayoutAttached {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_margins(&mut self, value: f32) {
        self.margins = Padding::all(value);
    }

    pub fn set_left_margin(&mut self, value: f32) {
        self.margins.left = value;
    }

    pub fn set_right_margin(&mut self, value: f32) {
        self.margins.right = value;
    }

    pub fn set_top_margin(&mut self, value: f32) {
        self.margins.top = value;
    }

    pub fn set_bottom_margin(&mut self, value: f32) {
        self.margins.bottom = value;
    }
}

/// Result of [`resolve_layouts`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutReport {
    pub passes: u32,
    pub changed: bool,
    pub containers: u32,
}

/// Maximum layout iterations; nested layouts converge in a handful of passes.
pub const MAX_LAYOUT_PASSES: u32 = 8;

pub fn is_positioner(type_name: &str) -> bool {
    matches!(type_name, "Row" | "Column" | "Grid" | "Flow")
}

pub fn is_quick_layout(type_name: &str) -> bool {
    matches!(type_name, "RowLayout" | "ColumnLayout" | "GridLayout")
}

pub fn is_layout_container(type_name: &str) -> bool {
    is_positioner(type_name) || is_quick_layout(type_name)
}

#[derive(Clone, Copy, Debug)]
struct Bounds {
    min: f32,
    pref: f32,
    max: f32,
}

impl Bounds {
    fn clamped_pref(self) -> f32 {
        self.pref.clamp(self.min, self.max)
    }
}

fn implicit_or_size(implicit: f32, size: f32) -> f32 {
    if implicit > 0.0 { implicit } else { size.max(0.0) }
}

fn bounds_from(
    implicit: f32,
    size: f32,
    item_min: f32,
    item_max: f32,
    attached_min: Option<f32>,
    attached_pref: Option<f32>,
    attached_max: Option<f32>,
) -> Bounds {
    let base = implicit_or_size(implicit, size);
    let pref = attached_pref.unwrap_or(base).max(0.0);
    let max = attached_max.unwrap_or(f32::INFINITY).max(0.0);
    let min_raw = attached_min.unwrap_or(0.0).max(0.0);
    let min = min_raw.min(max).max(item_min.max(0.0));
    let max = max.max(min).min(item_max.max(min));
    let pref = pref.clamp(min, max);
    Bounds { min, pref, max }
}

fn child_bounds_width(item: &Item) -> Bounds {
    bounds_from(
        item.implicit_width(),
        item.width(),
        item.min_width(),
        item.max_width(),
        item.layout.minimum_width,
        item.layout.preferred_width,
        item.layout.maximum_width,
    )
}

fn child_bounds_height(item: &Item) -> Bounds {
    bounds_from(
        item.implicit_height(),
        item.height(),
        item.min_height(),
        item.max_height(),
        item.layout.minimum_height,
        item.layout.preferred_height,
        item.layout.maximum_height,
    )
}

#[derive(Clone, Debug)]
struct ChildSnapshot {
    id: ItemId,
    width: f32,
    height: f32,
    w: Bounds,
    h: Bounds,
    margin_l: f32,
    margin_t: f32,
    margin_r: f32,
    margin_b: f32,
    fill_w: bool,
    fill_h: bool,
    align: Alignment,
    row: Option<u32>,
    column: Option<u32>,
    row_span: u32,
    column_span: u32,
}

fn snapshot_child(arena: &ItemArena, id: ItemId) -> Option<ChildSnapshot> {
    let item = arena.get(id)?;
    let w = child_bounds_width(item);
    let h = child_bounds_height(item);
    let m = item.layout.margins;
    Some(ChildSnapshot {
        id,
        width: item.width(),
        height: item.height(),
        w,
        h,
        margin_l: m.left,
        margin_t: m.top,
        margin_r: m.right,
        margin_b: m.bottom,
        fill_w: item.layout.fill_width,
        fill_h: item.layout.fill_height,
        align: item.layout.alignment,
        row: item.layout.row,
        column: item.layout.column,
        row_span: item.layout.row_span.max(1),
        column_span: item.layout.column_span.max(1),
    })
}

fn visible_child_snapshots(arena: &ItemArena, container: ItemId) -> Vec<ChildSnapshot> {
    let mut out = Vec::new();
    let Some(children) = arena.children(container) else {
        return out;
    };
    for &child in children {
        if let Some(item) = arena.get(child) {
            if item.visible {
                if let Some(snap) = snapshot_child(arena, child) {
                    out.push(snap);
                }
            }
        }
    }
    out
}

/// A container uses its current width/height if it was set explicitly or by an
/// anchor/layout (i.e. differs from its computed implicit size); otherwise its
/// natural implicit size is used.
fn container_uses_axis(item: &Item, horizontal: bool) -> bool {
    if horizontal {
        item.width_explicit() || (item.width() - item.implicit_width()).abs() > 0.01
    } else {
        item.height_explicit() || (item.height() - item.implicit_height()).abs() > 0.01
    }
}

fn append_gaps(total: f32, spacing: f32, count: usize) -> f32 {
    if count <= 1 {
        total
    } else {
        total + spacing * (count - 1) as f32
    }
}

/// Distribute extra space among fill children (weighted by preferred size),
/// respecting maximum sizes.
fn distribute_extra(
    extra: f32,
    sizes: &mut [f32],
    kids: &[ChildSnapshot],
    fill: &[bool],
    max: &[f32],
    weight_source: &[f32],
) {
    if extra <= 0.0 {
        return;
    }
    let mut remaining = extra;
    let mut active: Vec<usize> = (0..kids.len())
        .filter(|&i| fill[i] && max[i] - sizes[i] > 1.0e-4)
        .collect();
    let mut guard = 0;
    while remaining > 1.0e-4 && !active.is_empty() && guard < kids.len() + 2 {
        guard += 1;
        let total_weight: f32 = active
            .iter()
            .map(|&i| weight_source[i].max(1.0))
            .sum();
        if total_weight <= 0.0 {
            break;
        }
        let mut consumed = 0.0;
        let mut next = Vec::new();
        for &i in &active {
            let weight = weight_source[i].max(1.0);
            let share = remaining * weight / total_weight;
            let room = (max[i] - sizes[i]).max(0.0);
            let add = share.min(room);
            sizes[i] += add;
            consumed += add;
            if max[i] - sizes[i] > 1.0e-4 {
                next.push(i);
            }
        }
        if consumed <= 1.0e-6 {
            break;
        }
        remaining -= consumed;
        active = next;
    }
}

/// Shrink content sizes proportionally to their shrinkable capacity
/// (`pref - min`).
fn shrink_to_fit(
    deficit: f32,
    sizes: &mut [f32],
    min: &[f32],
) {
    if deficit <= 0.0 {
        return;
    }
    let total_capacity: f32 = sizes
        .iter()
        .zip(min.iter())
        .map(|(s, m)| (s - m).max(0.0))
        .sum();
    if total_capacity <= 0.0 {
        return;
    }
    let target = deficit.min(total_capacity);
    let ratio = if total_capacity > 0.0 {
        target / total_capacity
    } else {
        0.0
    };
    for (s, m) in sizes.iter_mut().zip(min.iter()) {
        let cap = (*s - *m).max(0.0);
        *s -= cap * ratio;
        if *s < *m {
            *s = *m;
        }
    }
}

fn resolve_linear(arena: &mut ItemArena, id: ItemId, horizontal: bool) -> bool {
    let Some(container) = arena.get(id) else {
        return false;
    };
    let params = container.layout_params.clone();
    let item_w = container.width();
    let item_h = container.height();
    let use_w = container_uses_axis(container, true);
    let use_h = container_uses_axis(container, false);
    let spacing = params.spacing;
    let pad = params.padding;

    let kids = visible_child_snapshots(arena, id);
    let n = kids.len();

    let natural_w = {
        let sum: f32 = kids
            .iter()
            .map(|k| k.w.clamped_pref() + k.margin_l + k.margin_r)
            .sum();
        append_gaps(sum, spacing, n) + pad.horizontal()
    };
    let natural_h = {
        let max = kids
            .iter()
            .map(|k| k.h.clamped_pref() + k.margin_t + k.margin_b)
            .fold(0.0f32, f32::max);
        max + pad.vertical()
    };

    // Main and cross axis snapshots.
    let avail_w = if use_w { item_w.max(0.0) } else { natural_w };
    let avail_h = if use_h { item_h.max(0.0) } else { natural_h };

    let mut changed = false;

    if horizontal {
        // width is main axis, height is cross axis.
        let inner_w = (avail_w - pad.horizontal()).max(0.0);
        let gaps = spacing * (n.saturating_sub(1)) as f32;
        let space_for_items = (inner_w - gaps).max(0.0);
        let mut widths: Vec<f32> = kids.iter().map(|k| k.w.clamped_pref()).collect();
        let total_pref: f32 = kids
            .iter()
            .zip(widths.iter())
            .map(|(k, &w)| w + k.margin_l + k.margin_r)
            .sum();
        if total_pref <= space_for_items + 1.0e-3 {
            let extra = space_for_items - total_pref;
            let fill: Vec<bool> = kids.iter().map(|k| k.fill_w).collect();
            let max: Vec<f32> = kids.iter().map(|k| k.w.max).collect();
            let min: Vec<f32> = kids.iter().map(|k| k.w.min).collect();
            let weights: Vec<f32> = kids.iter().map(|k| k.w.clamped_pref()).collect();
            distribute_extra(extra, &mut widths, &kids, &fill, &max, &weights);
            let _ = min;
        } else {
            let deficit = total_pref - space_for_items;
            let min: Vec<f32> = kids.iter().map(|k| k.w.min).collect();
            shrink_to_fit(deficit, &mut widths, &min);
        }
        // Cross axis: heights.
        let inner_h = (avail_h - pad.vertical()).max(0.0);
        let mut heights = Vec::with_capacity(n);
        for k in &kids {
            let avail_content = (inner_h - k.margin_t - k.margin_b).max(0.0);
            let desired = if k.fill_h {
                avail_content
            } else {
                k.h.clamped_pref()
            };
            let cap = avail_content.max(k.h.min);
            let h = desired.min(cap).clamp(k.h.min, k.h.max);
            heights.push(h);
        }
        let mut cursor = pad.left;
        for (idx, k) in kids.iter().enumerate() {
            let w = widths[idx];
            let h = heights[idx];
            let x = cursor + k.margin_l;
            let content_h = (inner_h - k.margin_t - k.margin_b).max(0.0);
            let align_off = align_offset_v(k.align.vertical(), content_h - h);
            let y = pad.top + k.margin_t + align_off;
            changed |= arena.set_geometry_computed(k.id, Some(x), Some(y), Some(w), Some(h));
            cursor += k.margin_l + w + k.margin_r + spacing;
        }
    } else {
        // height is main axis, width is cross axis.
        let inner_h = (avail_h - pad.vertical()).max(0.0);
        let gaps = spacing * (n.saturating_sub(1)) as f32;
        let space_for_items = (inner_h - gaps).max(0.0);
        let mut heights: Vec<f32> = kids.iter().map(|k| k.h.clamped_pref()).collect();
        let total_pref: f32 = kids
            .iter()
            .zip(heights.iter())
            .map(|(k, &h)| h + k.margin_t + k.margin_b)
            .sum();
        if total_pref <= space_for_items + 1.0e-3 {
            let extra = space_for_items - total_pref;
            let fill: Vec<bool> = kids.iter().map(|k| k.fill_h).collect();
            let max: Vec<f32> = kids.iter().map(|k| k.h.max).collect();
            let weights: Vec<f32> = kids.iter().map(|k| k.h.clamped_pref()).collect();
            distribute_extra(extra, &mut heights, &kids, &fill, &max, &weights);
        } else {
            let deficit = total_pref - space_for_items;
            let min: Vec<f32> = kids.iter().map(|k| k.h.min).collect();
            shrink_to_fit(deficit, &mut heights, &min);
        }
        let inner_w = (avail_w - pad.horizontal()).max(0.0);
        let mut widths = Vec::with_capacity(n);
        for k in &kids {
            let avail_content = (inner_w - k.margin_l - k.margin_r).max(0.0);
            let desired = if k.fill_w {
                avail_content
            } else {
                k.w.clamped_pref()
            };
            let cap = avail_content.max(k.w.min);
            let w = desired.min(cap).clamp(k.w.min, k.w.max);
            widths.push(w);
        }
        let mut cursor = pad.top;
        for (idx, k) in kids.iter().enumerate() {
            let w = widths[idx];
            let h = heights[idx];
            let content_w = (inner_w - k.margin_l - k.margin_r).max(0.0);
            let align_off = align_offset_h(k.align.horizontal(), content_w - w);
            let x = pad.left + k.margin_l + align_off;
            let y = cursor + k.margin_t;
            changed |= arena.set_geometry_computed(k.id, Some(x), Some(y), Some(w), Some(h));
            cursor += k.margin_t + h + k.margin_b + spacing;
        }
    }

    changed |= arena.set_implicit_size(id, natural_w, natural_h);
    let _ = (item_w, item_h);
    changed
}

fn align_offset_h(align: HAlign, gap: f32) -> f32 {
    match align {
        HAlign::Left => 0.0,
        HAlign::Center => gap * 0.5,
        HAlign::Right => gap,
    }
    .max(0.0)
}

fn align_offset_v(align: VAlign, gap: f32) -> f32 {
    match align {
        VAlign::Top => 0.0,
        VAlign::Center => gap * 0.5,
        VAlign::Bottom => gap,
    }
    .max(0.0)
}

fn resolve_positioner(arena: &mut ItemArena, id: ItemId) -> bool {
    let Some(container) = arena.get(id) else {
        return false;
    };
    let type_name = container.type_name().to_string();
    let params = container.layout_params.clone();
    let container_w = container.width();
    let container_h = container.height();
    let use_w = container_uses_axis(container, true);
    let use_h = container_uses_axis(container, false);
    let kids = visible_child_snapshots(arena, id);
    let n = kids.len();
    let pad = params.padding;
    let mut changed = false;

    match type_name.as_str() {
        "Row" => {
            let mut cursor = pad.left;
            let mut total_w = 0.0f32;
            let mut max_h = 0.0f32;
            for (idx, k) in kids.iter().enumerate() {
                let x = cursor;
                changed |= arena.set_geometry_computed(k.id, Some(x), None, None, None);
                cursor += k.width + params.spacing;
                total_w += k.width;
                if idx + 1 < n {
                    // spacing is added to cursor above; implicit width uses
                    // append_gaps below.
                }
                max_h = max_h.max(k.height);
            }
            let imp_w = pad.left + append_gaps(total_w, params.spacing, n) + pad.right;
            let imp_h = pad.top + max_h + pad.bottom;
            changed |= arena.set_implicit_size(id, imp_w, imp_h);
        }
        "Column" => {
            let mut cursor = pad.top;
            let mut total_h = 0.0f32;
            let mut max_w = 0.0f32;
            for k in &kids {
                let y = cursor;
                changed |= arena.set_geometry_computed(k.id, None, Some(y), None, None);
                cursor += k.height + params.spacing;
                total_h += k.height;
                max_w = max_w.max(k.width);
            }
            let imp_w = pad.left + max_w + pad.right;
            let imp_h = pad.top + append_gaps(total_h, params.spacing, n) + pad.bottom;
            changed |= arena.set_implicit_size(id, imp_w, imp_h);
        }
        "Grid" => {
            let flow = params.flow;
            let mut cols = params.columns as usize;
            let mut rows = params.rows as usize;
            let count = n.max(1);
            if flow == FlowDirection::LeftToRight {
                if cols == 0 {
                    cols = if rows > 0 { count.div_ceil(rows) } else { 4 };
                }
                if rows == 0 {
                    rows = count.div_ceil(cols);
                }
            } else {
                if rows == 0 {
                    rows = if cols > 0 { count.div_ceil(cols) } else { 4 };
                }
                if cols == 0 {
                    cols = count.div_ceil(rows);
                }
            }
            let cols = cols.max(1);
            let rows = rows.max(1);
            let mut col_widths = vec![0.0f32; cols];
            let mut row_heights = vec![0.0f32; rows];
            let mut cells = Vec::with_capacity(n);
            for (idx, k) in kids.iter().enumerate() {
                let (r, c) = if flow == FlowDirection::LeftToRight {
                    (idx / cols, idx % cols)
                } else {
                    (idx % rows, idx / rows)
                };
                let r = r.min(rows.saturating_sub(1));
                let c = c.min(cols.saturating_sub(1));
                cells.push((r, c));
                col_widths[c] = col_widths[c].max(k.width);
                row_heights[r] = row_heights[r].max(k.height);
            }
            let mut col_x = Vec::with_capacity(cols);
            let mut x = pad.left;
            for &w in &col_widths {
                col_x.push(x);
                x += w + params.spacing;
            }
            let mut row_y = Vec::with_capacity(rows);
            let mut y = pad.top;
            for &h in &row_heights {
                row_y.push(y);
                y += h + params.spacing;
            }
            for (idx, k) in kids.iter().enumerate() {
                let (r, c) = cells[idx];
                changed |= arena.set_geometry_computed(
                    k.id,
                    Some(col_x[c]),
                    Some(row_y[r]),
                    None,
                    None,
                );
            }
            let sum_w: f32 = col_widths.iter().sum();
            let sum_h: f32 = row_heights.iter().sum();
            let imp_w = pad.left
                + append_gaps(sum_w, params.spacing, cols)
                + pad.right;
            let imp_h = pad.top
                + append_gaps(sum_h, params.spacing, rows)
                + pad.bottom;
            changed |= arena.set_implicit_size(id, imp_w, imp_h);
        }
        "Flow" => {
            let hgap = params.column_gap();
            let vgap = params.row_gap();
            let limit_w = if use_w {
                Some((container_w - pad.right).max(pad.left))
            } else {
                None
            };
            let limit_h = if use_h {
                Some((container_h - pad.bottom).max(pad.top))
            } else {
                None
            };
            match params.flow {
                FlowDirection::LeftToRight => {
                    let mut cursor_x = pad.left;
                    let mut cursor_y = pad.top;
                    let mut row_h = 0.0f32;
                    let mut max_right = pad.left;
                    let mut max_bottom = pad.top;
                    let mut row_started = false;
                    for k in &kids {
                        if let Some(limit) = limit_w {
                            if row_started && cursor_x + k.width > limit + 1.0e-3 {
                                cursor_x = pad.left;
                                cursor_y += row_h + vgap;
                                row_h = 0.0;
                            }
                        }
                        row_started = true;
                        changed |= arena.set_geometry_computed(
                            k.id,
                            Some(cursor_x),
                            Some(cursor_y),
                            None,
                            None,
                        );
                        max_right = max_right.max(cursor_x + k.width);
                        max_bottom = max_bottom.max(cursor_y + k.height);
                        cursor_x += k.width + hgap;
                        row_h = row_h.max(k.height);
                    }
                    let imp_w = max_right + pad.right;
                    let imp_h = max_bottom + pad.bottom;
                    let _ = (container_h, limit_h);
                    changed |= arena.set_implicit_size(id, imp_w, imp_h);
                }
                FlowDirection::TopToBottom => {
                    let mut cursor_x = pad.left;
                    let mut cursor_y = pad.top;
                    let mut col_w = 0.0f32;
                    let mut max_right = pad.left;
                    let mut max_bottom = pad.top;
                    let mut col_started = false;
                    for k in &kids {
                        if let Some(limit) = limit_h {
                            if col_started && cursor_y + k.height > limit + 1.0e-3 {
                                cursor_y = pad.top;
                                cursor_x += col_w + hgap;
                                col_w = 0.0;
                            }
                        }
                        col_started = true;
                        changed |= arena.set_geometry_computed(
                            k.id,
                            Some(cursor_x),
                            Some(cursor_y),
                            None,
                            None,
                        );
                        max_bottom = max_bottom.max(cursor_y + k.height);
                        max_right = max_right.max(cursor_x + k.width);
                        cursor_y += k.height + vgap;
                        col_w = col_w.max(k.width);
                    }
                    let imp_w = max_right + pad.right;
                    let imp_h = max_bottom + pad.bottom;
                    let _ = (container_w, limit_w);
                    changed |= arena.set_implicit_size(id, imp_w, imp_h);
                }
            }
        }
        _ => {}
    }
    changed
}

fn resolve_grid_layout(arena: &mut ItemArena, id: ItemId) -> bool {
    let Some(container) = arena.get(id) else {
        return false;
    };
    let params = container.layout_params.clone();
    let item_w = container.width();
    let item_h = container.height();
    let use_w = container_uses_axis(container, true);
    let use_h = container_uses_axis(container, false);
    let kids = visible_child_snapshots(arena, id);
    let n = kids.len();
    let pad = params.padding;
    let col_gap = params.column_gap();
    let row_gap = params.row_gap();
    let mut changed = false;

    // --- placement ---
    #[derive(Clone, Copy, Debug)]
    struct Place {
        row: usize,
        col: usize,
        row_span: usize,
        col_span: usize,
    }
    let mut occupied: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut places: Vec<Option<Place>> = vec![None; n];
    let flow = params.flow;
    let cols_limit = if params.columns > 0 {
        Some(params.columns as usize)
    } else {
        None
    };
    let rows_limit = if params.rows > 0 {
        Some(params.rows as usize)
    } else {
        None
    };
    let max_bound = occupied.len() + n * 2 + 32;

    let fits = |occupied: &BTreeSet<(usize, usize)>,
                flow: FlowDirection,
                cols_limit: Option<usize>,
                rows_limit: Option<usize>,
                r: usize,
                c: usize,
                rs: usize,
                cs: usize|
     -> bool {
        if let Some(cl) = cols_limit {
            if c + cs > cl {
                return false;
            }
        }
        if let Some(rl) = rows_limit {
            if r + rs > rl {
                return false;
            }
        }
        if flow == FlowDirection::LeftToRight {
            // With fixed columns, rows are unbounded; with fixed rows, columns
            // are limited by the row limit? handled above.
        }
        let _ = (cols_limit, rows_limit, flow);
        for rr in r..r + rs {
            for cc in c..c + cs {
                if occupied.contains(&(rr, cc)) {
                    return false;
                }
            }
        }
        true
    };

    let find_free = |occupied: &BTreeSet<(usize, usize)>,
                     flow: FlowDirection,
                     cols_limit: Option<usize>,
                     rows_limit: Option<usize>,
                     rs: usize,
                     cs: usize|
     -> (usize, usize) {
        let outer_limit = max_bound + 64;
        match flow {
            FlowDirection::LeftToRight => {
                for r in 0..outer_limit {
                    let col_max = cols_limit.unwrap_or(max_bound + 64);
                    for c in 0..col_max {
                        if fits(occupied, flow, cols_limit, rows_limit, r, c, rs, cs) {
                            return (r, c);
                        }
                    }
                }
            }
            FlowDirection::TopToBottom => {
                for c in 0..outer_limit {
                    let row_max = rows_limit.unwrap_or(max_bound + 64);
                    for r in 0..row_max {
                        if fits(occupied, flow, cols_limit, rows_limit, r, c, rs, cs) {
                            return (r, c);
                        }
                    }
                }
            }
        }
        (outer_limit, outer_limit)
    };

    for (idx, k) in kids.iter().enumerate() {
        let rs = k.row_span.max(1) as usize;
        let cs = k.column_span.max(1) as usize;
        let (r, c) = match (k.row, k.column) {
            (Some(r), Some(c)) => {
                let mut r = r as usize;
                let mut c = c as usize;
                // If the requested cell is occupied, search forward along the
                // flow direction so explicit+auto never overlap.
                if !fits(&occupied, flow, None, None, r, c, rs, cs) {
                    let (nr, nc) = find_free(&occupied, flow, cols_limit, rows_limit, rs, cs);
                    r = nr;
                    c = nc;
                }
                (r, c)
            }
            (Some(r), None) => {
                let r = r as usize;
                let mut placed = None;
                for c in 0..(cols_limit.unwrap_or(max_bound + 64)) {
                    if fits(&occupied, flow, cols_limit, rows_limit, r, c, rs, cs) {
                        placed = Some((r, c));
                        break;
                    }
                }
                placed.unwrap_or_else(|| find_free(&occupied, flow, cols_limit, rows_limit, rs, cs))
            }
            (None, Some(c)) => {
                let c = c as usize;
                let mut placed = None;
                for r in 0..(rows_limit.unwrap_or(max_bound + 64)) {
                    if fits(&occupied, flow, cols_limit, rows_limit, r, c, rs, cs) {
                        placed = Some((r, c));
                        break;
                    }
                }
                placed.unwrap_or_else(|| find_free(&occupied, flow, cols_limit, rows_limit, rs, cs))
            }
            (None, None) => find_free(&occupied, flow, cols_limit, rows_limit, rs, cs),
        };
        for rr in r..r + rs {
            for cc in c..c + cs {
                occupied.insert((rr, cc));
            }
        }
        places[idx] = Some(Place {
            row: r,
            col: c,
            row_span: rs,
            col_span: cs,
        });
    }

    let grid_cols = places
        .iter()
        .flatten()
        .map(|p| p.col + p.col_span)
        .max()
        .unwrap_or(0);
    let grid_rows = places
        .iter()
        .flatten()
        .map(|p| p.row + p.row_span)
        .max()
        .unwrap_or(0);

    if grid_cols == 0 || grid_rows == 0 {
        let imp_w = pad.horizontal();
        let imp_h = pad.vertical();
        changed |= arena.set_implicit_size(id, imp_w, imp_h);
        return changed;
    }

    let mut col_min = vec![0.0f32; grid_cols];
    let mut col_pref = vec![0.0f32; grid_cols];
    let mut row_min = vec![0.0f32; grid_rows];
    let mut row_pref = vec![0.0f32; grid_rows];

    // Single-column / single-row contributions.
    for (idx, k) in kids.iter().enumerate() {
        let p = places[idx].unwrap();
        let mh = k.margin_l + k.margin_r;
        let mv = k.margin_t + k.margin_b;
        if p.col_span == 1 {
            col_min[p.col] = col_min[p.col].max(k.w.min + mh);
            col_pref[p.col] = col_pref[p.col].max(k.w.clamped_pref() + mh);
        }
        if p.row_span == 1 {
            row_min[p.row] = row_min[p.row].max(k.h.min + mv);
            row_pref[p.row] = row_pref[p.row].max(k.h.clamped_pref() + mv);
        }
    }
    // Spanning contributions.
    for (idx, k) in kids.iter().enumerate() {
        let p = places[idx].unwrap();
        let mh = k.margin_l + k.margin_r;
        let mv = k.margin_t + k.margin_b;
        if p.col_span > 1 {
            let req_pref = k.w.clamped_pref() + mh;
            let current: f32 = (p.col..p.col + p.col_span).map(|c| col_pref[c]).sum::<f32>()
                + col_gap * (p.col_span - 1) as f32;
            if current < req_pref {
                let add = (req_pref - current) / p.col_span as f32;
                for c in p.col..p.col + p.col_span {
                    col_pref[c] += add;
                }
            }
            let req_min = k.w.min + mh;
            let current_min: f32 = (p.col..p.col + p.col_span).map(|c| col_min[c]).sum::<f32>()
                + col_gap * (p.col_span - 1) as f32;
            if current_min < req_min {
                let add = (req_min - current_min) / p.col_span as f32;
                for c in p.col..p.col + p.col_span {
                    col_min[c] += add;
                }
            }
        }
        if p.row_span > 1 {
            let req_pref = k.h.clamped_pref() + mv;
            let current: f32 = (p.row..p.row + p.row_span).map(|r| row_pref[r]).sum::<f32>()
                + row_gap * (p.row_span - 1) as f32;
            if current < req_pref {
                let add = (req_pref - current) / p.row_span as f32;
                for r in p.row..p.row + p.row_span {
                    row_pref[r] += add;
                }
            }
            let req_min = k.h.min + mv;
            let current_min: f32 = (p.row..p.row + p.row_span).map(|r| row_min[r]).sum::<f32>()
                + row_gap * (p.row_span - 1) as f32;
            if current_min < req_min {
                let add = (req_min - current_min) / p.row_span as f32;
                for r in p.row..p.row + p.row_span {
                    row_min[r] += add;
                }
            }
        }
    }

    let col_gaps_total = col_gap * grid_cols.saturating_sub(1) as f32;
    let row_gaps_total = row_gap * grid_rows.saturating_sub(1) as f32;
    let natural_w: f32 = pad.horizontal() + col_pref.iter().sum::<f32>() + col_gaps_total;
    let natural_h: f32 = pad.vertical() + row_pref.iter().sum::<f32>() + row_gaps_total;

    // Determine columns containing fillWidth/fillHeight items.
    let mut fill_cols = vec![false; grid_cols];
    let mut fill_rows = vec![false; grid_rows];
    for (idx, k) in kids.iter().enumerate() {
        let p = places[idx].unwrap();
        if k.fill_w {
            for c in p.col..p.col + p.col_span {
                fill_cols[c] = true;
            }
        }
        if k.fill_h {
            for r in p.row..p.row + p.row_span {
                fill_rows[r] = true;
            }
        }
    }

    let mut col_sizes = col_pref.clone();
    let mut row_sizes_mut = row_pref.clone();
    let avail_w = if use_w { item_w.max(0.0) } else { natural_w };
    let avail_h = if use_h { item_h.max(0.0) } else { natural_h };
    let inner_w = (avail_w - pad.horizontal() - col_gaps_total).max(0.0);
    let inner_h = (avail_h - pad.vertical() - row_gaps_total).max(0.0);
    let total_col_pref: f32 = col_pref.iter().sum();
    let total_row_pref: f32 = row_pref.iter().sum();
    if inner_w >= total_col_pref {
        let extra = inner_w - total_col_pref;
        let weights: Vec<f32> = col_pref.iter().map(|&v| v.max(1.0)).collect();
        distribute_extra_flat(extra, &mut col_sizes, &fill_cols, &weights);
    } else {
        let deficit = total_col_pref - inner_w;
        shrink_flat(deficit, &mut col_sizes, &col_min);
    }
    if inner_h >= total_row_pref {
        let extra = inner_h - total_row_pref;
        let weights: Vec<f32> = row_pref.iter().map(|&v| v.max(1.0)).collect();
        distribute_extra_flat(extra, &mut row_sizes_mut, &fill_rows, &weights);
    } else {
        let deficit = total_row_pref - inner_h;
        shrink_flat(deficit, &mut row_sizes_mut, &row_min);
    }

    let mut col_pos = Vec::with_capacity(grid_cols);
    let mut x = pad.left;
    for &w in &col_sizes {
        col_pos.push(x);
        x += w + col_gap;
    }
    let mut row_pos = Vec::with_capacity(grid_rows);
    let mut y = pad.top;
    for &h in &row_sizes_mut {
        row_pos.push(y);
        y += h + row_gap;
    }

    for (idx, k) in kids.iter().enumerate() {
        let p = places[idx].unwrap();
        let cell_x = col_pos[p.col];
        let cell_w: f32 = (p.col..p.col + p.col_span)
            .map(|c| col_sizes[c])
            .sum::<f32>()
            + col_gap * (p.col_span.saturating_sub(1)) as f32;
        let cell_y = row_pos[p.row];
        let cell_h: f32 = (p.row..p.row + p.row_span)
            .map(|r| row_sizes_mut[r])
            .sum::<f32>()
            + row_gap * (p.row_span.saturating_sub(1)) as f32;
        let avail_content_w = (cell_w - k.margin_l - k.margin_r).max(0.0);
        let avail_content_h = (cell_h - k.margin_t - k.margin_b).max(0.0);
        let target_w = if k.fill_w {
            avail_content_w
        } else {
            k.w.clamped_pref()
        };
        let target_w = target_w.clamp(k.w.min, k.w.max);
        let target_w = if target_w > avail_content_w && k.w.min <= avail_content_w {
            avail_content_w
        } else {
            target_w
        };
        let target_h = if k.fill_h {
            avail_content_h
        } else {
            k.h.clamped_pref()
        };
        let target_h = target_h.clamp(k.h.min, k.h.max);
        let target_h = if target_h > avail_content_h && k.h.min <= avail_content_h {
            avail_content_h
        } else {
            target_h
        };
        let off_x = align_offset_h(k.align.horizontal(), avail_content_w - target_w);
        let off_y = align_offset_v(k.align.vertical(), avail_content_h - target_h);
        let x = cell_x + k.margin_l + off_x;
        let y = cell_y + k.margin_t + off_y;
        changed |= arena.set_geometry_computed(
            k.id,
            Some(x),
            Some(y),
            Some(target_w),
            Some(target_h),
        );
    }

    changed |= arena.set_implicit_size(id, natural_w, natural_h);
    changed
}

fn distribute_extra_flat(extra: f32, sizes: &mut [f32], fill: &[bool], weights: &[f32]) {
    if extra <= 0.0 {
        return;
    }
    let total_weight: f32 = fill
        .iter()
        .zip(weights.iter())
        .filter(|(f, _)| **f)
        .map(|(_, w)| w.max(1.0))
        .sum();
    if total_weight <= 0.0 {
        return;
    }
    for ((size, &is_fill), &weight) in sizes.iter_mut().zip(fill.iter()).zip(weights.iter()) {
        if is_fill {
            *size += extra * weight.max(1.0) / total_weight;
        }
    }
}

fn shrink_flat(deficit: f32, sizes: &mut [f32], min: &[f32]) {
    let total_capacity: f32 = sizes
        .iter()
        .zip(min.iter())
        .map(|(s, m)| (s - m).max(0.0))
        .sum();
    if total_capacity <= 0.0 {
        return;
    }
    let target = deficit.min(total_capacity);
    let ratio = target / total_capacity;
    for (s, m) in sizes.iter_mut().zip(min.iter()) {
        let cap = (*s - *m).max(0.0);
        *s -= cap * ratio;
        if *s < *m {
            *s = *m;
        }
    }
}

fn resolve_quick_layout(arena: &mut ItemArena, id: ItemId) -> bool {
    let Some(container) = arena.get(id) else {
        return false;
    };
    let type_name = container.type_name().to_string();
    match type_name.as_str() {
        "RowLayout" => resolve_linear(arena, id, true),
        "ColumnLayout" => resolve_linear(arena, id, false),
        "GridLayout" => resolve_grid_layout(arena, id),
        _ => false,
    }
}

fn resolve_container(arena: &mut ItemArena, id: ItemId) -> bool {
    let Some(item) = arena.get(id) else {
        return false;
    };
    if is_quick_layout(item.type_name()) {
        resolve_quick_layout(arena, id)
    } else if is_positioner(item.type_name()) {
        resolve_positioner(arena, id)
    } else {
        false
    }
}

/// Resolve all positioners and layouts bottom-up, bounded by
/// [`MAX_LAYOUT_PASSES`].
pub fn resolve_layouts(arena: &mut ItemArena) -> LayoutReport {
    let mut report = LayoutReport::default();
    let mut ids = arena.ids();
    let depth = |arena: &ItemArena, mut id: ItemId| -> usize {
        let mut d = 0;
        while let Some(p) = arena.parent(id) {
            d += 1;
            id = p;
            if d > 100_000 {
                break;
            }
        }
        d
    };
    ids.sort_by_key(|&id| (std::cmp::Reverse(depth(arena, id)), id.0));

    let mut any_changed = false;
    for pass in 0..MAX_LAYOUT_PASSES {
        report.passes = pass + 1;
        let mut changed = false;
        report.containers = 0;
        for &id in &ids {
            let Some(item) = arena.get(id) else { continue };
            if !is_layout_container(item.type_name()) {
                continue;
            }
            report.containers += 1;
            if resolve_container(arena, id) {
                changed = true;
            }
        }
        any_changed |= changed;
        if !changed {
            break;
        }
    }
    report.changed = any_changed;
    report
}
